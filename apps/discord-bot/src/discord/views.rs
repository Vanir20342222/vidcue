//! Embeds and component rows for `/search`, `/queue`, `/lyrics` and `/history`, and the
//! in-memory `/search` result sets the select menu refers to.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption,
};
use tokio::time::Instant;

use super::Data;
use super::components::{Area, CustomId};
use super::nowplaying::COLOUR;
use crate::db::queue::HistoryRow;
use crate::player::queue::{Entry, SourceRef};
use crate::player::{QueueView, Status, bold, escape_markdown, timeparse};

const SEARCH_TTL: Duration = Duration::from_secs(15 * 60);
/// Most `/search` result sets kept at once; the oldest goes first.
const SEARCH_SETS: usize = 256;
const LYRICS_MAX: usize = 3900;

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn line(entry: &Entry) -> String {
    let mut out = bold(&clip(&entry.title, 80));
    if let Some(artist) = &entry.artist {
        out.push_str(&format!(" — {}", escape_markdown(&clip(artist, 40))));
    }
    if let Some(d) = entry.duration() {
        out.push_str(&format!(" · {}", timeparse::format(d)));
    }
    out
}

pub struct SearchSet {
    pub guild: u64,
    pub user: u64,
    pub entries: Vec<Entry>,
    pub selected: Vec<usize>,
    created: Instant,
}

/// `/search` results by id, kept 15 minutes (at most [`SEARCH_SETS`]).
#[derive(Default)]
pub struct Searches {
    next: AtomicU64,
    sets: Mutex<HashMap<u64, SearchSet>>,
}

impl Searches {
    fn sets(&self) -> std::sync::MutexGuard<'_, HashMap<u64, SearchSet>> {
        self.sets.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn insert(&self, guild: u64, user: u64, entries: Vec<Entry>) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let mut sets = self.sets();
        sets.retain(|_, s| s.created.elapsed() < SEARCH_TTL);
        while sets.len() >= SEARCH_SETS {
            // Ids only grow, so the smallest is the oldest.
            let Some(&oldest) = sets.keys().min() else {
                break;
            };
            sets.remove(&oldest);
        }
        sets.insert(
            id,
            SearchSet {
                guild,
                user,
                entries,
                selected: Vec::new(),
                created: Instant::now(),
            },
        );
        id
    }

    /// Records a select-menu choice; `false` when the set is gone or not the user's.
    pub fn select(&self, id: u64, user: u64, values: &[String]) -> bool {
        let mut sets = self.sets();
        let Some(set) = sets.get_mut(&id).filter(|s| s.user == user) else {
            return false;
        };
        set.selected = values
            .iter()
            .filter_map(|v| v.parse().ok())
            .filter(|i| *i < set.entries.len())
            .collect();
        true
    }

    /// The chosen entries (the first result when nothing was selected) and removes the set.
    pub fn take(&self, id: u64, guild: u64, user: u64) -> Option<Vec<Entry>> {
        let mut sets = self.sets();
        let set = sets.get(&id)?;
        if set.user != user || set.guild != guild || set.created.elapsed() >= SEARCH_TTL {
            return None;
        }
        let set = sets.remove(&id)?;
        let picks = if set.selected.is_empty() {
            vec![0]
        } else {
            set.selected
        };
        Some(
            picks
                .into_iter()
                .filter_map(|i| set.entries.get(i).cloned())
                .collect(),
        )
    }
}

pub fn search(entries: &[Entry], guild: u64, id: u64) -> (CreateEmbed, Vec<CreateActionRow>) {
    let list: Vec<String> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| format!("`{}.` {}", i + 1, line(e)))
        .collect();
    let embed = CreateEmbed::new()
        .colour(COLOUR)
        .title("Search results")
        .description(clip(&list.join("\n"), 4000))
        .footer(CreateEmbedFooter::new(
            "Pick songs, then Add or Play next (default: the first).",
        ));
    let options = entries
        .iter()
        .take(25)
        .enumerate()
        .map(|(i, e)| {
            let option = CreateSelectMenuOption::new(
                clip(&format!("{}. {}", i + 1, e.title), 100),
                i.to_string(),
            );
            match &e.artist {
                Some(artist) => option.description(clip(artist, 100)),
                None => option,
            }
        })
        .collect::<Vec<_>>();
    let count = options.len() as u8;
    let id_for = |action| CustomId::new(Area::Search, guild, id, action).to_string();
    let rows = vec![
        CreateActionRow::SelectMenu(
            CreateSelectMenu::new(id_for("pick"), CreateSelectMenuKind::String { options })
                .min_values(1)
                .max_values(count.max(1))
                .placeholder("Choose songs"),
        ),
        CreateActionRow::Buttons(vec![
            CreateButton::new(id_for("add"))
                .label("Add")
                .style(ButtonStyle::Primary),
            CreateButton::new(id_for("next"))
                .label("Play next")
                .style(ButtonStyle::Secondary),
        ]),
    ];
    (embed, rows)
}

