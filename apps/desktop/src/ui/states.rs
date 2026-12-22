//! Page-level failure states: offline, sign-in needed, YouTube refusing, or a plain failure.
//! Each is a centred glyph, one plain-language line and a primary action. The provider's own
//! text never leads; it waits behind "Details" for whoever wants it.

use rune::{Icon, col, el, icon, row, text};

use crate::app::{App, FeedRoute, Route};
use crate::backend::ApiError;
use crate::feed;
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets::{Kind, button};

/// A wifi glyph with a slash through it, for "you're offline".
pub static WIFI_OFF: Icon = Icon {
    name: "wifi-off",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8.8a15 15 0 0 1 4.2-2.6"/><path d="M10.7 5.1A15 15 0 0 1 22 8.8"/><path d="M5 12.6a10 10 0 0 1 5.2-2.6"/><path d="M16.9 11.2a10 10 0 0 1 2.1 1.4"/><path d="M8.5 16.4a5 5 0 0 1 7 0"/><path d="M12 20h.01"/><path d="M3 3l18 18"/></g>"#,
};

/// What went wrong, as far as the person reading the page is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Account,
    Refused,
    Other,
}

/// Sorts an engine error into the four cases the page can explain.
pub fn classify(e: &ApiError) -> Failure {
    if e.needs_account() || e.code == "anonymous_home_empty" {
        return Failure::Account;
    }
    if e.code == "provider_rejected" {
        return Failure::Refused;
    }
    let m = e.message.to_ascii_lowercase();
    let offline = [
        "error sending request",
        "dns",
        "failed to lookup",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "no route to host",
        "timed out",
        "offline",
        "tcp connect",
    ];
    if offline.iter().any(|k| m.contains(k)) {
        Failure::Offline
    } else {
        Failure::Other
    }
}

fn copy(f: Failure, e: &ApiError) -> (&'static Icon, &'static str, String) {
    match f {
        Failure::Offline => (
            &WIFI_OFF,
            "You're offline",
            "Check your connection. Downloads still play.".into(),
        ),
        Failure::Account if e.code == "anonymous_home_empty" => (
            &ic::USER,
            "Sign in for your feed",
            "YouTube has no picks for signed-out visitors right now.".into(),
        ),
        Failure::Account => (
            &ic::USER,
            "Sign in to see this",
            "This page comes from your YouTube account.".into(),
        ),
        Failure::Refused => (
            &ic::GAUGE,
            "YouTube is slowing us down",
            match e.retry_after_ms {
                Some(ms) => format!("Try again in about {} s.", (ms / 1000).max(1)),
                None => "Wait a moment, then try again.".into(),
            },
        ),
        Failure::Other => (
            &ic::WARNING,
            "This page didn't load",
            "Something went wrong on the way. Trying again usually works.".into(),
        ),
    }
}

