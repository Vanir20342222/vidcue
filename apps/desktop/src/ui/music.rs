//! The music stage: what the Watch page shows instead of video for songs, radio stations and
//! "play as audio". Four styles (classic, vinyl, VU, orbit, each with a full-bleed variant)
//! over a blurred-artwork backdrop, with the same transport under all of them.

use rune::{Color, Cx, Drag, El, Phase, SurfaceFit, Tx, col, el, icon, row, spacer, text};

use crate::app::App;
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::mpv::{BAR_H, BAR_MUSIC};
use crate::player::session::{self, Now, Repeat, Source};
use crate::theme::ty;
use crate::ui::widgets;

#[path = "music_visuals.rs"]
mod visuals;
use visuals::{Style, parse_style, visual_width};

const RADIUS: f32 = 18.0;

pub fn stage(app: &App, cx: &mut Cx<App>, w: f32, h: f32) -> El {
    let _ = cx;
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let (style, full_cfg) = parse_style(&app.config.music_player_style);
    let full = full_cfg || p.fullscreen;
    let radius = if full { 0.0 } else { RADIUS };
    let playing = p.playing() && now.error.is_none() && !now.resolving;
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    let mut root = el()
        .key("music-stage")
        .w(w)
        .h(h)
        .radius(radius)
        .clip_rounded(radius)
        .fill(Color::BLACK)
        .hover_group();
    root = root.child(fill_all(backdrop(app, now, w, h)));

    // Layout: the visual beside the controls on wide stages, above them on tall ones.
    let pad = if full { 44.0 } else { 28.0 };
    let top = 64.0;
    let side_by_side = w >= h * 1.25;
    let (s, info_w) = if side_by_side {
        let s = (h - top - pad).min(w * 0.4).max(140.0);
        (
            s,
            (w - visual_width(style, s) - pad * 3.0).clamp(260.0, 520.0),
        )
    } else {
        let s = (w - pad * 2.0).min((h - top) * 0.42).max(140.0);
        (s, (w - pad * 2.0).clamp(260.0, 560.0))
    };
    let visual = match style {
        Style::Classic => visuals::classic(app, now, s),
        Style::Vinyl => visuals::vinyl(app, now, s, playing),
        Style::Vu => visuals::vu(app, now, s, app.theme.dot_matrix),
        Style::Orbit => visuals::orbit(app, now, s, playing),
    };
    let visual = el().key("music-visual").child(visual);
    let info = info_block(
        app,
        now,
        info_w,
        Title { full, lines: 2 },
        None,
        lyrics_toggle(app),
        false,
    );
    let content = if side_by_side {
        row().center_y().gap(pad * 1.6).child(visual).child(info)
    } else {
        col()
            .items_center()
            .gap(pad * 0.8)
            .child(visual)
            .child(info)
    };
    root = root.child(
        el().pin(Some(0.0), Some(top * 0.6), Some(0.0), Some(0.0))
            .center()
            .child(content),
    );

    // Full screen.
    root = root.child(
        el().key("music-full")
            .pin(None, Some(14.0), Some(14.0), None)
            .group_opacity(if p.fullscreen { 0.0 } else { 1.0 }, 1.0)
            .child(
                widgets::overlay_button(
                    if p.fullscreen {
                        &ic::FULLSCREEN_EXIT
                    } else {
                        &ic::FULLSCREEN
                    },
                    "Full screen (f)",
                    38.0,
                )
                .on_press_tx(|s: &mut App, tx: &mut Tx| {
                    s.player.fullscreen = !s.player.fullscreen;
                    tx.toggle_full_screen();
                }),
            ),
    );
    el().key("music-stage-wrap").w(w).h(h).child(root.shadow(
        if full { 0.0 } else { 18.0 },
        50.0,
        Color::BLACK.alpha(0.45),
    ))
}

/// Huge blurred artwork, palette mesh and grain, under a scrim that keeps white text legible.
pub(crate) fn backdrop(app: &App, now: &Now, w: f32, h: f32) -> El {
    let mut b = el()
        .w(w)
        .h(h)
        .fill(Color::BLACK.mix(app.theme.accent, 0.12));
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if let Some(img) = app
        .images
        .get(&thumb_url(&now.media, Size::SQUARE), Size::SQUARE)
    {
        b = b.child(
            el().pin(
                Some(-w * 0.2),
                Some(-h * 0.2),
                Some(-w * 0.2),
                Some(-h * 0.2),
            )
            .pixels_fit(img.pixels(), SurfaceFit::Fill)
            .blur(60.0)
            .opacity(0.75)
            .inert(),
        );
    }
    if app.prefs.effects {
        b = b.child(fill_all(crate::fx::mesh(7, 0.12)).opacity(0.28).inert());
    }
    b = b.child(
        fill_all(el())
            .gradient(Color::BLACK.alpha(0.25), Color::BLACK.alpha(0.68))
            .inert(),
    );
    if app.prefs.effects {
        b = b.child(fill_all(crate::fx::grain(0.05)).inert());
    }
    b
}

