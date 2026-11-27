//! Library: saved items, history, offline playlists and the queue.
//!
//! Each sidebar item (Queue, Recently played, Saved, Playlists) is its own page: a fixed header
//! (title and that page's actions) above a scrolling body; Saved and History are virtual lists so a large library stays cheap.
//! Playlists live in `library_playlists.rs` and the queue in `library_queue.rs`.

use std::rc::Rc;

use rune::{Cx, El, GrowthSpec, ScrollSpec, Transition, col, el, icon, row, text};
use serde_json::{Value, json};
use vidcue_core::offline::OfflinePlaylist;
use vidcue_core::{Media, MediaKind};

use crate::app::{App, LibraryTab, Route, SettingsSection, Tab, ToastKind};
use crate::backend::op;
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets::{self, CardCtx, Kind, button};

#[path = "library_playlists.rs"]
mod playlists;
#[path = "library_queue.rs"]
mod queue;

pub use playlists::{offline_card, playlist_view};

#[derive(Default)]
pub struct LibraryUi {
    pub saved: Vec<Media>,
    pub history: Vec<Media>,
    pub playlists: Vec<OfflinePlaylist>,
    /// The top bar's field while it filters the page (Library pages, Downloads, Settings);
    /// `App::page_filter` mirrors it.
    pub filter: rune::TextEdit,
    /// The playlist page's inline rename: the id being renamed, and its field.
    pub renaming: Option<String>,
    pub rename: rune::TextEdit,
    pub confirm_clear: bool,
    pub confirm_delete: bool,
    /// The engine's own playlists, followed channels and feed filters.
    pub local: crate::ui::library_local::Local,
    /// Saved and Recently played: everything, or one kind (the chip row under the title).
    pub kind: KindFilter,
}

/// The chip row on Saved and Recently played: everything, or one kind of item.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum KindFilter {
    #[default]
    All,
    Videos,
    Songs,
    Albums,
    Artists,
    Stations,
}

impl KindFilter {
    /// The kinds, in the order their chips and sections appear.
    pub const KINDS: [KindFilter; 5] = [
        KindFilter::Videos,
        KindFilter::Songs,
        KindFilter::Albums,
        KindFilter::Artists,
        KindFilter::Stations,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KindFilter::All => "All",
            KindFilter::Videos => "Videos",
            KindFilter::Songs => "Songs",
            KindFilter::Albums => "Albums",
            KindFilter::Artists => "Artists",
            KindFilter::Stations => "Stations",
        }
    }

    /// Which chip an item falls under (playlists sit with albums, channels with artists).
    pub fn of(m: &Media) -> KindFilter {
        match m.kind {
            MediaKind::Video => KindFilter::Videos,
            MediaKind::Song => KindFilter::Songs,
            MediaKind::Album | MediaKind::Playlist => KindFilter::Albums,
            MediaKind::Artist | MediaKind::Channel => KindFilter::Artists,
            MediaKind::Station => KindFilter::Stations,
        }
    }

    pub fn keeps(self, m: &Media) -> bool {
        self == KindFilter::All || KindFilter::of(m) == self
    }
}

/// The kinds present in `items`, in chip order.
pub(super) fn kinds_in(items: &[Media]) -> Vec<KindFilter> {
    KindFilter::KINDS
        .into_iter()
        .filter(|k| items.iter().any(|m| KindFilter::of(m) == *k))
        .collect()
}

/// The chosen kind, or All when nothing of that kind is left (it was removed, or filtered out).
pub(super) fn effective_kind(app: &App, items: &[Media]) -> KindFilter {
    let k = app.library.kind;
    if k != KindFilter::All && !items.iter().any(|m| KindFilter::of(m) == k) {
        KindFilter::All
    } else {
        k
    }
}

/// All · Videos · Songs · Albums · Artists · Stations, showing only kinds that have items.
/// Nothing when the page holds a single kind.
fn kind_chips(app: &App, items: &[Media]) -> Option<El> {
    let kinds = kinds_in(items);
    if kinds.len() < 2 {
        return None;
    }
    let t = &app.theme;
    let current = effective_kind(app, items);
    let mut r = row()
        .key("lib-kinds")
        .w_full()
        .px(sz::PAGE_PAD)
        .pb(10.0)
        .gap(8.0)
        .role("tablist")
        .label("Show");
    for k in std::iter::once(KindFilter::All).chain(kinds) {
        r = r.child(
            widgets::chip(t, k.label(), k == current)
                .key(format!("lib-kind-{}", k.label().to_lowercase()))
                .focusable(true)
                .on_press(move |s: &mut App| s.library.kind = k),
        );
    }
    Some(r)
}