pub fn queue(view: &QueueView, guild: u64) -> (CreateEmbed, Vec<CreateActionRow>) {
    let mut text = match &view.now {
        Some(now) => format!("Now: {}\n\n", line(now)),
        None => "Nothing is playing.\n\n".to_owned(),
    };
    if view.entries.is_empty() {
        text.push_str("The queue is empty.");
    }
    for (i, entry) in &view.entries {
        let by = entry
            .requester
            .map_or_else(|| " · autoplay".to_owned(), |u| format!(" · <@{u}>"));
        text.push_str(&format!("`{i}.` {}{by}\n", line(entry)));
    }
    let embed = CreateEmbed::new()
        .colour(COLOUR)
        .title(format!("Queue · {} songs", view.total))
        .description(clip(&text, 4000))
        .footer(CreateEmbedFooter::new(format!(
            "Page {}/{} · {} · loop {}",
            view.page + 1,
            view.pages,
            timeparse::format(view.total_duration),
            view.loop_mode.as_str()
        )));
    if view.pages <= 1 {
        return (embed, Vec::new());
    }
    let page_button = |page: usize, emoji: char, enabled: bool| {
        CreateButton::new(CustomId::new(Area::Queue, guild, 0, &format!("p{page}")).to_string())
            .emoji(emoji)
            .style(ButtonStyle::Secondary)
            .disabled(!enabled)
    };
    let rows = vec![CreateActionRow::Buttons(vec![
        page_button(view.page.saturating_sub(1), '◀', view.page > 0),
        page_button(view.page + 1, '▶', view.page + 1 < view.pages),
    ])];
    (embed, rows)
}

/// The visible part of a lyrics track: around the active line when synced.
pub fn lyrics_text(track: &vidcue_providers::lyrics::Track, position: Option<Duration>) -> String {
    let active = position.and_then(|p| track.active_line(p.as_secs_f64()));
    let start = active.map_or(0, |a| a.saturating_sub(4));
    let mut out = String::new();
    for (i, l) in track.lines.iter().enumerate().skip(start) {
        let text = if Some(i) == active {
            bold(&l.text)
        } else {
            escape_markdown(&l.text)
        };
        if out.len() + text.len() + 1 > LYRICS_MAX {
            out.push('…');
            break;
        }
        out.push_str(&text);
        out.push('\n');
    }
    out
}

pub async fn lyrics(data: &Data, status: Option<&Status>, query: Option<&str>) -> CreateEmbed {
    let embed = CreateEmbed::new().colour(COLOUR);
    let current = status.and_then(|s| s.now.clone());
    let (video, title, artist) = match (query, &current) {
        (Some(q), _) => (None, q.to_owned(), String::new()),
        (None, Some(entry)) => (
            match &entry.source {
                SourceRef::Youtube { video_id, .. } => Some(video_id.clone()),
                SourceRef::Local { .. } => None,
            },
            entry.title.clone(),
            entry.artist.clone().unwrap_or_default(),
        ),
        (None, None) => return embed.description("Nothing is playing; add a song name."),
    };
    let found = tokio::time::timeout(
        Duration::from_secs(10),
        data.catalog.lyrics(video.as_deref(), &title, &artist),
    )
    .await
    .ok()
    .flatten();
    let Some(track) = found else {
        return embed.description(format!("No lyrics found for {}.", bold(&title)));
    };
    let position = status
        .filter(|_| query.is_none() && track.synced())
        .map(Status::position);
    embed
        .title(clip(&format!("Lyrics · {}", track.title), 256))
        .description(lyrics_text(&track, position))
}