/// Title, status, seek bar, transport and volume.
/// `split` says whether Now Playing's panel is a column (wide) or a sheet (narrow), for its
/// Up next control.
/// How the info block's title is set: the full-screen stage's size, and how many lines it
/// may take.
#[derive(Clone, Copy)]
struct Title {
    full: bool,
    lines: usize,
}

fn info_block(
    app: &App,
    now: &Now,
    w: f32,
    title: Title,
    actions: Option<El>,
    tail: El,
    split: bool,
) -> El {
    let Title {
        full,
        lines: title_lines,
    } = title;
    let t = &app.theme;
    let p = &app.player;
    let radio = matches!(now.source, Source::Radio);
    let live = radio || now.live;
    let white = Color::WHITE;
    // Now Playing's hero (it passes `actions`) is a fixed-height block: a one-line display
    // title, status folded into the seek bar's time row, and volume and Up next sharing the
    // transport row, so the cover can take the height.
    let np = actions.is_some();
    // A compact hero (two title lines) keeps only the heart and "…" beside the title.
    let actions_w = if title_lines > 1 {
        ACTIONS_COMPACT_W
    } else {
        ACTIONS_W
    };
    let title_font = if full || np { ty::DISPLAY } else { ty::H1 };
    let subtitle = if radio {
        p.snap
            .title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| now.media.creator.clone())
    } else {
        now.media.creator.clone()
    };
    let mut c = col().key("music-info").w(w).gap(16.0);
    let mut head = col().gap(4.0).child(
        text(&now.media.title)
            .font(title_font)
            .color(white)
            .wrap()
            .max_lines(title_lines)
            .selectable(true),
    );
    if !subtitle.is_empty() {
        head = head.child(
            text(subtitle)
                .font(ty::H3)
                .color(white.alpha(0.72))
                .max_lines(1),
        );
    }
    if live {
        head = head.child(
            row()
                .gap(8.0)
                .center_y()
                .pt(4.0)
                .child(
                    el().size(8.0, 8.0).radius(4.0).fill(t.error).child(
                        crate::fx::pulse(0, 4, 1.6, 10.0)
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .radius(4.0),
                    ),
                )
                .child(text("Live").font(ty::BADGE).color(white)),
        );
    }
    c = match actions {
        Some(a) => c.child(
            row()
                .w_full()
                .gap(16.0)
                .center_y()
                .child(head.w((w - actions_w).max(160.0)))
                .child(spacer())
                .child(a),
        ),
        None => c.child(head),
    };

    let failed = now.error.as_deref().map(|e| failed_status(app, e, true));
    let busy = now.resolving || (!p.snap.loaded && p.unavailable.is_none()) || p.snap.buffering;
    if np {
        let status: Option<El> = if failed.is_some() {
            failed
        } else if busy {
            let mut r = row()
                .gap(8.0)
                .center_y()
                .child(super::watch_controls::spinner(t.accent).size(14.0, 14.0));
            if !now.resolving {
                r = r.child(
                    text("Buffering…")
                        .font(ty::SMALL_STRONG)
                        .color(white.alpha(0.85)),
                );
            }
            Some(r)
        } else {
            p.unavailable.as_ref().filter(|_| !app.offline()).map(|u| {
                text(u)
                    .font(ty::SMALL)
                    .color(white.alpha(0.75))
                    .max_lines(1)
            })
        };
        if live {
            if let Some(st) = status {
                c = c.child(st);
            }
        } else {
            c = c.child(seek_bar_with(app, w, status));
        }
        return c.child(np_transport(app, w, live, split));
    }
    if let Some(f) = failed {
        c = c.child(f);
    } else if busy {
        let mut status = row()
            .gap(12.0)
            .center_y()
            .child(super::watch_controls::spinner(t.accent));
        if !now.resolving {
            status = status.child(
                text("Buffering…")
                    .font(ty::SMALL_STRONG)
                    .color(white.alpha(0.85)),
            );
        }
        c = c.child(status);
    } else if let Some(u) = p.unavailable.as_ref().filter(|_| !app.offline()) {
        c = c.child(text(u).font(ty::SMALL).color(white.alpha(0.75)).wrap());
    }
    if !live && now.error.is_none() {
        c = c.child(seek_bar(app, w));
    }

    // Transport.
    let flag = |glyph: &'static rune::Icon, label: &str, on: bool| {
        widgets::overlay_button(glyph, label, 40.0)
            .role("switch")
            .opacity(if on { 1.0 } else { 0.55 })
            .fill(if on {
                white.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
    };
    let (rglyph, rlabel) = match p.repeat {
        Repeat::One => (&ic::REPEAT_ONE, "Repeat one"),
        Repeat::All => (&ic::REPEAT, "Repeat all"),
        Repeat::Off => (&ic::REPEAT, "Repeat off"),
    };
    let play = primary_button(app, "music", 68.0, 30.0, white, Color::BLACK).shadow(
        6.0,
        18.0,
        rune::Color::BLACK.alpha(0.35),
    );
    let mut transport = row().key(TRANSPORT_KEY).gap(14.0).center_y().w_full();
    if !live {
        transport = transport.child(
            flag(&ic::SHUFFLE, "Shuffle", p.shuffle)
                .on_press(|s: &mut App| s.player.shuffle = !s.player.shuffle),
        );
    }
    transport = transport
        .child(spacer())
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 46.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 46.0)
                .on_press(|s: &mut App| session::next(s, false)),
        )
        .child(spacer());
    if !live {
        transport = transport.child(flag(rglyph, rlabel, p.repeat != Repeat::Off).on_press(
            |s: &mut App| {
                s.player.repeat = match s.player.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            },
        ));
    }
    c = c.child(transport);

    let vol_glyph = if p.snap.muted || p.volume == 0.0 {
        &ic::MUTE
    } else if p.volume < 50.0 {
        &ic::VOLUME_LOW
    } else {
        &ic::VOLUME
    };
    c.child(
        row()
            .gap(10.0)
            .center_y()
            .w_full()
            .child(
                widgets::overlay_button(vol_glyph, "Mute (m)", 36.0)
                    .on_press(|s: &mut App| s.player.toggle_mute()),
            )
            .child(el().w((w - 130.0).clamp(80.0, 220.0)).child(
                super::watch_controls::volume_slider(
                    app,
                    "vol-music",
                    (w - 130.0).clamp(80.0, 220.0),
                ),
            ))
            .child(spacer())
            .child(tail),
    )
}