/// The failure state for a feed page, with Retry (and Sign in when that is the fix).
pub fn feed_error(app: &App, route: &FeedRoute, e: &ApiError, width: f32) -> El {
    let t = &app.theme;
    let f = classify(e);
    let (glyph, title, body) = copy(f, e);
    let tint = match f {
        Failure::Other => t.error,
        _ => t.accent,
    };
    let r = route.clone();
    let retry = button(t, "Try again", Some(&ic::REFRESH), Kind::Primary)
        .key("feed-retry")
        .on_press(move |s: &mut App| feed::ensure(s, &r, true));
    let mut actions = row().gap(10.0).pt(10.0).center_y();
    if f == Failure::Account {
        actions = actions
            .child(
                button(t, "Sign in", Some(&ic::USER), Kind::Primary)
                    .key("feed-sign-in")
                    .on_press(|s: &mut App| s.go_root(Route::Account)),
            )
            .child(
                button(t, "Try again", Some(&ic::REFRESH), Kind::Secondary).on_press({
                    let r = route.clone();
                    move |s: &mut App| feed::ensure(s, &r, true)
                }),
            );
    } else if f == Failure::Offline {
        actions = actions.child(retry).child(
            button(t, "Downloads", Some(&ic::DOWNLOAD), Kind::Secondary)
                .key("feed-downloads")
                .on_press(|s: &mut App| s.go_root(Route::Downloads)),
        );
    } else {
        actions = actions.child(retry);
    }
    let details_key = format!("err-details:{}", route.key());
    let open = app.scratch.contains_key(&details_key);
    // Offline with finished downloads: the message steps up and what you can still play
    // follows it, so offline Home is a page you can use rather than a dead end.
    let offline_files = if f == Failure::Offline {
        downloaded(app)
    } else {
        Vec::new()
    };
    let mut c = col()
        .key("feed-error")
        .w_full()
        .pt(if offline_files.is_empty() { 72.0 } else { 36.0 })
        .pb(48.0)
        .gap(12.0)
        .center()
        .child(
            el().size(88.0, 88.0)
                .radius(44.0)
                .fill(tint.alpha(0.14))
                .center()
                .child(icon(glyph, 38.0).color(tint)),
        )
        .child(text(title).font(ty::H2).color(t.text).pt(8.0))
        .child(
            text(body)
                .font(ty::BODY)
                .color(t.muted)
                .max_w(440.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .child(actions);
    if f != Failure::Account && !e.message.is_empty() {
        let k = details_key.clone();
        c = c.child(
            row()
                .key("feed-error-details")
                .gap(6.0)
                .pt(8.0)
                .center_y()
                .role("button")
                .label(if open { "Hide details" } else { "Details" })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| {
                    if s.scratch.remove(&k).is_none() {
                        s.scratch.insert(k.clone(), String::new());
                    }
                })
                .child(
                    text(if open { "Hide details" } else { "Details" })
                        .font(ty::SMALL_STRONG)
                        .color(t.faint),
                )
                .child(icon(if open { &ic::UP } else { &ic::DOWN }, 12.0).color(t.faint)),
        );
        if open {
            c = c.child(
                el().max_w(520.0)
                    .px(14.0)
                    .py(10.0)
                    .radius(sz::R_MD)
                    .fill(t.surface)
                    .border(1.0, t.hairline)
                    .child(
                        text(&e.message)
                            .font(ty::SMALL)
                            .color(t.muted)
                            .wrap()
                            .selectable(true),
                    ),
            );
        }
    }
    if offline_files.is_empty() {
        return c;
    }
    col()
        .key("offline-page")
        .w_full()
        .child(c)
        .child(downloaded_grid(app, &offline_files, width))
}

/// Finished downloads whose file is still on disk, newest first, with that file's path.
fn downloaded(app: &App) -> Vec<(vidcue_core::Media, std::path::PathBuf, bool)> {
    app.downloads
        .queue
        .jobs
        .iter()
        .rev()
        .filter(|j| j.state == vidcue_core::JobState::Done)
        .filter_map(|j| {
            let path = j.outputs.iter().find(|p| p.is_file())?.clone();
            Some((j.media.clone(), path, j.options.audio))
        })
        .collect()
}

/// "Downloaded": the files that play without a connection, on the shared grid.
fn downloaded_grid(
    app: &App,
    files: &[(vidcue_core::Media, std::path::PathBuf, bool)],
    width: f32,
) -> El {
    use crate::images::{Size, thumb_url};
    use crate::ui::widgets;
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let (cols, card_w) = widgets::grid_cols(inner, widgets::Aspect::Wide);
    let art_h = card_w * 9.0 / 16.0;
    let mut grid = col().w_full().px(sz::PAGE_PAD).gap(20.0);
    for chunk in files.chunks(cols.max(1)).take(3) {
        let mut r = row().w_full().gap(widgets::GRID_GAP).items_start();
        for (m, path, audio) in chunk {
            let mut art = el()
                .w(card_w)
                .h(art_h)
                .radius(sz::R_CARD)
                .clip_rounded(sz::R_CARD)
                .fill(t.raised);
            art = match app.images.get(&thumb_url(m, Size::CARD), Size::CARD) {
                Some(img) => art.child(
                    el().w_full()
                        .h_full()
                        .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
                ),
                None => art.child(widgets::art_fallback(t, m, 30.0)),
            };
            art = art.child(
                el().pin(None, None, Some(8.0), Some(8.0))
                    .child(widgets::badge("Offline", t.accent, t.on_accent)),
            );
            let (mut media, file, audio) = (m.clone(), path.clone(), *audio);
            media.url = file.to_string_lossy().into_owned();
            r = r.child(
                col()
                    .key(format!("offline-{}", crate::ui::browse::short_hash(&m.url)))
                    .w(card_w)
                    .gap(8.0)
                    .role("button")
                    .label(format!("Play {}", m.title))
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App| {
                        crate::player::session::play(
                            s,
                            media.clone(),
                            crate::player::session::PlayOptions {
                                audio: Some(audio),
                                context: crate::player::session::Context::None,
                                ..Default::default()
                            },
                        )
                    })
                    .child(art)
                    .child(
                        text(&m.title)
                            .font(ty::TITLE)
                            .color(t.text)
                            .max_lines(2),
                    )
                    .child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1)),
            );
        }
        grid = grid.child(r);
    }
    col()
        .key("offline-downloaded")
        .w_full()
        .gap(14.0)
        .pt(12.0)
        .pb(40.0)
        .child(
            row()
                .w_full()
                .px(sz::PAGE_PAD)
                .h(40.0)
                .center_y()
                .child(text("Downloaded").font(ty::SHELF).color(t.text))
                .child(rune::spacer())
                .child(
                    widgets::button(t, "All downloads", None, Kind::Ghost)
                        .on_press(|s: &mut App| s.go_root(Route::Downloads)),
                ),
        )
        .child(grid)
}