/// The shape a Library grid draws an item in: 16:9 videos and YouTube playlists, square music
/// covers and stations, round artists and channels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(super) enum Shape {
    Wide,
    Square,
    Round,
}

pub(super) fn shape(m: &Media) -> Shape {
    match m.kind {
        MediaKind::Video | MediaKind::Playlist => Shape::Wide,
        MediaKind::Artist | MediaKind::Channel => Shape::Round,
        MediaKind::Song | MediaKind::Album | MediaKind::Station => Shape::Square,
    }
}

/// Round tiles: more of them per row than square covers, the face capped so a wide window
/// doesn't blow portraits up.
const MIN_ROUND: f32 = 148.0;
const ROUND_MAX: f32 = 168.0;

/// One row of a mixed Library grid.
pub(super) enum GridRow {
    /// A kind's section label, with its count (only on "All" with several kinds).
    Heading(KindFilter, usize),
    /// Tiles of one shape, `width` each.
    Tiles(Shape, f32, Vec<Media>),
}

/// Lays `items` out by kind: on "All" a labelled section per kind; inside a kind, rows never mix
/// shapes (albums' square covers, then playlists' wide ones), each on the shared grid rule.
pub(super) fn mixed_grid(items: &[Media], kind: KindFilter, width: f32) -> Vec<GridRow> {
    let kinds: Vec<KindFilter> = match kind {
        KindFilter::All => kinds_in(items),
        k => vec![k],
    };
    let labelled = kind == KindFilter::All && kinds.len() > 1;
    let mut rows = Vec::new();
    for k in kinds {
        let group: Vec<&Media> = items.iter().filter(|m| KindFilter::of(m) == k).collect();
        if group.is_empty() {
            continue;
        }
        if labelled {
            rows.push(GridRow::Heading(k, group.len()));
        }
        for sh in [Shape::Square, Shape::Wide, Shape::Round] {
            let part: Vec<Media> = group
                .iter()
                .filter(|m| shape(m) == sh)
                .map(|m| (*m).clone())
                .collect();
            if part.is_empty() {
                continue;
            }
            let min = match sh {
                Shape::Wide => MIN_WIDE,
                Shape::Square => MIN_SQUARE,
                Shape::Round => MIN_ROUND,
            };
            let (cols, w) = grid_columns(width, min);
            for chunk in part.chunks(cols) {
                rows.push(GridRow::Tiles(sh, w, chunk.to_vec()));
            }
        }
    }
    rows
}

/// A round portrait tile: face, name and a short line under it. Callers add what a press does.
pub(crate) fn person_tile(
    t: &crate::theme::Theme,
    key: &str,
    face: El,
    name: &str,
    sub: &str,
    w: f32,
) -> El {
    col()
        .key(key.to_owned())
        .w(w)
        .gap(10.0)
        .items_center()
        .hover_group()
        .role("listitem")
        .label(name)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .press_scale(0.97)
        .child(face)
        .child(
            text(name)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .max_lines(2)
                .align(rune::Align::Center),
        )
        .child(
            text(sub)
                .font(ty::SMALL)
                .color(t.muted)
                .align(rune::Align::Center),
        )
}

/// A circle of diameter `d`: the picture at `url`, or the name's initial on the accent tint.
pub(crate) fn round_face(
    app: &App,
    url: &str,
    size: crate::images::Size,
    name: &str,
    d: f32,
) -> El {
    let t = &app.theme;
    let face = el()
        .size(d, d)
        .radius(d / 2.0)
        .clip_rounded(d / 2.0)
        .fill(t.accent_soft)
        .center();
    let face = match app
        .images
        .get(url, size)
        .filter(|_| app.config.thumbnails && !url.is_empty())
    {
        Some(img) => face.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
        ),
        None => face.child(
            text(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
            .font(ty::H1)
            .color(t.accent),
        ),
    };
    // A soft veil on hover, kept inside the circle.
    face.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(rune::Color::BLACK.alpha(0.16))
            .group_opacity(0.0, 1.0)
            .inert(),
    )
}