/// Retries the failed item at the same place: the full player's, the compact player's and the
/// capsule's "Try again".
pub fn retry(s: &mut App, tx: &mut Tx) {
    if let Some(n) = &mut s.player.now {
        n.error = None;
        n.renewed = false;
    }
    session::retry(s, tx)
}

/// What the transport's primary slot (where play/pause sits) shows. A failed item gets the
/// action that helps with its failure there (Retry, Sign in, Next or Remove), a retry or a new
/// load in flight gets a spinner, so the big button is never a play/pause that can't do
/// anything. The full player, the compact player and the capsule all follow this one rule.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Primary {
    Play,
    Pause,
    Loading,
    Recover(Recovery),
}

pub fn primary_state(app: &App) -> Primary {
    let p = &app.player;
    match &p.now {
        Some(n) if n.error.is_some() => {
            Primary::Recover(recovery(app).unwrap_or(Recovery::Retry))
        }
        Some(n) if n.resolving => Primary::Loading,
        _ if p.snap.paused || p.snap.eof => Primary::Play,
        _ => Primary::Pause,
    }
}

/// Width the primary slot takes at `d` pt: the disc, or the wider labelled recovery pill once
/// the item failed. Layouts that centre the transport (the capsule, Now Playing's middle) size
/// their middle from this so the controls stay centred either way.
pub fn primary_width(app: &App, d: f32) -> f32 {
    match primary_state(app) {
        Primary::Recover(r) => recover_width(r, d),
        _ => d,
    }
}

/// The labelled recovery pill's width for a `d`-pt slot: room for the mark and the word.
fn recover_width(r: Recovery, d: f32) -> f32 {
    let base = (d * 1.7).round().max(d + 48.0);
    match r {
        Recovery::SignIn | Recovery::Remove => base + (d * 0.3).round().max(10.0),
        _ => base,
    }
}