use rune::El;

/// Shorter queries worth offering when a search finds nothing: each longer word on its own
/// and, for three or more words, the query without its first word. At most three.
pub fn shorter_queries(q: &str) -> Vec<String> {
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.len() < 2 {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    if words.len() >= 3 {
        out.push(words[1..].join(" "));
    }
    let mut long: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| w.chars().count() >= 4)
        .collect();
    long.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    for w in long {
        if out.len() >= 3 {
            break;
        }
        if !out.iter().any(|o| o == w) {
            out.push(w.to_owned());
        }
    }
    out.truncate(3);
    out
}

/// A search that found nothing: what to try, shorter queries to run with one click, the same
/// query in the other catalog, and a way back into the field to change it.
pub fn empty_search(app: &App, route: &FeedRoute, query: &str) -> El {
    let t = &app.theme;
    let q = query.trim().to_owned();
    let mut actions = row().gap(10.0).pt(10.0).center_y();
    {
        let q = q.clone();
        actions = actions.child(
            button(t, "Edit search", Some(&ic::SEARCH), Kind::Primary)
                .key("empty-edit")
                .on_press_tx(move |s: &mut App, tx: &mut rune::Tx| {
                    s.search_pick = None;
                    s.search.replace_text(&q);
                    tx.focus("search-field", true);
                }),
        );
    }
    let here = crate::ui::search_view::Catalog::of_route(route);
    for c in crate::ui::search_view::catalogs(app) {
        if c != here {
            let q = q.clone();
            actions = actions.child(
                button(
                    t,
                    &format!("Search {} instead", c.label().to_lowercase()),
                    None,
                    Kind::Secondary,
                )
                .key(format!("empty-in-{c:?}"))
                .on_press(move |s: &mut App| crate::ui::search_view::search_in(s, c, &q)),
            );
        }
    }
    let mut c = col()
        .key("search-empty")
        .w_full()
        .pt(72.0)
        .pb(48.0)
        .gap(12.0)
        .center()
        .child(
            el().size(88.0, 88.0)
                .radius(44.0)
                .fill(t.accent_soft)
                .center()
                .child(icon(&ic::SEARCH, 36.0).color(t.accent)),
        )
        .child(
            text(format!("No results for “{q}”"))
                .font(ty::H2)
                .color(t.text)
                .pt(8.0)
                .max_w(640.0)
                .max_lines(2)
                .align(rune::Align::Center),
        )
        .child(
            text("Check the spelling, or try fewer and more general words.")
                .font(ty::BODY)
                .color(t.muted)
                .max_w(440.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .child(actions);
    let shorter = shorter_queries(&q);
    if !shorter.is_empty() {
        let mut chips = row()
            .gap(8.0)
            .center_y()
            .child(text("Try").font(ty::SMALL_STRONG).color(t.faint).pr(4.0));
        for (i, s) in shorter.into_iter().enumerate() {
            chips = chips.child(
                crate::ui::widgets::chip(t, &s, false)
                    .key(format!("empty-try-{i}"))
                    .role("button")
                    .label(format!("Search {s}").as_str())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |a: &mut App| crate::ui::search_view::search_in(a, here, &s)),
            );
        }
        c = c.child(chips.pt(14.0));
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(code: &'static str, message: &str) -> ApiError {
        ApiError {
            code,
            message: message.into(),
            retry_after_ms: None,
        }
    }

    #[test]
    fn failures_are_sorted_by_what_fixes_them() {
        assert_eq!(
            classify(&err(
                "provider_error",
                "error sending request for url (https://www.youtube.com/): dns error"
            )),
            Failure::Offline
        );
        assert_eq!(classify(&err("auth_required", "x")), Failure::Account);
        assert_eq!(
            classify(&err("provider_rejected", "HTTP 429")),
            Failure::Refused
        );
        assert_eq!(classify(&err("provider_error", "bad JSON")), Failure::Other);
    }

    #[test]
    fn empty_searches_offer_shorter_queries() {
        assert_eq!(
            shorter_queries("qwzx flamingo tuba"),
            vec!["flamingo tuba", "flamingo", "qwzx"]
        );
        assert_eq!(shorter_queries("lofi beats"), vec!["beats", "lofi"]);
        assert!(shorter_queries("flamingo").is_empty());
    }
}