/// A saved artist or channel as a round tile.
fn media_person(app: &App, m: &Media, w: f32, siblings: &Rc<Vec<Media>>) -> El {
    let (url, size) = if m.channel_thumbnail.is_empty() {
        (
            crate::images::thumb_url(m, crate::images::Size::SQUARE),
            crate::images::Size::SQUARE,
        )
    } else {
        (m.channel_thumbnail.clone(), crate::images::Size::AVATAR)
    };
    let d = w.min(ROUND_MAX);
    let sub = if m.kind == MediaKind::Channel {
        "Channel"
    } else {
        "Artist"
    };
    let (media, sib) = (m.clone(), siblings.clone());
    person_tile(
        &app.theme,
        &format!("lib-person-{}", short_hash(&m.url)),
        round_face(app, &url, size, &m.title, d),
        &m.title,
        sub,
        w,
    )
    .on_press(move |s: &mut App| crate::player::actions::open_item(s, Tab::Home, &media, &sib))
}

pub fn enter(app: &mut App, tab: LibraryTab) {
    app.library.kind = KindFilter::All;
    app.library.confirm_clear = false;
    app.library.confirm_delete = false;
    app.library.local.creating = false;
    app.library.renaming = None;
    refresh_playlists(app);
    match tab {
        LibraryTab::Saved => app.refresh_saved(),
        LibraryTab::History => refresh_history(app),
        LibraryTab::Playlists => crate::ui::library_local::refresh(app),
        LibraryTab::Queue => app.player.refresh_up_next(&app.be),
    }
}

pub fn refresh_history(app: &mut App) {
    app.be.call(op("history_list", json!({})), |app, r, _| {
        if let Ok(Value::Array(items)) = r {
            app.library.history = items
                .into_iter()
                .filter_map(|m| serde_json::from_value(m).ok())
                .collect();
        }
    });
}

pub fn refresh_playlists(app: &mut App) {
    app.be
        .call(op("offline_playlists", json!({})), |app, r, _| {
            if let Ok(Value::Array(items)) = r {
                app.library.playlists = items
                    .into_iter()
                    .filter_map(|p| serde_json::from_value(p).ok())
                    .collect();
            }
        });
}

/// Writes a playlist's items (and optionally title) through the engine; the local copy is
/// updated first so the page responds at once, and the engine's copy is re-read afterwards.
pub(super) fn update_playlist(
    app: &mut App,
    id: &str,
    title: Option<String>,
    items: Option<Vec<Media>>,
) {
    if let Some(p) = app.library.playlists.iter_mut().find(|p| p.id == id) {
        if let Some(t) = &title {
            p.title = t.trim().to_owned();
        }
        if let Some(i) = &items {
            p.items = i.clone();
        }
    }
    let mut req = json!({ "id": id });
    if let Some(t) = title {
        req["title"] = json!(t.trim());
    }
    if let Some(i) = items {
        req["items"] = json!(i);
    }
    app.be
        .call(op("offline_playlist_update", req), |app, r, _| {
            if let Err(e) = r {
                app.toast(ToastKind::Error, e.to_string());
            }
            refresh_playlists(app);
        });
}

pub fn add_to_playlist(app: &mut App, id: &str, media: Media) {
    let Some(p) = app.library.playlists.iter().find(|p| p.id == id) else {
        app.toast(ToastKind::Error, "That playlist is no longer available");
        return;
    };
    let title = p.title.clone();
    let Some(items) = with_added(&p.items, &media) else {
        app.toast(ToastKind::Info, format!("Already in “{title}”"));
        return;
    };
    let id = id.to_owned();
    app.be.call(
        op(
            "offline_playlist_update",
            json!({ "id": id, "items": items }),
        ),
        move |app, r, _| {
            match r {
                Ok(_) => app.toast(ToastKind::Success, format!("Added to “{title}”")),
                Err(e) => app.toast(ToastKind::Error, e.to_string()),
            }
            refresh_playlists(app);
        },
    );
}