/// The key suffix for a recovery action: `{prefix}-retry`, `-signin`, `-skip`, `-remove`.
pub fn recovery_key(r: Recovery) -> &'static str {
    match r {
        Recovery::Retry => "retry",
        Recovery::SignIn => "signin",
        Recovery::Next => "skip",
        Recovery::Remove => "remove",
    }
}

/// A small text button offering Retry beside a primary recovery that isn't Retry, keyed
/// `{prefix}-retry`, so a hiccup can still be retried. `fg` is its text colour.
pub fn secondary_retry(app: &App, prefix: &str, fg: Color) -> El {
    match recovery(app) {
        Some(r) if offers_retry_too(r) => row()
            .key(format!("{prefix}-retry"))
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(14.0)
            .role("button")
            .label("Retry")
            .help("Try playing this again")
            .cursor(rune::Cursor::Pointer)
            .hover(fg.alpha(0.12))
            .press_scale(0.95)
            .on_press_tx(retry)
            .child(icon(&ic::REFRESH, 13.0).color(fg).inert())
            .child(text("Retry").font(ty::SMALL_STRONG).color(fg).inert()),
        _ => el(),
    }
}

/// The primary slot as a `d`-pt disc in `fill` with a `glyph`-pt mark in `fg`. Keyed
/// `{prefix}-play`, or `{prefix}-retry` / `-signin` / `-skip` / `-remove` while it offers a
/// recovery: then it is a labelled pill, so recovery is never an unlabelled arrow.
pub fn primary_button(app: &App, prefix: &str, d: f32, glyph: f32, fill: Color, fg: Color) -> El {
    let state = primary_state(app);
    let b = el()
        .h(d)
        .radius(d / 2.0)
        .center()
        .fill(fill)
        .role("button")
        .cursor(rune::Cursor::Pointer);
    match state {
        Primary::Recover(r) => {
            let (word, glyph_icon, help) = recovery_label(r);
            b.key(format!("{prefix}-{}", recovery_key(r)))
                .w(recover_width(r, d))
                .label(word)
                .help(help)
                .press_scale(0.94)
                .hover(fill.mix(app.theme.accent, 0.12))
                .on_press_tx(move |s: &mut App, tx: &mut Tx| recover(s, tx, r))
                .child(
                    row()
                        .gap((d * 0.12).round().max(6.0))
                        .center_y()
                        .inert()
                        .child(icon(glyph_icon, (glyph * 0.72).round()).color(fg))
                        .child(
                            text(word)
                                .font(if d >= 56.0 { ty::H3 } else { ty::BODY_STRONG })
                                .color(fg),
                        ),
                )
        }
        Primary::Loading => b
            .w(d)
            .key(format!("{prefix}-play"))
            .label("Loading")
            .child(super::watch_controls::spinner_sized(fg, (glyph * 1.05).round()).inert()),
        Primary::Play | Primary::Pause => {
            let play = state == Primary::Play;
            b.w(d)
                .key(format!("{prefix}-play"))
                .label(if play { "Play (k)" } else { "Pause (k)" })
                .press_scale(0.92)
                .hover(fill.mix(app.theme.accent, 0.12))
                .on_press(|s: &mut App| s.player.toggle_pause())
                .child(icon(if play { &ic::PLAY } else { &ic::PAUSE }, glyph).color(fg))
        }
    }
}

/// What kind of failure the engine's message describes, so the player can offer the action
/// that actually helps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FailKind {
    /// Connection trouble: worth retrying.
    Network,
    /// Needs a signed-in session (members-only, private, bot check).
    SignIn,
    /// Age-restricted: needs a signed-in, age-verified session.
    AgeRestricted,
    /// Removed, blocked or otherwise gone: retrying won't help.
    Unavailable,
    /// Anything else.
    Unknown,
}

pub fn failure_kind(err: &str) -> FailKind {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&[
        "age-restricted",
        "age restricted",
        "confirm your age",
        "inappropriate",
    ]) {
        FailKind::AgeRestricted
    } else if has(&[
        "sign in",
        "sign-in",
        "signin",
        "log in",
        "login",
        "not a bot",
        "cookies",
        "members-only",
        "members only",
        "private video",
    ]) {
        FailKind::SignIn
    } else if has(&[
        "unavailable",
        "not available",
        "removed",
        "deleted",
        "does not exist",
        "no longer",
        "blocked in your country",
        "copyright",
        "terminated",
    ]) {
        FailKind::Unavailable
    } else if has(&[
        "network",
        "timed out",
        "timeout",
        "connection",
        "dns",
        "offline",
        "unreachable",
        "stopped answering",
        "reset by peer",
    ]) {
        FailKind::Network
    } else {
        FailKind::Unknown
    }
}

