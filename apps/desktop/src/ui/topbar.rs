//! The frosted top bar over each page: back/forward, search (words or a pasted link), recent
//! searches, and status shortcuts. Pages scroll underneath it, blurred.

use rune::{
    Align, Cx, El, ScrollPos, Side, Transition, Tx, col, el, icon, row, spacer, text, text_input,
};

use crate::app::{App, MenuAction, MenuItem, Route, SearchScope, Tab};
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets::icon_button;

fn radio(app: &App) -> bool {
    app.search_scope() == SearchScope::Catalog(Tab::Radio)
}

pub fn view(app: &App, _cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let back = icon_button(t, &ic::BACK, "Back", 36.0)
        .key("nav-back")
        .on_press(|s: &mut App| s.go_back())
        .dim(if app.back.is_empty() { 0.35 } else { 1.0 });
    let fwd = icon_button(t, &ic::FORWARD, "Forward", 36.0)
        .key("nav-forward")
        .on_press(|s: &mut App| s.go_forward())
        .dim(if app.forward.is_empty() { 0.35 } else { 1.0 });

    let scope = app.search_scope();
    let page = app.page_scope();
    let placeholder = match scope {
        SearchScope::Catalog(Tab::Radio) => "Search radio stations",
        SearchScope::Catalog(Tab::Music) => "Search songs, albums and artists",
        SearchScope::Catalog(Tab::Home) => "Search videos, or paste a YouTube link",
        SearchScope::Movies => "Search films and series",
        SearchScope::Page => page.as_ref().map_or("Search this page", |p| p.hint),
    };
    // On a page with its own items (Library, Downloads, Settings) the field filters that page
    // as you type; every other scope searches on Return.
    let local = scope == SearchScope::Page;
    let edit = if local {
        &app.library.filter
    } else {
        &app.search
    };
    let field = if local {
        text_input(&app.library.filter, ty::BODY)
            .key("search-page")
            .on_edit(|s: &mut App| &mut s.library.filter)
            .on_input_change(|s: &mut App, _tx: &mut Tx| s.sync_page_filter())
    } else {
        text_input(&app.search, ty::BODY)
            .key("search-field")
            .on_edit(|s: &mut App| &mut s.search)
    }
    .single_line()
    .placeholder(placeholder, t.muted)
    .on_submit(|s: &mut App, tx: &mut Tx| {
        let q = s.search.text.clone();
        s.search_submit(&q);
        tx.blur();
    })
    .color(t.text)
    .grow(1.0)
    .label(if local { placeholder } else { "Search" });
    let focused = edit.focused;
    let mut search = row()
        .key("search")
        .h(40.0)
        .w(560.0)
        .max_w(560.0)
        .shrink()
        .pl(5.0)
        .pr(14.0)
        .gap(10.0)
        .center_y()
        .radius(sz::R_PILL)
        // A frosted, near-opaque field: it sits over artwork washes, so a faint tint of the
        // text colour is not enough to keep the hint readable on light palettes.
        .backdrop_blur(18.0)
        .fill(if focused {
            t.overlay
        } else if t.dark {
            t.raised.alpha(0.72)
        } else {
            t.bg.alpha(0.82)
        })
        .border(
            1.0,
            if focused {
                t.text.alpha(0.28)
            } else {
                t.border
            },
        )
        .motion(rune::tok::motion::SNAP);
    // Accounts has nothing to filter and no catalog of its own: a plain search field there.
    if app.route != Route::Account {
        search = search.child(scope_chip(app, scope));
    } else {
        search = search.pl(14.0);
    }
    search = search
        .child(icon(&ic::SEARCH, 17.0).color(t.muted))
        .child(field);
    if !edit.text.is_empty() {
        search = search.child(
            el().size(24.0, 24.0)
                .radius(12.0)
                .center()
                .hover(t.hover)
                .role("button")
                .label("Clear search")
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| {
                    if local {
                        s.set_page_filter("")
                    } else {
                        s.search.clear()
                    }
                })
                .child(icon(&ic::CLOSE, 13.0).color(t.muted)),
        );
    }

    let mut bar = row()
        .key("topbar")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(sz::TOPBAR)
        .px(20.0)
        .gap(6.0)
        .center_y()
        .window_drag()
        .child(back)
        .child(fwd)
        .child(el().w(14.0))
        .child(search)
        .child(spacer());

    if app.downloads.active_count() > 0 {
        let n = app.downloads.active_count();
        let frac = app.downloads.overall_fraction();
        bar = bar.child(
            row()
                .key("dl-status")
                .label("Downloads in progress")
                .h(34.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .radius(sz::R_PILL)
                .fill(t.accent_soft)
                .hover(t.hover)
                .press_scale(0.96)
                .cursor(rune::Cursor::Pointer)
                .help("Downloads")
                .on_press(|s: &mut App| s.go_root(Route::Downloads))
                .child(icon(&ic::DOWNLOAD, 15.0).color(t.accent))
                .child(
                    text(format!("{n} · {:.0}%", frac * 100.0))
                        .font(ty::NUM)
                        .color(t.accent),
                ),
        );
    }
    if let Some(sleep) = app.player.sleep {
        bar = bar.child(
            row()
                .h(34.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .radius(sz::R_PILL)
                .fill(t.raised)
                .help("Sleep timer")
                .child(icon(&ic::MOON, 15.0).color(t.muted))
                .child(match sleep {
                    crate::player::session::Sleep::At(_) => text("00:00")
                        .live_text(&app.player.sleep_text)
                        .font(ty::NUM)
                        .color(t.text),
                    crate::player::session::Sleep::EndOfTrack => {
                        text("End of track").font(ty::SMALL).color(t.text)
                    }
                }),
        );
    }
    // Clear over the page's colour wash; the backing fades in as the page scrolls under it.
    let mut layer = el()
        .key("topbar-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .child(
            el().key("topbar-backing")
                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(sz::TOPBAR)
                .fill(t.bg.alpha(0.96))
                .live_opacity(&app.topbar_k)
                .child(
                    el().pin(Some(0.0), Some(sz::TOPBAR - 1.0), Some(0.0), None)
                        .h(1.0)
                        .fill(t.hairline),
                ),
        )
        .child(bar);
    if app.search.focused
        && !local
        && let Some(recents) = recents(app)
    {
        layer = layer.child(recents);
    }
    layer
}

/// The scopes the chip offers here: this page's own items when it has some, the catalogs,
/// and Movies when it is on.
fn scopes(app: &App) -> Vec<SearchScope> {
    let mut v = Vec::new();
    if app.page_scope().is_some() {
        v.push(SearchScope::Page);
    }
    v.extend([
        SearchScope::Catalog(Tab::Home),
        SearchScope::Catalog(Tab::Music),
        SearchScope::Catalog(Tab::Radio),
    ]);
    if app.prefs.alpha_movies {
        v.push(SearchScope::Movies);
    }
    v
}

/// What the field searches, shown and picked at its left edge.
fn scope_chip(app: &App, scope: SearchScope) -> El {
    let t = &app.theme;
    let page = app.page_scope();
    let name = |s: SearchScope| match (s, &page) {
        (SearchScope::Page, Some(p)) => p.chip,
        _ => s.label(),
    };
    let items: Vec<MenuItem> = scopes(app)
        .into_iter()
        .map(|s| MenuItem {
            label: name(s).into(),
            icon: Some(match s {
                SearchScope::Catalog(Tab::Home) => &ic::HOME,
                SearchScope::Catalog(Tab::Music) => &ic::MUSIC,
                SearchScope::Catalog(Tab::Radio) => &ic::RADIO,
                SearchScope::Movies => &ic::FILM,
                SearchScope::Page => page.as_ref().map_or(&ic::SEARCH, |p| p.icon),
            }),
            action: MenuAction::SearchScope(s),
            checked: s == scope,
        })
        .collect();
    let label = format!("Search in: {}", name(scope));
    row()
        .key("search-scope")
        .h(30.0)
        .pl(12.0)
        .pr(8.0)
        .gap(4.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(t.hover)
        .hover(t.overlay)
        .press_scale(0.96)
        .role("button")
        .label(label.as_str())
        .help(label.as_str())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| {
            crate::ui::widgets::open_menu(s, "search-scope".into(), items.clone())
        })
        .child(text(name(scope)).font(ty::BODY_STRONG).color(t.text))
        .child(icon(&ic::DOWN, 13.0).color(t.muted))
}

fn recents(app: &App) -> Option<El> {
    let t = &app.theme;
    let list = if radio(app) {
        &app.prefs.recent_radio
    } else {
        &app.prefs.recent_media
    };
    let q = app.search.text.trim().to_lowercase();
    let hits: Vec<&String> = list
        .iter()
        .filter(|r| q.is_empty() || r.to_lowercase().contains(&q))
        .take(8)
        .collect();
    if hits.is_empty() || !app.config.playback_history {
        return None;
    }
    let mut c = col()
        .key("recents")
        .w(560.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.94))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(16.0, 40.0, t.shadow)
        .role("listbox")
        .child(
            text("Recent searches")
                .font(ty::LABEL)
                .color(t.muted)
                .px(10.0)
                .py(6.0),
        );
    for (i, r) in hits.into_iter().enumerate() {
        let query = r.clone();
        c = c.child(
            row()
                .key(format!("recent-{i}"))
                .h(36.0)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_SM)
                .hover(t.hover)
                .role("option")
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    s.search.replace_text(&query);
                    s.search_submit(&query.clone());
                    tx.blur();
                })
                .child(icon(&ic::HISTORY, 15.0).color(t.faint))
                .child(text(r).font(ty::BODY).color(t.text).truncate()),
        );
    }
    Some(
        c.anchored("search", Side::Bottom, Align::Start, 8.0)
            .transition(Transition::offset(0.0, -6.0).combined(Transition::opacity())),
    )
}

/// For a page's scroll viewport (`.on_scroll_offset(..)`): fades the top bar's backing in as
/// content passes under it.
pub fn track(app: &App) -> impl Fn(ScrollPos) + 'static {
    let k = app.topbar_k.clone();
    move |at: ScrollPos| {
        k.set((at.offset[1] / 56.0).clamp(0.0, 1.0));
    }
}