pub fn new_playlist_with(app: &mut App, media: Media) {
    let existing: Vec<String> = app
        .library
        .playlists
        .iter()
        .map(|p| p.title.clone())
        .collect();
    let name = playlist_name_for(&media.title, &existing);
    create_playlist(app, name, vec![media]);
}

pub(super) fn create_playlist(app: &mut App, name: String, items: Vec<Media>) {
    app.be.call(
        op(
            "offline_playlist_create",
            json!({ "title": name, "items": items }),
        ),
        move |app, r, _| {
            match r {
                Ok(_) => app.toast(ToastKind::Success, format!("Created “{name}”")),
                Err(e) => app.toast(ToastKind::Error, e.to_string()),
            }
            refresh_playlists(app);
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Pure helpers

/// The playlist after adding `media`, or `None` when it is already in there.
pub(super) fn with_added(items: &[Media], media: &Media) -> Option<Vec<Media>> {
    if items.iter().any(|m| m.url == media.url) {
        return None;
    }
    let mut next = items.to_vec();
    next.push(media.clone());
    Some(next)
}

pub(super) fn without(items: &[Media], url: &str) -> Vec<Media> {
    items.iter().filter(|m| m.url != url).cloned().collect()
}

/// Where item `i` of `len` lands when nudged by `delta`, if that is inside the list.
pub(super) fn move_target(i: usize, len: usize, delta: i32) -> Option<usize> {
    let to = i as i64 + delta as i64;
    (to >= 0 && (to as usize) < len && to as usize != i).then_some(to as usize)
}

pub(super) fn moved<T: Clone>(items: &[T], from: usize, to: usize) -> Vec<T> {
    let mut next = items.to_vec();
    if from < next.len() && to < next.len() {
        let item = next.remove(from);
        next.insert(to, item);
    }
    next
}

/// The artwork of a playlist's mosaic: its first four items.
pub(super) fn mosaic_items(items: &[Media]) -> &[Media] {
    &items[..items.len().min(4)]
}

/// One full-bleed picture for a single item, a 2×2 grid otherwise.
pub(super) fn mosaic_cells(n: usize) -> usize {
    if n <= 1 { 1 } else { 4 }
}

/// A name for a playlist started from `title`, unique among `existing`.
pub(super) fn playlist_name_for(title: &str, existing: &[String]) -> String {
    let clean: String = title
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(60)
        .collect();
    let base = if clean.is_empty() {
        "New playlist".to_owned()
    } else {
        clean.trim().to_owned()
    };
    if !existing.iter().any(|e| e.eq_ignore_ascii_case(&base)) {
        return base;
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|c| !existing.iter().any(|e| e.eq_ignore_ascii_case(c)))
        .unwrap_or(base)
}

/// Case-insensitive match on title and creator; an empty query keeps everything.
pub(super) fn filter_media(items: &[Media], query: &str) -> Vec<Media> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|m| m.title.to_lowercase().contains(&q) || m.creator.to_lowercase().contains(&q))
        .cloned()
        .collect()
}

/// The shared grid rule (matches `widgets::grid_cols`): gutter 16, at least `min` per tile,
/// tiles stretch so the row fills `width` exactly. `width` is the page width; the page
/// padding comes off first.
pub(super) fn grid_columns(width: f32, min: f32) -> (usize, f32) {
    grid_fit((width - sz::PAGE_PAD * 2.0).max(1.0), min)
}

pub(crate) use crate::ui::widgets::grid_fit;

/// Gutter between grid tiles (the shared grid rule's).
pub(crate) const GRID_GAP: f32 = crate::ui::widgets::GRID_GAP;
/// Minimum tile widths: 16:9 video cards and 1:1 music/playlist covers.
pub(crate) const MIN_WIDE: f32 = crate::ui::widgets::Aspect::Wide.min_width();
pub(crate) const MIN_SQUARE: f32 = crate::ui::widgets::Aspect::Square.min_width();

pub(super) fn mostly_songs(items: &[Media]) -> bool {
    !items.is_empty()
        && items.iter().filter(|m| m.kind == MediaKind::Song).count() * 2 > items.len()
}

pub(super) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub(super) fn short_hash(s: &str) -> u64 {
    crate::ui::browse::short_hash(s)
}

/// Rows enter and leave with a short slide and fade, so removals and reorders read as motion.
pub(super) fn presence(e: El) -> El {
    e.transition(Transition::offset(0.0, 10.0).combined(Transition::opacity()))
}

pub(super) fn section_title(t: &crate::theme::Theme, title: &str, detail: Option<String>) -> El {
    let mut r = row()
        .w_full()
        .px(sz::PAGE_PAD)
        .pt(18.0)
        .pb(6.0)
        .gap(10.0)
        .center_y()
        .child(text(title).font(ty::H2).color(t.text));
    if let Some(d) = detail {
        r = r.child(text(d).font(ty::SMALL).color(t.muted));
    }
    r
}

/// The room after a page's last row: clears the capsule player while something plays.
pub(super) fn bottom_pad(app: &App) -> El {
    el().w_full().h(widgets::dock_inset(app))
}

fn banner(t: &crate::theme::Theme, message: &str, action: Option<El>) -> El {
    let mut r = row()
        .mx(sz::PAGE_PAD)
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(t.accent_soft)
        .child(icon(&ic::INFO, 16.0).color(t.accent))
        .child(
            text(message)
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .shrink()
                .wrap(),
        );
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

// ---------------------------------------------------------------------------------------------
// Page

/// The page's own name: each Library item in the sidebar is its own page.
pub fn title(tab: LibraryTab) -> &'static str {
    match tab {
        LibraryTab::Saved => "Saved",
        LibraryTab::History => "Recently played",
        LibraryTab::Playlists => "Playlists",
        LibraryTab::Queue => "Queue",
    }
}

pub fn view(app: &App, cx: &mut Cx<App>, tab: LibraryTab) -> El {
    let t = &app.theme;
    let header = row()
        .w_full()
        .px(sz::PAGE_PAD)
        .pt(sz::TOPBAR + 24.0)
        .pb(12.0)
        .gap(16.0)
        .center_y()
        .child(widgets::page_title(t, title(tab), None))
        .child(toolbar(app, tab));
    let body = match tab {
        LibraryTab::Saved => saved_body(app, cx),
        LibraryTab::History => history_body(app, cx),
        LibraryTab::Playlists => scroll_page(app)
            .child(
                crate::ui::library_local::overview(app, cx)
                    .px(sz::PAGE_PAD)
                    .pt(4.0)
                    .pb(16.0),
            )
            .child(bottom_pad(app)),
        LibraryTab::Queue => scroll_page(app)
            .child(queue::body(app).max_w(LIST_MAX))
            .child(bottom_pad(app)),
    };
    // Under the title: the kind chips (Saved, Recently played), or on the Queue what is
    // playing, pinned while the rest scrolls.
    let under = match tab {
        LibraryTab::Queue => queue::now_row(app).map(|r| r.max_w(LIST_MAX)),
        LibraryTab::Saved => kind_chips(app, &app.library.saved),
        LibraryTab::History => kind_chips(app, &app.library.history).map(|c| c.max_w(LIST_MAX)),
        LibraryTab::Playlists => None,
    };
    // A list reads best at the page template's width; grids keep the full width.
    let header = if matches!(tab, LibraryTab::Queue | LibraryTab::History) {
        header.max_w(LIST_MAX)
    } else {
        header
    };
    // The capsule's fade is drawn once for every page (ui/mod.rs), not here.
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header)
        .child(under.unwrap_or_else(|| el().key("lib-under-none")))
        .child(body)
}