/// A plain-language reason for a playback failure, when the engine's message says which kind
/// it is; `None` leaves the generic "Couldn't play this".
pub fn failure_reason(err: &str) -> Option<&'static str> {
    match failure_kind(err) {
        FailKind::AgeRestricted => Some("Age-restricted: sign in to play it"),
        FailKind::SignIn => Some("Sign in to play this"),
        FailKind::Unavailable => Some("This isn't available"),
        FailKind::Network => Some("Network problem: check your connection"),
        FailKind::Unknown => None,
    }
}

/// The action that helps for a failure: Retry for a connection problem (or one we can't
/// name), Sign in when the item needs a session, Next when it's gone and something follows,
/// else Remove (stop it) when it's gone and nothing follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recovery {
    Retry,
    SignIn,
    Next,
    Remove,
}

pub fn recovery_for(kind: FailKind, has_next: bool) -> Recovery {
    match kind {
        FailKind::Network | FailKind::Unknown => Recovery::Retry,
        FailKind::SignIn | FailKind::AgeRestricted => Recovery::SignIn,
        FailKind::Unavailable if has_next => Recovery::Next,
        FailKind::Unavailable => Recovery::Remove,
    }
}

/// The recovery for the current item, when it failed.
pub fn recovery(app: &App) -> Option<Recovery> {
    let err = app.player.now.as_ref()?.error.as_deref()?;
    Some(recovery_for(failure_kind(err), has_next(app)))
}

/// Whether a secondary Retry is worth offering beside the primary recovery action: always
/// for sign-in (it may have been a hiccup), and for an unavailable item only as a fallback.
pub fn offers_retry_too(r: Recovery) -> bool {
    matches!(r, Recovery::SignIn | Recovery::Next | Recovery::Remove)
}

/// Runs a recovery action.
pub fn recover(s: &mut App, tx: &mut Tx, r: Recovery) {
    match r {
        Recovery::Retry => retry(s, tx),
        Recovery::SignIn => s.go_root(crate::app::Route::Account),
        Recovery::Next => session::next(s, false),
        Recovery::Remove => session::stop(s),
    }
}

/// The label and glyph a recovery action shows.
pub fn recovery_label(r: Recovery) -> (&'static str, &'static rune::Icon, &'static str) {
    match r {
        Recovery::Retry => ("Retry", &ic::REFRESH, "Try playing this again"),
        Recovery::SignIn => ("Sign in", &ic::USER, "Open Accounts to sign in"),
        Recovery::Next => ("Next", &ic::NEXT, "Skip to the next item"),
        Recovery::Remove => ("Remove", &ic::CLOSE, "Stop and clear this item"),
    }
}

/// The one-line status for a failed item: the reason when the engine names one, else
/// "Couldn't play this"; the engine's own message on hover.
pub fn failed_status(app: &App, err: &str, on_glass: bool) -> El {
    let t = &app.theme;
    row()
        .key("np-failed")
        .gap(8.0)
        .center_y()
        .help(err.to_owned())
        .child(icon(&ic::WARNING, 15.0).color(t.error))
        .child(
            text(failure_reason(err).unwrap_or("Couldn't play this"))
                .font(ty::SMALL_STRONG)
                .color(if on_glass { Color::WHITE } else { t.text })
                .max_lines(1),
        )
}

/// Whether Next has somewhere to go: a queued entry or the rest of the list.
pub fn has_next(app: &App) -> bool {
    let p = &app.player;
    !p.visible_queue().is_empty() || !p.context_items().is_empty()
}

/// Width of the transport's middle: shuffle, previous, play, next, repeat.
const NP_CENTER_W: f32 = 40.0 + 46.0 + 68.0 + 46.0 + 40.0 + 4.0 * 12.0;

