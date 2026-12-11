//! The now-playing message (plan §3): one embed per guild, edited in place as the player's
//! status changes (at most one progress edit per 5 s; state changes at once, at most one per
//! second). `/nowplaying` reposts it under a new generation, which makes the old buttons
//! stale. Player announcements (skips, idle leave) go to the same channel.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed,
    CreateEmbedFooter, CreateMessage, EditMessage, GuildId, MessageId,
};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::components::{Area, CustomId};
use super::views::clip;
use crate::player::queue::{AddedVia, LoopMode};
use crate::player::{PlayerHandle, Status, escape_markdown, timeparse};

const PROGRESS_EVERY: Duration = Duration::from_secs(5);
const MIN_GAP: Duration = Duration::from_secs(1);
const BAR: usize = 14;
pub const COLOUR: u32 = 0x00E5_3935;

#[derive(Default)]
struct Slot {
    channel: Option<ChannelId>,
    message: Option<MessageId>,
    generation: u64,
    wake: Arc<Notify>,
    running: bool,
}

pub struct NowPlaying {
    http: Arc<serenity::Http>,
    slots: Mutex<HashMap<GuildId, Slot>>,
}

impl NowPlaying {
    pub fn new(http: Arc<serenity::Http>) -> Arc<Self> {
        Arc::new(Self {
            http,
            slots: Mutex::new(HashMap::new()),
        })
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<GuildId, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn generation(&self, guild: GuildId) -> u64 {
        self.slots().get(&guild).map_or(0, |s| s.generation)
    }

    /// Follows `player` in `channel` (the channel of the latest `/play`). Starts the edit task
    /// once per guild.
    pub fn attach(self: &Arc<Self>, guild: GuildId, channel: ChannelId, player: &PlayerHandle) {
        let start = {
            let mut slots = self.slots();
            let slot = slots.entry(guild).or_default();
            if slot.channel != Some(channel) {
                slot.channel = Some(channel);
                slot.message = None;
                slot.wake.notify_one();
            }
            !std::mem::replace(&mut slot.running, true)
        };
        if start {
            tokio::spawn(self.clone().follow(guild, player.subscribe()));
        }
    }

    /// Posts a fresh message (and deletes the old one); old buttons become stale.
    pub async fn repost(
        self: &Arc<Self>,
        guild: GuildId,
        channel: ChannelId,
        player: &PlayerHandle,
    ) {
        self.attach(guild, channel, player);
        let old = {
            let mut slots = self.slots();
            let slot = slots.entry(guild).or_default();
            slot.generation += 1;
            slot.wake.notify_one();
            slot.message.take().zip(slot.channel)
        };
        if let Some((message, channel)) = old {
            let _ = channel.delete_message(&self.http, message).await;
        }
    }

    pub async fn announce(&self, guild: GuildId, text: &str) {
        let channel = self.slots().get(&guild).and_then(|s| s.channel);
        if let Some(channel) = channel {
            let message = CreateMessage::new()
                .content(text)
                .allowed_mentions(CreateAllowedMentions::new());
            if let Err(err) = channel.send_message(&self.http, message).await {
                tracing::warn!(%guild, "announcement failed: {err}");
            }
        }
    }

    async fn follow(self: Arc<Self>, guild: GuildId, mut rx: tokio::sync::watch::Receiver<Status>) {
        let wake = self.slots().entry(guild).or_default().wake.clone();
        let mut last_key = String::new();
        let mut last_edit: Option<Instant> = None;
        loop {
            let ticking = {
                let s = rx.borrow();
                s.now.is_some() && !s.paused && !s.loading
            };
            let forced = tokio::select! {
                changed = rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    false
                }
                () = wake.notified() => true,
                () = tokio::time::sleep(PROGRESS_EVERY), if ticking => false,
            };
            let key = state_key(&rx.borrow_and_update());
            let since = last_edit.map_or(Duration::MAX, |at| at.elapsed());
            let changed = key != last_key;
            if !forced && !changed && !(ticking && since >= PROGRESS_EVERY) {
                continue;
            }
            if changed && since < MIN_GAP {
                tokio::time::sleep(MIN_GAP - since).await;
            }
            let status = rx.borrow_and_update().clone();
            last_key = state_key(&status);
            last_edit = Some(Instant::now());
            self.show(guild, &status).await;
        }
        if let Some(slot) = self.slots().get_mut(&guild) {
            slot.running = false;
        }
    }