/// List pages (the Queue) cap at the page template's width, as Settings and Accounts do.
pub(super) const LIST_MAX: f32 = crate::ui::settings::PAGE_MAX + sz::PAGE_PAD * 2.0;

fn scroll_page(app: &App) -> El {
    col()
        .key("lib-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
}

fn toolbar(app: &App, tab: LibraryTab) -> El {
    let t = &app.theme;
    let mut bar = row().grow(1.0).gap(10.0).center_y().justify_end();
    match tab {
        LibraryTab::Saved => {
            // The top bar's search field filters this page (its scope chip reads "Saved").
            bar = bar.child(
                text(plural(app.library.saved.len(), "item"))
                    .font(ty::SMALL)
                    .color(t.muted),
            );
        }
        LibraryTab::History => {
            if app.library.confirm_clear {
                bar = bar
                    .child(
                        text("Clear everything you played?")
                            .font(ty::BODY_STRONG)
                            .color(t.text),
                    )
                    .child(
                        button(t, "Clear", Some(&ic::TRASH), Kind::Danger).on_press(clear_history),
                    )
                    .child(
                        button(t, "Cancel", None, Kind::Ghost)
                            .on_press(|s: &mut App| s.library.confirm_clear = false),
                    );
            } else if !app.library.history.is_empty() {
                bar = bar.child(
                    button(t, "Clear", Some(&ic::TRASH), Kind::Secondary)
                        .on_press(|s: &mut App| s.library.confirm_clear = true),
                );
            }
        }
        LibraryTab::Queue => {
            if !app.player.queue.is_empty() {
                bar = bar.child(
                    button(t, "Clear queue", Some(&ic::TRASH), Kind::Secondary)
                        .on_press(queue::clear),
                );
            }
        }
        LibraryTab::Playlists => {}
    }
    bar
}

fn clear_history(app: &mut App) {
    app.library.confirm_clear = false;
    app.library.history.clear();
    app.be
        .call(op("history_clear", json!({})), |app, r, _| match r {
            Ok(_) => app.toast(ToastKind::Success, "History cleared"),
            Err(e) => {
                app.toast(ToastKind::Error, e.to_string());
                refresh_history(app);
            }
        });
}

/// A virtual list under the fixed header: `total` rows built by `row_at`.
fn virtual_page(
    width_key: &str,
    total: usize,
    est: f32,
    version: impl std::hash::Hash + 'static,
    row_at: impl Fn(&App, usize) -> El + 'static,
) -> El {
    let rows = col()
        .key(format!("{width_key}-rows"))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            total,
            est,
            |_s: &App, i| std::borrow::Cow::Owned(format!("row-{i}")),
            row_at,
        )
        .virtual_rows_version(version);
    col()
        .key(width_key.to_owned())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_anchor()
        .child(rows)
}