/// Now Playing's transport row: volume on the left, shuffle · previous · play · next · repeat
/// centred on the block, the labelled Up next control on the right.
fn np_transport(app: &App, w: f32, live: bool, split: bool) -> El {
    let p = &app.player;
    let white = Color::WHITE;
    // The middle widens for the labelled Retry pill, so the transport stays centred.
    let center_w = NP_CENTER_W - 68.0 + primary_width(app, 68.0);
    let zone = ((w - center_w) / 2.0).max(0.0).floor();
    let flag = |glyph: &'static rune::Icon, label: &str, on: bool| {
        widgets::overlay_button(glyph, label, 40.0)
            .role("switch")
            .checked(on)
            .opacity(if on { 1.0 } else { 0.55 })
            .fill(if on {
                white.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
    };
    let (rglyph, rlabel) = match p.repeat {
        Repeat::One => (&ic::REPEAT_ONE, "Repeat one"),
        Repeat::All => (&ic::REPEAT, "Repeat all"),
        Repeat::Off => (&ic::REPEAT, "Repeat off"),
    };
    let play = primary_button(app, "music", 68.0, 30.0, white, Color::BLACK).shadow(
        6.0,
        18.0,
        rune::Color::BLACK.alpha(0.35),
    );
    let slot = |e: El| el().w(40.0).h(40.0).center().child(e);
    let center = row()
        .w(center_w)
        .gap(12.0)
        .center_y()
        .child(slot(if live {
            el()
        } else {
            flag(&ic::SHUFFLE, "Shuffle", p.shuffle)
                .on_press(|s: &mut App| s.player.shuffle = !s.player.shuffle)
        }))
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 46.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 46.0)
                .on_press(|s: &mut App| session::next(s, false)),
        )
        .child(slot(if live {
            el()
        } else {
            flag(rglyph, rlabel, p.repeat != Repeat::Off).on_press(|s: &mut App| {
                s.player.repeat = match s.player.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            })
        }));
    let vol_glyph = if p.snap.muted || p.volume == 0.0 {
        &ic::MUTE
    } else if p.volume < 50.0 {
        &ic::VOLUME_LOW
    } else {
        &ic::VOLUME
    };
    // Room for the mute button, then a clear gap before shuffle.
    let slider_w = (zone - 64.0).clamp(0.0, 140.0);
    let mut volume = row().w(zone).gap(4.0).center_y().child(
        widgets::overlay_button(vol_glyph, "Mute (m)", 36.0)
            .on_press(|s: &mut App| s.player.toggle_mute()),
    );
    if slider_w >= 48.0 {
        volume = volume.child(el().w(slider_w).child(super::watch_controls::volume_slider(
            app,
            "vol-music",
            slider_w,
        )));
    }
    // Below about 128 pt the control drops its count from the label (a badge carries it), but
    // it always stays a labelled control.
    let up_next = super::watch::up_next_button(app, split, true, zone < 128.0);
    row()
        .key(TRANSPORT_KEY)
        .w(w)
        .center_y()
        .child(volume)
        .child(center)
        .child(row().w(zone).justify_end().center_y().child(up_next))
}

/// The lyrics toggle under the full-screen stage.
fn lyrics_toggle(app: &App) -> El {
    let lyrics_on = app.prefs.show_lyrics;
    widgets::overlay_button(
        &ic::LYRICS,
        if lyrics_on {
            "Hide lyrics"
        } else {
            "Show lyrics"
        },
        38.0,
    )
    .opacity(if lyrics_on { 1.0 } else { 0.6 })
    .on_press(|s: &mut App| s.edit_prefs(|p| p.show_lyrics = !p.show_lyrics))
}

/// The transport row's key: narrow Now Playing ends its Up next sheet just above it.
pub const TRANSPORT_KEY: &str = "np-transport";

/// Height reserved under the visual in [`immersive`] for the title and actions, seek bar,
/// transport and volume. The info block is top-aligned in it, so nothing below the visual
/// moves when the style changes.
pub const INFO_H: f32 = 220.0;
/// [`INFO_H`] for a compact hero, whose title may take two lines.
pub const INFO_H_COMPACT: f32 = 266.0;
const BLOCK_GAP: f32 = 28.0;
/// The info area is at least this wide (it is the cover's width when the cover is wider), so
/// volume, transport and Up next share one row.
pub const INFO_MIN_W: f32 = 540.0;
/// Below this hero width Now Playing is compact: the title may wrap to two lines and the
/// secondary actions fold into "…" beside the heart, so nothing truncates the title.
pub const COMPACT_HERO_W: f32 = 640.0;
/// Room kept beside the title for the icon actions (up to five 40 pt buttons).
const ACTIONS_W: f32 = 236.0;
/// The compact hero's actions: the heart and "…".
const ACTIONS_COMPACT_W: f32 = 104.0;
/// The slot is the cover's square frame: every style (VU and vinyl's arm included) is drawn
/// inside it at the same width and position, so switching styles never moves anything.
const SLOT_RATIO: f32 = 1.0;