    async fn show(&self, guild: GuildId, status: &Status) {
        let (channel, message, generation) = {
            let slots = self.slots();
            let Some(slot) = slots.get(&guild) else {
                return;
            };
            (slot.channel, slot.message, slot.generation)
        };
        let Some(channel) = channel else {
            return;
        };
        let (embed, rows) = render(status, guild.get(), generation);
        if let Some(message) = message {
            let edit = EditMessage::new()
                .embed(embed.clone())
                .components(rows.clone());
            if channel
                .edit_message(&self.http, message, edit)
                .await
                .is_ok()
            {
                return;
            }
        } else if status.now.is_none() {
            return; // never post an idle message
        }
        let post = CreateMessage::new()
            .embed(embed)
            .components(rows)
            .allowed_mentions(CreateAllowedMentions::new());
        match channel.send_message(&self.http, post).await {
            Ok(posted) => {
                if let Some(slot) = self.slots().get_mut(&guild) {
                    slot.message = Some(posted.id);
                }
            }
            Err(err) => tracing::warn!(%guild, "now-playing post failed: {err}"),
        }
    }
}

/// What a state change is (position excluded).
fn state_key(s: &Status) -> String {
    format!(
        "{:?}|{}|{}|{:?}|{}|{}|{}|{}|{}",
        s.now.as_ref().map(|e| (&e.source, &e.title)),
        s.paused,
        s.loading,
        s.loop_mode,
        s.autoplay,
        s.upcoming,
        s.votes,
        s.volume_percent,
        s.channel.is_some()
    )
}

fn progress(position: Duration, duration: Option<Duration>) -> String {
    let Some(total) = duration.filter(|d| !d.is_zero()) else {
        return timeparse::format(position);
    };
    let filled = ((position.as_secs_f64() / total.as_secs_f64()).clamp(0.0, 1.0) * BAR as f64)
        .round() as usize;
    let mut bar = "━".repeat(filled.min(BAR - 1));
    bar.push('●');
    bar.push_str(&"─".repeat(BAR - 1 - filled.min(BAR - 1)));
    format!(
        "{} {bar} {}",
        timeparse::format(position.min(total)),
        timeparse::format(total)
    )
}

fn button(guild: u64, generation: u64, action: &str, emoji: char, on: bool) -> CreateButton {
    CreateButton::new(CustomId::new(Area::NowPlaying, guild, generation, action).to_string())
        .emoji(emoji)
        .style(if on {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Secondary
        })
}