fn saved_body(app: &App, cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    if app.library.saved.is_empty() {
        return scroll_page(app).child(widgets::empty_state(
            t,
            &ic::BOOKMARK,
            "Nothing saved yet",
            "Save videos and songs from their ⋮ menu to keep them on this computer.",
        ));
    }
    let query = app.page_filter.clone();
    let kind = effective_kind(app, &app.library.saved);
    let items: Vec<Media> = filter_media(&app.library.saved, &query)
        .into_iter()
        .filter(|m| kind.keeps(m))
        .collect();
    if items.is_empty() {
        return scroll_page(app).child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing saved matches that search.",
        ));
    }
    let width = cx.layout_size("lib-scroll").map(|s| s[0]).unwrap_or(1180.0);
    let rows = Rc::new(mixed_grid(&items, kind, width));
    let list = Rc::new(items);
    let total = rows.len();
    let widths: Vec<u32> = rows
        .iter()
        .map(|r| match r {
            GridRow::Tiles(_, w, _) => *w as u32,
            GridRow::Heading(..) => 0,
        })
        .collect();
    let grid = rows.clone();
    virtual_page(
        "lib-scroll",
        total + 1,
        220.0,
        (
            query,
            kind,
            list.len(),
            widths,
            short_hash(&list.first().map(|m| m.url.clone()).unwrap_or_default()),
        ),
        move |s: &App, i| {
            let Some(r) = grid.get(i) else {
                return bottom_pad(s);
            };
            match r {
                GridRow::Heading(k, n) => section_title(&s.theme, k.label(), Some(n.to_string()))
                    .pt(6.0)
                    .pb(12.0),
                GridRow::Tiles(sh, w, tiles) => {
                    let mut r = row()
                        .w_full()
                        .px(sz::PAGE_PAD)
                        .pb(28.0)
                        .gap(GRID_GAP)
                        .items_start();
                    for (n, m) in tiles.iter().enumerate() {
                        let tile = if *sh == Shape::Round {
                            media_person(s, m, *w, &list)
                        } else {
                            let cx = CardCtx {
                                key: format!("saved-{}", short_hash(&m.url)),
                                width: *w,
                                tab: Tab::Home,
                                siblings: list.clone(),
                            };
                            widgets::media_card(s, m, &cx)
                        };
                        r = r.child(tile.enter_delay(n as f32 * 0.03));
                    }
                    r
                }
            }
        },
    )
}