/// Now Playing's main block: the chosen visual centred in a fixed slot, with the title,
/// `actions`, seek bar and transport under it in a fixed-height area. `size_w` × `h` sizes the
/// slot; pass the same values whatever the style, panel or lyrics state to keep every control
/// at the same coordinates.
pub fn immersive(app: &App, size_w: f32, h: f32, actions: El, split: bool) -> El {
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let (style, _) = parse_style(&app.config.music_player_style);
    let playing = p.playing() && now.error.is_none() && !now.resolving;
    let compact = is_compact(size_w, split);
    let info_h = if compact { INFO_H_COMPACT } else { INFO_H };
    let s = slot_side_for(size_w, h, info_h);
    // Each visual fills the square slot; vinyl, whose arm reaches past the record, shrinks
    // just enough to keep the arm inside it.
    let vs = (s * SLOT_RATIO / visual_width(style, 1.0)).min(s).floor();
    let visual = match style {
        Style::Classic => visuals::classic(app, now, vs),
        Style::Vinyl => visuals::vinyl(app, now, vs, playing),
        Style::Vu => visuals::vu(app, now, vs, app.theme.dot_matrix),
        Style::Orbit => visuals::orbit(app, now, vs, playing),
    };
    let info_w = s.max(INFO_MIN_W).min(size_w);
    col()
        .key("np-block")
        .items_center()
        .gap(BLOCK_GAP)
        .child(
            el().key("music-slot")
                .w((s * SLOT_RATIO).min(size_w))
                .h(s)
                .center()
                .child(el().key("music-visual").child(visual)),
        )
        .child(
            el().key("music-info-slot")
                .w(info_w)
                .h(info_h)
                .child(info_block(
                    app,
                    now,
                    info_w,
                    Title {
                        full: false,
                        lines: if compact { 2 } else { 1 },
                    },
                    Some(actions),
                    el(),
                    split,
                )),
        )
}

/// The slot's height for a `w` × `h` room: as tall as the room allows above the info area,
/// never wider than the room.
/// Whether a Now Playing hero `size_w` wide is compact (beside the panel, under
/// [`COMPACT_HERO_W`]).
pub fn is_compact(size_w: f32, split: bool) -> bool {
    split && size_w < COMPACT_HERO_W
}

fn slot_side_for(w: f32, h: f32, info_h: f32) -> f32 {
    (h - info_h - BLOCK_GAP)
        .min(w / SLOT_RATIO)
        .max(140.0)
        .floor()
}

/// The visual styles, for Now Playing's style menu: (label, saved value, selected).
pub fn styles(app: &App) -> Vec<(&'static str, String, bool)> {
    let (current, full) = parse_style(&app.config.music_player_style);
    Style::ALL
        .into_iter()
        .map(|st| (st.label(), st.config_value(full), st == current))
        .collect()
}

/// The seek bar: the played part follows playback live; drag to seek.
fn seek_bar(app: &App, w: f32) -> El {
    seek_bar_with(app, w, None)
}