/// The embed and the two button rows for `status`.
pub fn render(status: &Status, guild: u64, generation: u64) -> (CreateEmbed, Vec<CreateActionRow>) {
    let Some(entry) = &status.now else {
        let embed = CreateEmbed::new()
            .colour(COLOUR)
            .title("Nothing playing")
            .description("Use /play to add music.");
        return (embed, Vec::new());
    };
    let mut lines = Vec::new();
    if let Some(artist) = &entry.artist {
        lines.push(escape_markdown(&clip(artist, 200)));
    }
    lines.push(match (entry.added_via, entry.requester) {
        (AddedVia::Autoplay, _) => "Autoplay".to_owned(),
        (_, Some(user)) => format!("Requested by <@{user}>"),
        (_, None) => String::new(),
    });
    lines.push(if status.loading {
        "Loading…".to_owned()
    } else if status.live {
        "🔴 Live".to_owned()
    } else {
        let state = if status.paused { "⏸" } else { "▶" };
        let total = status.duration_ms.map(Duration::from_millis);
        format!("{state} {}", progress(status.position(), total))
    });
    lines.retain(|l| !l.is_empty());
    let footer = format!(
        "Loop {} · Autoplay {} · {} up next · Volume {} %",
        status.loop_mode.as_str(),
        if status.autoplay { "on" } else { "off" },
        status.upcoming,
        status.volume_percent
    );
    let mut embed = CreateEmbed::new()
        .colour(COLOUR)
        .title(clip(&entry.title, 256))
        .description(lines.join("\n"))
        .footer(CreateEmbedFooter::new(footer));
    if let Some(link) = entry.source.link() {
        embed = embed.url(link);
    }
    if let Some(art) = &entry.artwork {
        embed = embed.thumbnail(art);
    }
    let b = |action, emoji, on| button(guild, generation, action, emoji, on);
    let skip = if status.votes > 0 {
        b("skip", '⏭', false).label(format!("{}/{}", status.votes, status.votes_needed.max(1)))
    } else {
        b("skip", '⏭', false)
    };
    let loop_emoji = if status.loop_mode == LoopMode::Track {
        '🔂'
    } else {
        '🔁'
    };
    let rows = vec![
        CreateActionRow::Buttons(vec![
            b("prev", '⏮', false),
            b(
                "pause",
                if status.paused { '▶' } else { '⏸' },
                status.paused,
            ),
            skip,
            b("stop", '⏹', false),
            b("loop", loop_emoji, status.loop_mode != LoopMode::Off),
        ]),
        CreateActionRow::Buttons(vec![
            b("shuffle", '🔀', false),
            b("queue", '📜', false),
            b("lyrics", '🎤', false),
            b("autoplay", '♾', status.autoplay),
        ]),
    ];
    (embed, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::queue::test_entry;
    use crate::player::watchdog::Phase;

    fn status() -> Status {
        Status {
            phase: Phase::Ready,
            channel: Some(ChannelId::new(100000000000000011)),
            playing: Some("Song a".into()),
            paused: false,
            volume_percent: 60,
            now: Some(test_entry("a", Some(100000000000000021))),
            loading: false,
            live: false,
            position_ms: 83_000,
            position_at: None,
            duration_ms: Some(180_000),
            loop_mode: LoopMode::Track,
            autoplay: true,
            upcoming: 3,
            votes: 0,
            votes_needed: 0,
        }
    }

    fn ids(rows: &[CreateActionRow]) -> Vec<String> {
        let json = serde_json::to_value(rows).unwrap();
        json.as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row["components"].as_array().unwrap().clone())
            .map(|c| c["custom_id"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn playing_embed_and_buttons() {
        let (embed, rows) = render(&status(), 100000000000000001, 7);
        let json = serde_json::to_value(&embed).unwrap();
        assert_eq!(json["title"], "Song a");
        assert_eq!(json["url"], "https://music.youtube.com/watch?v=a__________");
        let description = json["description"].as_str().unwrap();
        assert!(
            description.contains("<@100000000000000021>"),
            "{description}"
        );
        assert!(description.contains("▶ 1:23 "), "{description}");
        assert!(description.ends_with(" 3:00"), "{description}");
        let footer = json["footer"]["text"].as_str().unwrap();
        assert_eq!(footer, "Loop track · Autoplay on · 3 up next · Volume 60 %");
        let actions: Vec<String> = ids(&rows)
            .iter()
            .map(|id| CustomId::parse(id).unwrap())
            .inspect(|id| assert_eq!((id.guild, id.generation), (100000000000000001, 7)))
            .map(|id| id.action)
            .collect();
        assert_eq!(
            actions,
            [
                "prev", "pause", "skip", "stop", "loop", "shuffle", "queue", "lyrics", "autoplay"
            ]
        );
    }

    #[test]
    fn votes_show_on_the_skip_button_and_idle_has_no_buttons() {
        let mut s = status();
        s.votes = 1;
        s.votes_needed = 2;
        let (_, rows) = render(&s, 1, 1);
        let json = serde_json::to_value(&rows).unwrap();
        assert_eq!(json[0]["components"][2]["label"], "1/2");
        s.now = None;
        let (embed, rows) = render(&s, 1, 1);
        assert!(rows.is_empty());
        assert_eq!(
            serde_json::to_value(&embed).unwrap()["title"],
            "Nothing playing"
        );
    }

    #[test]
    fn progress_bar_and_state_key() {
        assert_eq!(
            progress(Duration::from_secs(90), Some(Duration::from_secs(180))),
            format!("1:30 {}●{} 3:00", "━".repeat(7), "─".repeat(6))
        );
        assert_eq!(progress(Duration::from_secs(5), None), "0:05");
        let a = status();
        let mut b = status();
        b.position_ms += 4000;
        assert_eq!(
            state_key(&a),
            state_key(&b),
            "position is not a state change"
        );
        b.paused = true;
        assert_ne!(state_key(&a), state_key(&b));
        assert_eq!(clip("abcdef", 4), "abc…");
    }
}