fn history_body(app: &App, _cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let mut notice = None;
    if !app.config.playback_history {
        notice = Some("Playback history is off, so new plays are not recorded. Turn it on in Settings, Privacy.".to_owned());
    }
    if app.library.history.is_empty() {
        let mut page = scroll_page(app);
        if let Some(n) = &notice {
            page = page.child(banner(t, n, Some(open_privacy(t))));
        }
        return page.child(widgets::empty_state(
            t,
            &ic::HISTORY,
            "Nothing played yet",
            "Videos and songs you play will show up here.",
        ));
    }
    let kind = effective_kind(app, &app.library.history);
    let items: Vec<Media> = filter_media(&app.library.history, &app.page_filter)
        .into_iter()
        .filter(|m| kind.keeps(m))
        .collect();
    let items = Rc::new(items);
    if items.is_empty() {
        return scroll_page(app).child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing you played matches that search.",
        ));
    }
    let n = items.len();
    let total = n + 3;
    let list = items.clone();
    virtual_page(
        "lib-scroll",
        total,
        68.0,
        (
            n,
            notice.is_some(),
            app.page_filter.clone(),
            kind,
            items.first().map(|m| short_hash(&m.url)),
        ),
        move |s: &App, i| {
            let t = &s.theme;
            match i {
                0 => match &notice {
                    Some(msg) => el().w_full().max_w(LIST_MAX).pb(8.0).child(banner(
                        t,
                        msg,
                        Some(open_privacy(t)),
                    )),
                    None => el().h(0.0),
                },
                1 => el().h(4.0),
                i if i == total - 1 => bottom_pad(s),
                i => {
                    let Some(m) = list.get(i - 2) else {
                        return el();
                    };
                    let media = m.clone();
                    let key = format!("hist-{}-{}", i - 2, short_hash(&m.url));
                    el().w_full().max_w(LIST_MAX).px(sz::PAGE_PAD - 10.0).child(
                        widgets::media_row(s, m, &key, None)
                            .on_press(move |s: &mut App| {
                                crate::player::actions::open_item(
                                    s,
                                    Tab::Home,
                                    &media,
                                    std::slice::from_ref(&media),
                                )
                            })
                            .cursor(rune::Cursor::Pointer),
                    )
                }
            }
        },
    )
}