pub fn history(rows: &[HistoryRow], page: usize) -> CreateEmbed {
    let text: Vec<String> = rows
        .iter()
        .map(|r| {
            let mut s = format!(
                "<t:{}:R> {}",
                r.played_at_ms / 1000,
                bold(&clip(&r.title, 80))
            );
            if let Some(a) = &r.artist {
                s.push_str(&format!(" — {}", escape_markdown(&clip(a, 40))));
            }
            if r.skipped {
                s.push_str(" · skipped");
            }
            s
        })
        .collect();
    CreateEmbed::new()
        .colour(COLOUR)
        .title(format!("History · page {}", page + 1))
        .description(if text.is_empty() {
            "Nothing here yet.".to_owned()
        } else {
            text.join("\n")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::queue::{LoopMode, test_entry};
    use vidcue_providers::lyrics::{Line, Track};

    #[test]
    fn search_sets_belong_to_their_user() {
        let searches = Searches::default();
        let entries = vec![test_entry("a", Some(1)), test_entry("b", Some(1))];
        let id = searches.insert(9, 1, entries);
        assert!(!searches.select(id, 2, &["1".into()]));
        assert!(searches.take(id, 9, 2).is_none());
        assert!(searches.select(id, 1, &["1".into(), "7".into(), "x".into()]));
        let picked = searches.take(id, 9, 1).unwrap();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].title, "Song b");
        assert!(searches.take(id, 9, 1).is_none(), "used up");
        let id = searches.insert(9, 1, vec![test_entry("c", None)]);
        assert_eq!(
            searches.take(id, 9, 1).unwrap()[0].title,
            "Song c",
            "default first"
        );
    }

    #[test]
    fn search_sets_are_capped_oldest_first() {
        let searches = Searches::default();
        let first = searches.insert(9, 1, vec![test_entry("a", None)]);
        let mut last = first;
        for _ in 0..SEARCH_SETS {
            last = searches.insert(9, 1, vec![test_entry("b", None)]);
        }
        assert_eq!(searches.sets().len(), SEARCH_SETS);
        assert!(
            searches.take(first, 9, 1).is_none(),
            "the oldest was evicted"
        );
        assert!(searches.take(last, 9, 1).is_some());
    }

    #[test]
    fn uploader_text_cannot_form_links_or_formatting() {
        let mut entry = test_entry("a", Some(42));
        entry.title = "[Free Nitro](https://example.org/x) **big**".into();
        entry.artist = Some("[x](https://example.org) <@1> # head".into());
        let text = line(&entry);
        assert!(!text.contains("]("), "{text}");
        assert!(
            text.contains("\\<@1\\>"),
            "an escaped mention renders as text: {text}"
        );
        assert!(text.starts_with("**\\[Free Nitro\\]\\(https://example.org/x\\) \\*\\*big"));
        assert!(!bold("a\nb").contains('\n'));
        let view = QueueView {
            now: Some(entry.clone()),
            entries: vec![(1, entry)],
            total: 1,
            page: 0,
            pages: 1,
            total_duration: Duration::ZERO,
            loop_mode: LoopMode::Off,
        };
        let json = serde_json::to_value(queue(&view, 5).0).unwrap();
        let description = json["description"].as_str().unwrap();
        assert!(!description.contains("]("), "{description}");
    }

    #[test]
    fn search_view_has_a_select_and_two_buttons() {
        let entries: Vec<Entry> = (0..30).map(|i| test_entry(&format!("{i}"), None)).collect();
        let (_, rows) = search(&entries, 5, 3);
        let json = serde_json::to_value(&rows).unwrap();
        let select = &json[0]["components"][0];
        assert_eq!(select["custom_id"], "v1:s:5:3:pick");
        assert_eq!(select["options"].as_array().unwrap().len(), 25);
        assert_eq!(select["max_values"], 25);
        assert_eq!(json[1]["components"][1]["custom_id"], "v1:s:5:3:next");
    }

    #[test]
    fn queue_pages_have_buttons_only_when_needed() {
        let view = QueueView {
            now: Some(test_entry("n", None)),
            entries: vec![(11, test_entry("x", Some(42)))],
            total: 11,
            page: 1,
            pages: 2,
            total_duration: Duration::from_secs(1980),
            loop_mode: LoopMode::Off,
        };
        let (embed, rows) = queue(&view, 5);
        let json = serde_json::to_value(&embed).unwrap();
        let text = json["description"].as_str().unwrap();
        assert!(
            text.contains("`11.` **Song x**") && text.contains("<@42>"),
            "{text}"
        );
        let buttons = serde_json::to_value(&rows).unwrap();
        assert_eq!(buttons[0]["components"][0]["custom_id"], "v1:q:5:0:p0");
        assert_eq!(buttons[0]["components"][1]["disabled"], true);
        let single = QueueView {
            pages: 1,
            page: 0,
            ..view
        };
        assert!(queue(&single, 5).1.is_empty());
    }

    #[test]
    fn synced_lyrics_start_near_the_active_line() {
        let track = Track {
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            duration: 60.0,
            instrumental: false,
            lines: (0..20)
                .map(|i| Line {
                    at_ms: Some(i * 1000),
                    text: format!("line {i}"),
                    ..Default::default()
                })
                .collect(),
        };
        let text = lyrics_text(&track, Some(Duration::from_millis(10_500)));
        assert!(text.starts_with("line 6\n"), "{text}");
        assert!(text.contains("**line 10**"), "{text}");
        assert!(lyrics_text(&track, None).starts_with("line 0\n"));
    }
}