/// [`seek_bar`] with `status` (buffering, unavailable) centred between the two times, so a
/// passing status never changes the block's height.
fn seek_bar_with(app: &App, w: f32, status: Option<El>) -> El {
    let t = &app.theme;
    let p = &app.player;
    let dur = p.snap.duration.unwrap_or(0.0);
    p.lives.bars[BAR_MUSIC].set_width(w, p.snap.duration.map_or(0.0, |d| (p.snap.time / d) as f32));
    let buffered = p
        .snap
        .cached_until
        .zip(p.snap.duration)
        .map_or(0.0, |(c, d)| (c / d).clamp(0.0, 1.0) as f32);
    let track = el()
        .key("music-seek-track")
        .w(w)
        .h(BAR_H)
        .radius(2.0)
        .fill(Color::WHITE.alpha(0.22))
        .child(
            el().absolute(0.0, 0.0)
                .w(w * buffered)
                .h(BAR_H)
                .radius(2.0)
                .fill(Color::WHITE.alpha(0.28)),
        )
        .child(
            el().absolute(0.0, 0.0)
                .h(BAR_H)
                .radius(2.0)
                .fill(t.accent)
                .live_rect(&p.lives.bars[BAR_MUSIC].rect),
        );
    let mut hit = el()
        .key("music-seek")
        .w(w)
        .h(20.0)
        .cursor(rune::Cursor::Pointer)
        .role("slider")
        .label("Seek")
        .hover_group()
        .child(el().absolute(0.0, 8.0).child(track));
    if let Some(f) = p.seek_preview {
        let x = f * w;
        hit = hit
            .child(
                el().absolute(x - 7.0, 3.0)
                    .size(14.0, 14.0)
                    .radius(7.0)
                    .fill(Color::WHITE)
                    .shadow(1.0, 6.0, Color::BLACK.alpha(0.4)),
            )
            .child(
                el().absolute((x - 34.0).clamp(0.0, (w - 68.0).max(0.0)), -32.0)
                    .w(68.0)
                    .h(26.0)
                    .radius(8.0)
                    .center()
                    .fill(Color::BLACK.alpha(0.75))
                    .child(
                        text(crate::player::mpv::clock(f as f64 * dur))
                            .font(ty::NUM)
                            .color(Color::WHITE),
                    ),
            );
    }
    let hit = hit.on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
        tx.instant();
        let f = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
        if d.phase == Phase::Up {
            s.player.seek_preview = None;
            if let Some(dur) = s.player.snap.duration {
                s.player.seek_to(f as f64 * dur, true);
            }
        } else {
            s.player.seek_preview = Some(f);
        }
    });
    let total = p
        .snap
        .duration
        .map(crate::player::mpv::clock)
        .unwrap_or_default();
    col().gap(2.0).w(w).child(hit).child(
        row()
            .w_full()
            .child(
                text("00:00:00")
                    .live_text(&p.lives.time)
                    .font(ty::NUM)
                    .color(Color::WHITE.alpha(0.7)),
            )
            .child(spacer())
            .child(status.unwrap_or_else(el))
            .child(spacer())
            .child(
                text(total)
                    .key("music-total")
                    .font(ty::NUM)
                    .color(Color::WHITE.alpha(0.7)),
            ),
    )
}

/// The "now playing" mark: three bars that move with the audio level, bottom-aligned in an
/// [`EQ_BOX`](crate::player::mpv::EQ_BOX) square. Every list marks the playing item with it.
pub fn eq_bars(app: &App, color: Color) -> El {
    use crate::player::mpv::EQ_BOX;
    let lv = &app.player.lives;
    let mut b = el().size(EQ_BOX, EQ_BOX).role("img").label("Now playing");
    for live in lv.eq.iter() {
        b = b.child(
            el().absolute(0.0, 0.0)
                .radius(1.0)
                .fill(color)
                .live_rect(live)
                .inert(),
        );
    }
    b
}

/// Height of [`mini_player`], for laying out the narrow sheet above it.
pub const MINI_H: f32 = 132.0;

/// The compact player pinned under narrow Now Playing's Up next / Lyrics sheet: cover, title
/// and artist beside the transport, then a full-width seek bar with both times. What is
/// playing and where it is never leave the screen while the sheet is open.
pub fn mini_player(app: &App, w: f32) -> El {
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let white = Color::WHITE;
    let live = matches!(now.source, Source::Radio) || now.live;
    let cover = 56.0;
    let play = primary_button(app, "mini", 52.0, 24.0, white, Color::BLACK);
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(&now.media.title)
            .font(ty::BODY_STRONG)
            .color(white)
            .max_lines(1),
    );
    if !now.media.creator.is_empty() {
        words = words.child(
            text(&now.media.creator)
                .font(ty::SMALL)
                .color(white.alpha(0.7))
                .max_lines(1),
        );
    }
    let top = row()
        .w_full()
        .gap(14.0)
        .center_y()
        .child(visuals::art(app, now, cover, 8.0, true))
        .child(words)
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 42.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 42.0)
                .on_press(|s: &mut App| session::next(s, false)),
        );
    let mut c = col()
        .key("np-mini")
        .w(w)
        .h(MINI_H)
        .px(18.0)
        .py(14.0)
        .gap(10.0)
        .justify_center()
        .radius(22.0)
        .clip_rounded(22.0)
        .fill(Color::BLACK.alpha(0.42))
        .backdrop_blur(30.0)
        .border(1.0, white.alpha(0.10))
        .child(top);
    if let Some(err) = &now.error {
        // A failed item says so where the seek bar was; Retry takes the play button's place,
        // so the open sheet survives the recovery.
        c = c.child(
            row()
                .key("mini-error")
                .w_full()
                .h(30.0)
                .center_y()
                .child(failed_status(app, err, true)),
        );
    } else if !live {
        c = c.child(seek_bar(app, w - 36.0));
    }
    c
}