fn open_privacy(t: &crate::theme::Theme) -> El {
    button(t, "Open settings", None, Kind::Secondary)
        .on_press(|s: &mut App| s.go(Route::Settings(SettingsSection::Privacy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(url: &str, title: &str) -> Media {
        Media {
            url: url.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    fn k(url: &str, kind: MediaKind) -> Media {
        Media {
            kind,
            ..m(url, url)
        }
    }

    #[test]
    fn mixed_grid_labels_kinds_and_never_mixes_shapes_in_a_row() {
        let items = vec![
            k("v1", MediaKind::Video),
            k("s1", MediaKind::Song),
            k("a1", MediaKind::Album),
            k("p1", MediaKind::Playlist),
            k("r1", MediaKind::Artist),
            k("c1", MediaKind::Channel),
        ];
        assert_eq!(
            kinds_in(&items),
            vec![
                KindFilter::Videos,
                KindFilter::Songs,
                KindFilter::Albums,
                KindFilter::Artists
            ]
        );
        let rows = mixed_grid(&items, KindFilter::All, 1180.0);
        let headings: Vec<KindFilter> = rows
            .iter()
            .filter_map(|r| match r {
                GridRow::Heading(k, _) => Some(*k),
                _ => None,
            })
            .collect();
        assert_eq!(headings, kinds_in(&items));
        for r in &rows {
            if let GridRow::Tiles(sh, _, tiles) = r {
                assert!(tiles.iter().all(|m| shape(m) == *sh));
            }
        }
        // Albums: the square album row comes before the wide playlist row.
        let albums: Vec<Shape> = rows
            .iter()
            .filter_map(|r| match r {
                GridRow::Tiles(sh, _, t) if KindFilter::of(&t[0]) == KindFilter::Albums => {
                    Some(*sh)
                }
                _ => None,
            })
            .collect();
        assert_eq!(albums, vec![Shape::Square, Shape::Wide]);
        // One kind: no section labels, only its items.
        let songs = mixed_grid(&items, KindFilter::Songs, 1180.0);
        assert!(
            songs
                .iter()
                .all(|r| matches!(r, GridRow::Tiles(Shape::Square, _, _)))
        );
        assert!(KindFilter::Artists.keeps(&items[5]) && !KindFilter::Artists.keeps(&items[0]));
    }

    #[test]
    fn move_target_stays_inside_the_list() {
        assert_eq!(move_target(0, 3, -1), None);
        assert_eq!(move_target(0, 3, 1), Some(1));
        assert_eq!(move_target(2, 3, 1), None);
        assert_eq!(move_target(2, 3, -1), Some(1));
        assert_eq!(move_target(0, 0, 1), None);
    }

    #[test]
    fn moved_reorders_without_losing_items() {
        assert_eq!(moved(&[1, 2, 3, 4], 0, 2), vec![2, 3, 1, 4]);
        assert_eq!(moved(&[1, 2, 3, 4], 3, 0), vec![4, 1, 2, 3]);
        assert_eq!(moved(&[1, 2], 5, 0), vec![1, 2]);
    }

    #[test]
    fn mosaic_takes_four_and_one_cell_for_a_single_item() {
        let items: Vec<Media> = (0..6).map(|i| m(&format!("u{i}"), "t")).collect();
        assert_eq!(mosaic_items(&items).len(), 4);
        assert_eq!(mosaic_items(&items[..2]).len(), 2);
        assert_eq!(mosaic_cells(0), 1);
        assert_eq!(mosaic_cells(1), 1);
        assert_eq!(mosaic_cells(2), 4);
    }

    #[test]
    fn adding_skips_duplicates_and_removing_drops_by_url() {
        let a = m("a", "A");
        let b = m("b", "B");
        assert!(with_added(std::slice::from_ref(&a), &a).is_none());
        let next = with_added(std::slice::from_ref(&a), &b).unwrap();
        assert_eq!(next.len(), 2);
        let left = without(&next, "a");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].url, "b");
    }

    #[test]
    fn playlist_names_are_clean_and_unique() {
        assert_eq!(playlist_name_for("", &[]), "New playlist");
        assert_eq!(playlist_name_for("  Road\ntrip ", &[]), "Roadtrip");
        let taken = vec!["Mix".to_owned(), "mix 2".to_owned()];
        assert_eq!(playlist_name_for("Mix", &taken), "Mix 3");
        assert_eq!(playlist_name_for(&"x".repeat(200), &[]).chars().count(), 60);
    }

    #[test]
    fn saved_filter_matches_title_and_creator() {
        let mut a = m("a", "Lo-fi beats");
        a.creator = "Chill Channel".into();
        let b = m("b", "News");
        let all = [a, b];
        assert_eq!(filter_media(&all, "").len(), 2);
        assert_eq!(filter_media(&all, " LOFI").len(), 0);
        assert_eq!(filter_media(&all, "lo-fi").len(), 1);
        assert_eq!(filter_media(&all, "chill").len(), 1);
    }

    #[test]
    fn grid_columns_fill_the_width() {
        let (cols, w) = grid_columns(1180.0, 260.0);
        assert_eq!(cols, 4);
        // Tiles fill the row exactly: no ragged right edge.
        assert!((w * 4.0 + GRID_GAP * 3.0 - (1180.0 - sz::PAGE_PAD * 2.0)).abs() < 0.01);
        assert_eq!(grid_columns(200.0, 260.0).0, 1);
        assert_eq!(grid_fit(1000.0, MIN_SQUARE).0, 5);
        assert_eq!(grid_fit(1000.0, MIN_WIDE).0, 3);
    }

    #[test]
    fn songs_make_a_download_audio() {
        let song = Media {
            kind: MediaKind::Song,
            ..Default::default()
        };
        assert!(mostly_songs(&[
            song.clone(),
            song.clone(),
            Media::default()
        ]));
        assert!(!mostly_songs(&[song, Media::default()]));
        assert!(!mostly_songs(&[]));
    }
}
