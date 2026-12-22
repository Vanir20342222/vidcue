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
pub use queue::restore as restore_queue;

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
    /// The order Saved, Playlists and Following list in (the header's sort control).
    pub sort: Sort,
}

/// A Library page's order: as kept (newest first), by title, or by creator.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Sort {
    #[default]
    Recent,
    Title,
    Creator,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Recent => "Recent",
            Sort::Title => "Title",
            Sort::Creator => "Creator",
        }
    }
}

/// The orders a page offers: none on Recently played (its days are the order) and the Queue
/// (its order is what plays next); no creator for playlists.
pub(super) fn sorts_for(tab: LibraryTab) -> &'static [Sort] {
    match tab {
        LibraryTab::Saved => &[Sort::Recent, Sort::Title, Sort::Creator],
        LibraryTab::Playlists | LibraryTab::Following => &[Sort::Recent, Sort::Title],
        LibraryTab::History | LibraryTab::Queue => &[],
    }
}

/// `items` in `sort` order; Recent keeps the order they were kept in. Case-insensitive and
/// stable, so equal titles keep their recency.
pub(crate) fn sorted_by<T>(items: &mut [T], sort: Sort, key: impl Fn(&T) -> (&str, &str)) {
    match sort {
        Sort::Recent => {}
        Sort::Title => items.sort_by_cached_key(|x| key(x).0.to_lowercase()),
        Sort::Creator => items.sort_by_cached_key(|x| {
            let (title, creator) = key(x);
            (creator.to_lowercase(), title.to_lowercase())
        }),
    }
}

/// The chip row on Saved and Recently played: everything, or one kind of item.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum KindFilter {
    #[default]
    All,
    Videos,
    Songs,
    Albums,
    Playlists,
    Artists,
    Stations,
}

impl KindFilter {
    /// The kinds, in the order their chips and sections appear.
    pub const KINDS: [KindFilter; 6] = [
        KindFilter::Videos,
        KindFilter::Songs,
        KindFilter::Albums,
        KindFilter::Playlists,
        KindFilter::Artists,
        KindFilter::Stations,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KindFilter::All => "All",
            KindFilter::Videos => "Videos",
            KindFilter::Songs => "Songs",
            KindFilter::Albums => "Albums",
            KindFilter::Playlists => "Playlists",
            KindFilter::Artists => "Artists",
            KindFilter::Stations => "Stations",
        }
    }

    /// Which chip an item falls under (channels sit with artists).
    pub fn of(m: &Media) -> KindFilter {
        match m.kind {
            MediaKind::Video => KindFilter::Videos,
            MediaKind::Song => KindFilter::Songs,
            MediaKind::Album => KindFilter::Albums,
            MediaKind::Playlist => KindFilter::Playlists,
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

/// All · Videos · Songs · Albums · Playlists · Artists · Stations, showing only kinds that
/// have items.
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
        .shrink()
        .min_w(0.0)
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
        LibraryTab::Playlists | LibraryTab::Following => crate::ui::library_local::refresh(app),
        LibraryTab::Queue => app.player.refresh_up_next(&app.be),
    }
}

pub fn refresh_history(app: &mut App) {
    app.be.call(op("history_list", json!({})), |app, r, _| {
        if let Ok(Value::Array(items)) = r {
            // Only a head read earlier in this run dates new plays; the first read after a
            // start has nothing to compare with.
            let head = (!app.library.history.is_empty())
                .then(|| app.library.history.first().map(|m| m.url.clone()))
                .flatten();
            app.library.history = items
                .into_iter()
                .filter_map(|m| serde_json::from_value(m).ok())
                .collect();
            stamp_history(app, head);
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

/// The page's own filter, beside its heading: filters what the page lists as you type, into
/// [`App::page_filter`]. The top bar's field always searches a catalog; this one never does.
/// Library pages, Downloads and Settings use it.
pub fn page_filter_field(app: &App, placeholder: &str) -> El {
    let t = &app.theme;
    let edit = &app.library.filter;
    let focused = edit.focused;
    let mut field = row()
        .key("page-filter")
        .h(36.0)
        .w(260.0)
        .shrink()
        .min_w(160.0)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(if focused { t.overlay } else { t.hover })
        .border(
            1.0,
            if focused {
                t.text.alpha(0.28)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .motion(rune::tok::motion::SNAP)
        .child(icon(&ic::FILTER, 15.0).color(t.muted))
        .child(
            rune::text_input(edit, ty::BODY)
                .key("page-filter-field")
                .on_edit(|s: &mut App| &mut s.library.filter)
                .on_input_change(|s: &mut App, _tx: &mut rune::Tx| s.sync_page_filter())
                .single_line()
                .placeholder(placeholder, t.muted)
                .color(t.text)
                .grow(1.0)
                .label(placeholder),
        );
    if !edit.text.is_empty() {
        field = field.child(
            el().size(24.0, 24.0)
                .radius(12.0)
                .center()
                .hover(t.hover)
                .role("button")
                .label("Clear filter")
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App| s.set_page_filter(""))
                .child(icon(&ic::CLOSE, 12.0).color(t.muted)),
        );
    }
    field
}

/// What an overflow action runs.
pub(crate) type MoreRun = Rc<dyn Fn(&mut App, &mut rune::Tx)>;

/// One action in a page's "…" overflow (Clear history, Open folder): page-specific actions
/// live there so the header row keeps the same shape on every Library page.
pub(crate) struct MoreItem {
    pub key: &'static str,
    pub glyph: &'static rune::Icon,
    pub label: String,
    pub danger: bool,
    pub run: MoreRun,
}

/// While a page's overflow is open (in `App::scratch`, so a page change can't strand it).
const MORE_KEY: &str = "lib-more";
/// The overflow button's slot. Pages without actions keep it empty, so the filter field sits
/// at the same place on every Library page.
const MORE_SLOT: f32 = 36.0;

/// The first header row of every Library page (and Downloads): the title and its count on the
/// left; the sort (when the page has an order to pick), the page's filter field and the "…"
/// overflow on the right, always in that order and at those places.
pub(crate) fn page_header(
    app: &App,
    title: &str,
    count: Option<String>,
    lead: Option<El>,
    sort: Option<El>,
    filter: Option<El>,
    more: Vec<MoreItem>,
) -> El {
    let t = &app.theme;
    let mut heading = row()
        .gap(12.0)
        .items_end()
        .child(text(title).font(ty::H1).color(t.text));
    if let Some(n) = count {
        heading = heading.child(
            text(n)
                .key("lib-count")
                .font(ty::SMALL)
                .color(t.muted)
                .pb(6.0),
        );
    }
    let mut r = row()
        .key("lib-header")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(heading);
    // Play / Shuffle: always right after the title, whatever chip is picked, so they never
    // move; the page's tools sit at the right edge.
    if let Some(l) = lead {
        r = r.child(el().w(8.0)).child(l);
    }
    r = r.child(el().grow(1.0));
    // The sort is a dropdown fastened to the filter: one control group, not two.
    match (sort, filter) {
        (Some(s), Some(f)) => {
            r = r.child(row().key("lib-tools").gap(6.0).center_y().child(s).child(f));
        }
        (Some(x), None) | (None, Some(x)) => r = r.child(x),
        (None, None) => {}
    }
    if more.is_empty() {
        return r.child(el().key("lib-more-slot").w(MORE_SLOT));
    }
    r.child(overflow(app, MORE_KEY, "More page actions", more))
}

/// A "…" button and, while open, its menu of `items`, anchored under it. `key` names the
/// button and holds the open state in `App::scratch`, so a page change can't strand it. Pages
/// and rows (Downloads) share it.
pub(crate) fn overflow(app: &App, key: &str, label: &str, items: Vec<MoreItem>) -> El {
    let t = &app.theme;
    let open = app.scratch.contains_key(key);
    let k = key.to_owned();
    let button = el()
        .key(key.to_owned())
        .size(MORE_SLOT, MORE_SLOT)
        .radius(MORE_SLOT / 2.0)
        .center()
        .fill(if open {
            t.hover
        } else {
            rune::Color::TRANSPARENT
        })
        .hover(t.hover)
        .role("button")
        .label(label)
        .help("More")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| {
            if s.scratch.remove(&k).is_none() {
                s.scratch.insert(k.clone(), String::new());
            }
        })
        .child(icon(&ic::MORE, 18.0).color(t.muted));
    if !open {
        return button;
    }
    row().child(button).child(more_menu(app, key, items))
}

fn more_menu(app: &App, key: &str, items: Vec<MoreItem>) -> El {
    let t = &app.theme;
    let mut list = col()
        .key(format!("{key}-menu"))
        .w(220.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.94))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("menu")
        .focus_group();
    for item in items {
        let run = item.run.clone();
        let tone = if item.danger { t.error } else { t.text };
        let k = key.to_owned();
        list = list.child(
            row()
                .key(format!("{key}-{}", item.key))
                .h(38.0)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_SM)
                .hover(t.hover)
                .focus_highlight(t.hover)
                .role("menuitem")
                .label(item.label.as_str())
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(move |s: &mut App, tx: &mut rune::Tx| {
                    s.scratch.remove(&k);
                    run(s, tx);
                })
                .child(icon(item.glyph, 16.0).color(if item.danger { t.error } else { t.muted }))
                .child(text(item.label).font(ty::BODY).color(tone).grow(1.0)),
        );
    }
    let k = key.to_owned();
    list.anchored(key, rune::Side::Bottom, rune::Align::End, 6.0)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .modal(true, move |s: &mut App| {
            s.scratch.remove(&k);
        })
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
// List rows

/// A list row's height: 8 pt padding around 52 pt art. The queue's drag counts whole rows.
pub(super) const ROW_H: f32 = 68.0;
/// The one art slot every list row has: a 52 pt square. Covers fill it, a video's 16:9
/// thumbnail is cropped to it, artists and channels are a round face, so titles start on one
/// line in any list.
const ART: f32 = 52.0;
const LEAD_W: f32 = 24.0;
const MORE_W: f32 = 32.0;
const ROW_GAP: f32 = 14.0;
/// The widest a list's rows get: past this, columns would drift apart on a wide window and a
/// duration would sit far from its title. Lists read as one tight table at any window width.
pub(crate) const LIST_MAX: f32 = 880.0;

/// How a list lays out its item.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Layout {
    /// Mixed kinds (Saved All, Recently played All): the kind and creator sit right under the
    /// title ("Album · Kitchen Atlas"); the trailing columns are only duration and actions.
    #[default]
    Mixed,
    /// One kind (saved songs, the queue): labelled columns, as YouTube Music's tables:
    /// Title | Artist | Plays or views | time.
    Table,
}

/// Column widths for a Library list row. In a [`Layout::Table`] the flexible columns split
/// what the fixed slots leave 45 / 25 / 20 (title / artist / plays), and narrow lists drop the
/// third column, then Artist; a [`Layout::Mixed`] list has the title column only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ListCols {
    pub title: f32,
    pub artist: Option<f32>,
    pub third: Option<f32>,
}

/// The width a list's rows take inside `inner` (the page's width inside its padding).
pub(super) fn list_width(inner: f32) -> f32 {
    inner.min(LIST_MAX)
}

/// `width`: the row's width (see [`list_width`]); `lead`: a leading slot (the queue's drag
/// handle or playing mark).
pub(super) fn list_cols(width: f32, lead: bool, layout: Layout, has_third: bool) -> ListCols {
    let fixed = 20.0
        + if lead { LEAD_W + ROW_GAP } else { 0.0 }
        + ART
        + widgets::DURATION_COL
        + MORE_W
        + ROW_GAP * 3.0;
    let table = layout == Layout::Table;
    let artist = table && width >= 600.0;
    let third = table && has_third && width >= 840.0;
    let extra = ROW_GAP * (artist as u8 + third as u8) as f32;
    let rest = (width - fixed - extra).max(120.0);
    match (artist, third) {
        (true, true) => ListCols {
            title: rest * 0.45 / 0.9,
            artist: Some(rest * 0.25 / 0.9),
            third: Some(rest * 0.20 / 0.9),
        },
        (true, false) => ListCols {
            title: rest * 0.62,
            artist: Some(rest * 0.38),
            third: None,
        },
        _ => ListCols {
            title: rest,
            artist: None,
            third: None,
        },
    }
}

/// What a list row carries besides its item.
#[derive(Clone, Copy)]
pub(super) struct RowOpts {
    pub layout: Layout,
    /// A table's third column (plays or views); off when no item in the list has one.
    pub third: bool,
    /// The row spans the page's full width (a table on a page of grids, so every section
    /// shares one edge) instead of stopping at [`LIST_MAX`].
    pub full: bool,
}

impl Default for RowOpts {
    fn default() -> Self {
        Self {
            layout: Layout::Mixed,
            third: true,
            full: false,
        }
    }
}

/// A row's art in the square slot: the cover, a video's thumbnail cropped square, or a round
/// face for artists and channels. The play cue (or the equaliser while playing) shows over it.
pub(crate) fn row_art(app: &App, m: &Media, playing: bool) -> El {
    let t = &app.theme;
    let round = matches!(m.kind, MediaKind::Artist | MediaKind::Channel);
    let wide = matches!(m.kind, MediaKind::Video | MediaKind::Playlist);
    let r = if round { ART / 2.0 } else { sz::R_SM };
    let (url, size) = if round && !m.channel_thumbnail.is_empty() {
        (m.channel_thumbnail.clone(), crate::images::Size::AVATAR)
    } else if wide {
        (
            crate::images::thumb_url(m, crate::images::Size::CARD),
            crate::images::Size::CARD,
        )
    } else {
        (
            crate::images::thumb_url(m, crate::images::Size::SQUARE),
            crate::images::Size::SQUARE,
        )
    };
    let mut art = el()
        .size(ART, ART)
        .radius(r)
        .clip_rounded(r)
        .fill(t.raised)
        .center();
    art = match app
        .images
        .get(&url, size)
        .filter(|_| app.config.thumbnails && !url.is_empty())
    {
        Some(img) => art.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
        ),
        None => art.child(widgets::art_fallback(t, m, 18.0)),
    };
    if !m.collection() || matches!(m.kind, MediaKind::Album | MediaKind::Playlist) {
        art = art.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .fill(rune::Color::BLACK.alpha(0.45))
                .group_opacity(if playing { 1.0 } else { 0.0 }, 1.0)
                .child(if playing {
                    widgets::equalizer(rune::Color::WHITE, 16.0)
                } else {
                    icon(&ic::PLAY, 18.0).color(rune::Color::WHITE)
                }),
        );
    }
    art
}

/// An item's kind in words, for a mixed list's subtitle.
pub(super) fn kind_word(m: &Media) -> &'static str {
    match m.kind {
        MediaKind::Video => "Video",
        MediaKind::Song => "Song",
        MediaKind::Album => "Album",
        MediaKind::Playlist => "Playlist",
        MediaKind::Artist => "Artist",
        MediaKind::Channel => "Channel",
        MediaKind::Station => "Station",
    }
}

/// A mixed list's subtitle: the kind, then the creator unless it only repeats the title
/// ("Album · Kitchen Atlas", "Video · Field Notes", "Channel").
pub(super) fn kind_line(m: &Media) -> String {
    let creator = m.creator.trim();
    if creator.is_empty() || creator == m.title {
        kind_word(m).to_owned()
    } else {
        format!("{} · {creator}", kind_word(m))
    }
}

/// A table's third column: a play or view count (an album, playlist or station names its kind).
fn third_text(m: &Media) -> String {
    match m.kind {
        MediaKind::Album | MediaKind::Playlist | MediaKind::Station => {
            return kind_word(m).to_owned();
        }
        MediaKind::Artist | MediaKind::Channel => return String::new(),
        MediaKind::Song | MediaKind::Video => {}
    }
    let v = m.views_text.trim();
    if !v.is_empty() {
        return v.to_owned();
    }
    m.view_count
        .map(|n| {
            let word = if m.kind == MediaKind::Video {
                "views"
            } else {
                "plays"
            };
            format!("{} {word}", widgets::count(n))
        })
        .unwrap_or_default()
}

/// The third column's heading: plays for songs, views when the list has videos; `None` when no
/// item has a count, so a table never carries an empty column.
pub(super) fn third_label(items: &[Media]) -> Option<&'static str> {
    if !items.iter().any(|m| !third_text(m).is_empty()) {
        None
    } else if items.iter().any(|m| m.kind == MediaKind::Video) {
        Some("Views")
    } else {
        Some("Plays")
    }
}

/// The labelled header over a [`Layout::Table`] list: # or lead slot, Title, Artist, the third
/// column and a clock over the durations, aligned with [`list_row`]'s columns.
pub(super) fn list_header(app: &App, width: f32, lead: bool, third: Option<&str>) -> El {
    let t = &app.theme;
    let width = list_width(width);
    let cols = list_cols(width, lead, Layout::Table, third.is_some());
    let label = |s: &str, w: f32| {
        el().w(w)
            .child(text(s).font(ty::LABEL).color(t.muted).max_lines(1))
    };
    let mut r = row()
        .key("lib-list-header")
        .w(width)
        .h(34.0)
        .px(10.0)
        .gap(ROW_GAP)
        .center_y();
    if lead {
        r = r.child(el().w(LEAD_W));
    }
    r = r.child(el().w(ART)).child(label("Title", cols.title));
    if let Some(w) = cols.artist {
        r = r.child(label("Artist", w));
    }
    if let (Some(w), Some(name)) = (cols.third, third) {
        r = r.child(label(name, w));
    }
    let header = r
        .child(el().grow(1.0))
        .child(
            el().w(widgets::DURATION_COL)
                .items_end()
                .child(icon(&ic::CLOCK, 14.0).color(t.muted)),
        )
        .child(el().w(MORE_W));
    col().w_full().px(sz::PAGE_PAD - 10.0).child(header).child(
        el().w_full()
            .px(10.0)
            .child(el().w(width - 20.0).h(1.0).fill(t.hairline)),
    )
}

/// One row of a Library list on [`list_cols`]: lead, art, title (with the kind and creator
/// under it in a mixed list), Artist and plays in a table, the duration right-aligned at the
/// column edge, then the ⋮. `width` is the list's inner width; rows stop at [`LIST_MAX`].
pub(super) fn list_row(app: &App, m: &Media, key: &str, width: f32, opts: RowOpts) -> El {
    let t = &app.theme;
    let width = if opts.full { width } else { list_width(width) };
    let cols = list_cols(width, false, opts.layout, opts.third);
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    let mut title = col().w(cols.title).gap(2.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(if playing { t.accent } else { t.text })
            .max_lines(1),
    );
    let sub = match opts.layout {
        Layout::Mixed => kind_line(m),
        // A table names the artist in its column; once that column drops, under the title.
        Layout::Table if cols.artist.is_none() => m.creator.clone(),
        Layout::Table => String::new(),
    };
    if !sub.is_empty() {
        title = title.child(text(sub).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    let mut r = row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w(width)
        .h(ROW_H)
        .px(10.0)
        .gap(ROW_GAP)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .hover_group()
        .cursor(rune::Cursor::Pointer)
        .child(row_art(app, m, playing))
        .child(title);
    if let Some(w) = cols.artist {
        let artist = match m.kind {
            MediaKind::Artist | MediaKind::Channel if m.creator.is_empty() => kind_word(m).into(),
            _ => m.creator.clone(),
        };
        r = r.child(
            el().w(w)
                .child(text(artist).font(ty::BODY).color(t.muted).max_lines(1)),
        );
    }
    if let Some(w) = cols.third {
        r = r.child(
            el().w(w).child(
                text(third_text(m))
                    .font(ty::BODY)
                    .color(t.muted)
                    .max_lines(1),
            ),
        );
    }
    let duration = widgets::duration_text(m)
        .filter(|_| !m.collection())
        .unwrap_or_else(|| if m.live { "Live".into() } else { String::new() });
    let more_key = format!("{key}-more");
    let items = widgets::media_menu(app, m);
    let more = el()
        .key(more_key.clone())
        .size(MORE_W, MORE_W)
        .radius(MORE_W / 2.0)
        .center()
        .group_opacity(0.0, 1.0)
        .hover(t.hover)
        .role("button")
        .label("More actions")
        .help("More actions")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| widgets::open_menu(s, more_key.clone(), items.clone()))
        .child(icon(&ic::MORE, 16.0).color(t.muted));
    // A hairline between rows ties a title to its columns across the table.
    r = r.child(
        el().key(format!("{key}-sep"))
            .pin(Some(10.0), None, Some(10.0), Some(0.0))
            .h(1.0)
            .fill(t.hairline.alpha(0.6))
            .inert(),
    );
    // The spare width (rounding) goes before the duration, so durations sit at the edge.
    r.child(el().grow(1.0))
        .child(
            el().w(widgets::DURATION_COL)
                .items_end()
                .child(text(duration).font(ty::NUM).color(t.muted)),
        )
        .child(more)
}

/// A plain list of items on the page's columns (saved songs, a shelf's songs).
fn list_rows(
    app: &App,
    items: &[Media],
    key: &str,
    width: f32,
    layout: Layout,
    full: bool,
    siblings: &Rc<Vec<Media>>,
) -> El {
    let third = third_label(items).is_some();
    let mut c = col().w_full().px(sz::PAGE_PAD - 10.0);
    for (i, m) in items.iter().enumerate() {
        let (media, sib) = (m.clone(), siblings.clone());
        c = c.child(
            list_row(
                app,
                m,
                &format!("{key}-{i}-{}", short_hash(&m.url)),
                width,
                RowOpts {
                    layout,
                    third,
                    full,
                },
            )
            .on_press(move |s: &mut App| {
                crate::player::actions::open_item(s, Tab::Home, &media, &sib)
            }),
        );
    }
    c
}

// ---------------------------------------------------------------------------------------------
// Days

/// Recently played, grouped as YouTube's history is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub(super) enum Day {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

impl Day {
    pub fn label(self) -> &'static str {
        match self {
            Day::Today => "Today",
            Day::Yesterday => "Yesterday",
            Day::ThisWeek => "This week",
            Day::Earlier => "Earlier",
        }
    }
}

/// The day a play at `at` (unix seconds) falls in, seen from `now`, on the local calendar.
/// Unknown times are "Earlier".
pub(super) fn day_of(at: Option<i64>, now: i64) -> Day {
    use chrono::{Local, TimeZone};
    let Some(at) = at else {
        return Day::Earlier;
    };
    let (Some(then), Some(today)) = (
        Local.timestamp_opt(at, 0).single(),
        Local.timestamp_opt(now, 0).single(),
    ) else {
        return Day::Earlier;
    };
    let days = (today.date_naive() - then.date_naive()).num_days();
    match days {
        ..=0 => Day::Today,
        1 => Day::Yesterday,
        2..=6 => Day::ThisWeek,
        _ => Day::Earlier,
    }
}

/// Each item's day, newest first. An item with no recorded time (played elsewhere, or before
/// times were kept) was played after the next timed item below it, so it takes that item's
/// day, and the unknown tail is "Earlier". The history is newest first, so a day never steps
/// back to a newer one.
pub(super) fn history_days(
    items: &[Media],
    played_at: &std::collections::BTreeMap<String, i64>,
    now: i64,
) -> Vec<Day> {
    let stamped: Vec<Option<Day>> = items
        .iter()
        .map(|m| played_at.get(&m.url).map(|at| day_of(Some(*at), now)))
        .collect();
    let mut below = Day::Earlier;
    let mut filled = vec![Day::Earlier; items.len()];
    for i in (0..items.len()).rev() {
        if let Some(d) = stamped[i] {
            below = d;
        }
        filled[i] = stamped[i].unwrap_or(below);
    }
    let mut last = Day::Today;
    filled
        .into_iter()
        .map(|d| {
            last = d.max(last);
            last
        })
        .collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// After the history was read: stamps what was played since the last read (the items now above
/// the previous head) with the time, and forgets stamps for items the history dropped.
fn stamp_history(app: &mut App, previous_head: Option<String>) {
    let now = unix_now();
    let mut changed = false;
    if app.config.playback_history
        && let Some(head) = previous_head
    {
        let fresh: Vec<String> = app
            .library
            .history
            .iter()
            .take_while(|m| m.url != head)
            .map(|m| m.url.clone())
            .collect();
        // A head that vanished (history cleared elsewhere) stamps nothing: the order says no
        // more than "newer than before".
        if fresh.len() < app.library.history.len() {
            for url in fresh {
                app.prefs.played_at.insert(url, now);
                changed = true;
            }
        }
    }
    let before = app.prefs.played_at.len();
    let keep: std::collections::HashSet<&str> =
        app.library.history.iter().map(|m| m.url.as_str()).collect();
    app.prefs.played_at.retain(|u, _| keep.contains(u.as_str()));
    changed |= app.prefs.played_at.len() != before;
    if changed {
        app.prefs.save(&app.be);
    }
}

// ---------------------------------------------------------------------------------------------
// Page

/// The page's own name: each Library item in the sidebar is its own page.
pub fn title(tab: LibraryTab) -> &'static str {
    match tab {
        LibraryTab::Saved => "Saved",
        LibraryTab::History => "Recently played",
        LibraryTab::Playlists => "Playlists",
        LibraryTab::Following => "Following",
        LibraryTab::Queue => "Queue",
    }
}

/// Whether the page has anything its filter could narrow (an empty page shows no filter).
fn filterable(app: &App, tab: LibraryTab) -> bool {
    match tab {
        LibraryTab::Saved => !app.library.saved.is_empty(),
        LibraryTab::History => !app.library.history.is_empty(),
        LibraryTab::Playlists => {
            !app.library.local.playlists.is_empty() || !app.library.playlists.is_empty()
        }
        LibraryTab::Following => !app.library.local.follows.is_empty(),
        LibraryTab::Queue => !app.player.queue.is_empty() || !app.player.context_items().is_empty(),
    }
}

/// How wide a table page's rows are (`None` on grid and shelf pages, which take the full
/// width). The header, the chips and Play / Shuffle share that column, so Play ends where the
/// table it plays ends.
fn page_column(app: &App, tab: LibraryTab, inner: f32) -> Option<f32> {
    match tab {
        LibraryTab::Queue => Some(list_width(inner)),
        LibraryTab::Saved => {
            let kinds = kinds_in(&saved_items(app));
            (kinds == [KindFilter::Songs] || kinds == [KindFilter::Videos])
                .then(|| list_width(inner))
        }
        // Mixed or one kind, Recently played is one list on the table's column.
        LibraryTab::History => (!app.library.history.is_empty()).then(|| list_width(inner)),
        _ => None,
    }
}

/// The box (page padding included) whose content edges are a `width` list's content edges:
/// rows sit 10 pt outside the padding and keep 10 pt inside, so text lines up on both sides.
pub(crate) fn column_box(width: f32) -> f32 {
    width + sz::PAGE_PAD * 2.0 - 20.0
}

pub fn view(app: &App, cx: &mut Cx<App>, tab: LibraryTab) -> El {
    // Row 1, the same on every Library page: title and count; sort, filter and "…" on the right.
    // The top bar's field stays a catalog search on every page.
    let filter = (filterable(app, tab) || !app.page_filter.is_empty()).then(|| {
        let hint = app.page_scope().map_or("Filter", |p| p.hint);
        page_filter_field(app, hint)
    });
    let mut header = col()
        .w_full()
        .px(sz::PAGE_PAD)
        .pt(sz::TOPBAR + 24.0)
        .pb(12.0)
        .child(page_header(
            app,
            title(tab),
            page_count(app, tab),
            play_buttons(app, tab),
            sort_for_page(app, tab),
            filter,
            page_actions(app, tab),
        ));
    if let Some(confirm) = confirm_row(app, tab) {
        header = header.child(confirm);
    }
    let inner = cx.layout_size("lib-scroll").map(|s| s[0]).unwrap_or(1180.0) - sz::PAGE_PAD * 2.0;
    // Table pages: the header column stops where the table stops.
    let column = page_column(app, tab, inner).map(column_box);
    if let Some(w) = column {
        header = header.max_w(w);
    }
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
        LibraryTab::Following => scroll_page(app)
            .child(
                el().w_full()
                    .px(sz::PAGE_PAD)
                    .pt(4.0)
                    .pb(16.0)
                    .child(crate::ui::library_local::following(app, cx)),
            )
            .child(bottom_pad(app)),
        LibraryTab::Queue => scroll_page(app)
            .child(queue::body(app, inner))
            .child(bottom_pad(app)),
    };
    // Under the title: Play / Shuffle, the kind chips and the sort (Saved, Recently played,
    // Playlists, Following), or on the Queue what is playing, pinned while the rest scrolls.
    let under = match tab {
        LibraryTab::Queue => queue::now_row(app, inner),
        _ => action_row(app, tab),
    }
    .map(|u| match column {
        Some(w) => u.max_w(w),
        None => u,
    });
    // The capsule's fade is drawn once for every page (ui/mod.rs), not here.
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(header)
        .child(under.unwrap_or_else(|| el().key("lib-under-none")))
        .child(body)
}

/// How many items the page holds, as its header says it ("18 items", "3 channels").
fn page_count(app: &App, tab: LibraryTab) -> Option<String> {
    let n = match tab {
        LibraryTab::Saved => app.library.saved.len(),
        LibraryTab::History => app.library.history.len(),
        LibraryTab::Playlists => app.library.local.playlists.len() + app.library.playlists.len(),
        LibraryTab::Following => app.library.local.follows.len(),
        LibraryTab::Queue => app.player.queue.len(),
    };
    if n == 0 {
        return None;
    }
    Some(match tab {
        LibraryTab::Playlists => plural(n, "playlist"),
        LibraryTab::Following => plural(n, "channel"),
        LibraryTab::Queue => format!("{n} queued"),
        _ => plural(n, "item"),
    })
}

/// What Play and Shuffle play on a page: what the chips and the filter leave, in the page's
/// order, minus collections (an album or channel opens; it isn't one track).
pub(super) fn page_playable(app: &App, tab: LibraryTab) -> Vec<Media> {
    let items = match tab {
        // All, across kinds, is shelves: each playable shelf has its own Play, so nothing plays
        // in an order the page doesn't show. The header plays one kind's list, as listed.
        LibraryTab::Saved => {
            let items = saved_items(app);
            if kinds_in(&items).len() > 1 {
                return Vec::new();
            }
            items
        }
        LibraryTab::History => {
            let kind = effective_kind(app, &app.library.history);
            app.library
                .history
                .iter()
                .filter(|m| kind.keeps(m) && app.page_match([m.title.as_str(), m.creator.as_str()]))
                .cloned()
                .collect()
        }
        _ => Vec::new(),
    };
    items.into_iter().filter(|m| !m.collection()).collect()
}

/// Saved as the page shows it: the filter, the kind chip, then the sort.
fn saved_items(app: &App) -> Vec<Media> {
    let kind = effective_kind(app, &app.library.saved);
    let mut items: Vec<Media> = filter_media(&app.library.saved, &app.page_filter)
        .into_iter()
        .filter(|m| kind.keeps(m))
        .collect();
    sorted_by(&mut items, app.library.sort, |m| {
        (m.title.as_str(), m.creator.as_str())
    });
    items
}

/// Row 2 under a Library title: the kind chips, from the content edge. Play and Shuffle live on
/// the title row, so this row is chips only and nothing on it moves.
fn action_row(app: &App, tab: LibraryTab) -> Option<El> {
    let chips = match tab {
        LibraryTab::Saved => kind_chips(app, &app.library.saved),
        LibraryTab::History => kind_chips(app, &app.library.history),
        _ => None,
    }?;
    Some(
        row()
            .key("lib-actions")
            .w_full()
            .h(40.0)
            .px(sz::PAGE_PAD)
            .mb(12.0)
            .center_y()
            .child(chips),
    )
}

/// Play and Shuffle for what the page lists, on the title row. Saved's "All" (shelves of
/// different kinds) has none: each shelf plays itself, so nothing plays in an unseen order.
fn play_buttons(app: &App, tab: LibraryTab) -> Option<El> {
    let t = &app.theme;
    if page_playable(app, tab).is_empty() {
        return None;
    }
    let label = if app.library.kind == KindFilter::Songs && tab == LibraryTab::Saved {
        "Play all"
    } else {
        "Play"
    };
    Some(
        row()
            .key("lib-play-group")
            .gap(8.0)
            .center_y()
            .child(
                crate::ui::browse::play_button(app)
                    .key("lib-play")
                    .label(label)
                    .on_press(move |s: &mut App| play_page(s, tab, false)),
            )
            .child(
                button(t, "Shuffle", Some(&ic::SHUFFLE), Kind::Secondary)
                    .key("lib-shuffle")
                    .on_press(move |s: &mut App| play_page(s, tab, true)),
            ),
    )
}

/// The header's sort control, on pages with an order to choose and more than one item.
fn sort_for_page(app: &App, tab: LibraryTab) -> Option<El> {
    // The Queue has no order to pick; its slot holds the Autoplay switch that decides its tail.
    if tab == LibraryTab::Queue {
        return Some(queue::autoplay_switch(app));
    }
    let sorts = sorts_for(tab);
    let many = match tab {
        LibraryTab::Saved => app.library.saved.len() > 1,
        LibraryTab::Playlists => {
            app.library.local.playlists.len() + app.library.playlists.len() > 1
        }
        LibraryTab::Following => app.library.local.follows.len() > 1,
        _ => false,
    };
    (!sorts.is_empty() && many).then(|| sort_control(app, sorts))
}

/// Plays what the page shows, from the top or shuffled, with the rest as the list.
fn play_page(app: &mut App, tab: LibraryTab, shuffle: bool) {
    let items = page_playable(app, tab);
    let request = match tab {
        LibraryTab::History => vidcue_core::BrowseRequest::History,
        _ => vidcue_core::BrowseRequest::SavedMedia {
            query: String::new(),
        },
    };
    crate::player::actions::play_all(app, Tab::Home, request, &items, shuffle);
}

/// While the sort menu is open (in `App::scratch`, so a page change can't strand it).
const SORT_MENU: &str = "lib-sort";

/// Sort: one "Recent ▾" button fastened to the filter field; its menu lists the orders.
fn sort_control(app: &App, sorts: &'static [Sort]) -> El {
    let t = &app.theme;
    let current = if sorts.contains(&app.library.sort) {
        app.library.sort
    } else {
        Sort::Recent
    };
    let open = app.scratch.contains_key(SORT_MENU);
    let button = row()
        .key(SORT_MENU)
        .h(36.0)
        .pl(14.0)
        .pr(10.0)
        .gap(6.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(if open { t.overlay } else { t.hover })
        .hover(t.overlay)
        .role("button")
        .label(format!("Sort by {}", current.label()))
        .help("Sort")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App| {
            if s.scratch.remove(SORT_MENU).is_none() {
                s.scratch.insert(SORT_MENU.into(), String::new());
            }
        })
        .child(text(current.label()).font(ty::SMALL_STRONG).color(t.text))
        .child(icon(&ic::DOWN, 12.0).color(t.muted));
    if !open {
        return button;
    }
    let mut list = col()
        .key("lib-sort-menu")
        .w(180.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.94))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("menu")
        .focus_group();
    for &s in sorts {
        let on = s == current;
        list = list.child(
            row()
                .key(format!("lib-sort-{}", s.label().to_lowercase()))
                .h(36.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .radius(sz::R_SM)
                .hover(t.hover)
                .focus_highlight(t.hover)
                .role("menuitemradio")
                .label(s.label())
                .cursor(rune::Cursor::Pointer)
                .on_press(move |a: &mut App| {
                    a.library.sort = s;
                    a.scratch.remove(SORT_MENU);
                })
                .child(
                    text(s.label())
                        .font(if on { ty::BODY_STRONG } else { ty::BODY })
                        .color(t.text)
                        .grow(1.0),
                )
                .child(if on {
                    icon(&ic::CHECK, 15.0).color(t.accent)
                } else {
                    el().w(15.0)
                }),
        );
    }
    let menu = list
        .anchored(SORT_MENU, rune::Side::Bottom, rune::Align::Start, 6.0)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .modal(true, |s: &mut App| {
            s.scratch.remove(SORT_MENU);
        });
    row().child(button).child(menu)
}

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

/// The page's own actions, in its "…" overflow. The queue's Clear sits on "Next in queue", the
/// section it empties, not here.
fn page_actions(app: &App, tab: LibraryTab) -> Vec<MoreItem> {
    match tab {
        LibraryTab::History if !app.library.history.is_empty() => vec![MoreItem {
            key: "clear-history",
            glyph: &ic::TRASH,
            label: "Clear history…".into(),
            danger: true,
            run: Rc::new(|s: &mut App, _| s.library.confirm_clear = true),
        }],
        _ => Vec::new(),
    }
}

/// A destructive overflow action's confirmation, as a strip under the header row.
fn confirm_row(app: &App, tab: LibraryTab) -> Option<El> {
    let t = &app.theme;
    (tab == LibraryTab::History && app.library.confirm_clear).then(|| {
        row()
            .key("lib-confirm")
            .w_full()
            .mt(12.0)
            .px(16.0)
            .py(10.0)
            .gap(12.0)
            .center_y()
            .radius(sz::R_MD)
            .fill(t.raised)
            .child(icon(&ic::TRASH, 16.0).color(t.error))
            .child(
                text("Clear everything you played? This can't be undone.")
                    .font(ty::BODY_STRONG)
                    .color(t.text)
                    .grow(1.0),
            )
            .child(
                button(t, "Cancel", None, Kind::Ghost)
                    .on_press(|s: &mut App| s.library.confirm_clear = false),
            )
            .child(
                button(t, "Clear history", Some(&ic::TRASH), Kind::Danger)
                    .key("lib-confirm-clear")
                    .on_press(clear_history),
            )
    })
}

fn clear_history(app: &mut App) {
    app.library.confirm_clear = false;
    app.library.history.clear();
    app.prefs.played_at.clear();
    app.prefs.save(&app.be);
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

/// How many of a kind a Saved shelf shows before "Show all".
const SHELF_MAX: usize = 20;
/// Songs in the All view: a short list, as YouTube Music's library shows them.
const SHELF_SONGS: usize = 4;

/// The tile width for a shape on the shared grid rule.
fn tile_width(shape: Shape, inner: f32) -> f32 {
    let min = match shape {
        Shape::Wide => MIN_WIDE,
        Shape::Square => MIN_SQUARE,
        Shape::Round => MIN_ROUND,
    };
    grid_fit(inner.max(1.0), min).1
}

/// One kind's heading on the All view: its name, the count, Play (a shelf of tracks plays
/// itself, in the order it shows) and Show all (picks its chip).
fn shelf_heading(app: &App, k: KindFilter, group: &[Media], more: bool) -> El {
    let t = &app.theme;
    let n = group.len();
    let mut r = row()
        .w_full()
        .px(sz::PAGE_PAD)
        .gap(10.0)
        .center_y()
        .child(text(k.label()).font(ty::H2).color(t.text))
        .child(text(n.to_string()).font(ty::SMALL).color(t.muted))
        .child(el().grow(1.0));
    let tracks: Vec<Media> = group.iter().filter(|m| !m.collection()).cloned().collect();
    if !tracks.is_empty() {
        r = r.child(
            button(t, "Play", Some(&ic::PLAY), Kind::Secondary)
                .key(format!("saved-play-{}", k.label().to_lowercase()))
                .label(format!("Play {}", k.label().to_lowercase()))
                .on_press(move |s: &mut App| {
                    crate::player::actions::play_all(
                        s,
                        Tab::Home,
                        vidcue_core::BrowseRequest::SavedMedia {
                            query: String::new(),
                        },
                        &tracks,
                        false,
                    )
                }),
        );
    }
    if more {
        r = r.child(
            button(t, "Show all", None, Kind::Ghost)
                .key(format!("saved-all-{}", k.label().to_lowercase()))
                .on_press(move |s: &mut App| s.library.kind = k),
        );
    }
    r
}

/// Saved, All: one shelf per kind (songs as a short list), each with its count and Show all,
/// so every kind is in reach without scrolling past the others.
fn saved_shelves(app: &App, items: &[Media], inner: f32) -> El {
    let list = Rc::new(items.to_vec());
    let mut page = col().w_full().pt(4.0).gap(30.0);
    for k in kinds_in(items) {
        let group: Vec<Media> = items
            .iter()
            .filter(|m| KindFilter::of(m) == k)
            .cloned()
            .collect();
        let n = group.len();
        let mut shelf = col().w_full().gap(12.0);
        if k == KindFilter::Songs {
            // A page of shelves has one edge: the songs table spans the grid's full width, its
            // columns spread across it, so its Play lines up with the shelves' actions.
            shelf = shelf
                .child(shelf_heading(app, k, &group, n > SHELF_SONGS))
                .child(list_rows(
                    app,
                    &group[..n.min(SHELF_SONGS)],
                    "saved-song",
                    inner,
                    Layout::Table,
                    true,
                    &list,
                ));
            page = page.child(shelf);
            continue;
        }
        let sh = group.first().map(shape).unwrap_or(Shape::Square);
        let w = tile_width(sh, inner);
        let fits = ((inner + GRID_GAP) / (w + GRID_GAP)).floor() as usize;
        let mut strip = row().px(sz::PAGE_PAD).gap(GRID_GAP).items_start();
        for (i, m) in group.iter().take(SHELF_MAX).enumerate() {
            let tile = if shape(m) == Shape::Round {
                media_person(app, m, w, &list)
            } else {
                let cx = CardCtx {
                    key: format!("saved-{}-{i}-{}", k.label(), short_hash(&m.url)),
                    width: w,
                    tab: Tab::Home,
                    siblings: list.clone(),
                };
                widgets::media_card(app, m, &cx)
            };
            strip = strip.child(tile);
        }
        shelf = shelf.child(shelf_heading(app, k, &group, n > fits)).child(
            el().key(format!("saved-shelf-{}", k.label().to_lowercase()))
                .w_full()
                .scroll_x()
                .scroll_edge_fade(sz::PAGE_PAD)
                .child(strip),
        );
        page = page.child(shelf);
    }
    page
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
    let sort = app.library.sort;
    let items = saved_items(app);
    if items.is_empty() {
        return scroll_page(app).child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing saved matches that filter.",
        ));
    }
    let width = cx.layout_size("lib-scroll").map(|s| s[0]).unwrap_or(1180.0);
    let inner = width - sz::PAGE_PAD * 2.0;
    // All, with more than one kind: a shelf per kind.
    if kind == KindFilter::All && kinds_in(&items).len() > 1 {
        return scroll_page(app)
            .child(saved_shelves(app, &items, inner))
            .child(bottom_pad(app));
    }
    // One kind of track (songs, or videos): a table with labelled columns, not cards.
    let kinds = kinds_in(&items);
    if kinds == [KindFilter::Songs] || kinds == [KindFilter::Videos] {
        let third = third_label(&items);
        let list = Rc::new(items);
        let n = list.len();
        let rows = list.clone();
        return virtual_page(
            "lib-scroll",
            n + 2,
            ROW_H,
            (
                query,
                kind,
                sort,
                n,
                inner as u32,
                rows.first().map(|m| short_hash(&m.url)),
            ),
            move |s: &App, i| {
                if i == 0 {
                    return list_header(s, inner, false, third);
                }
                let Some(m) = rows.get(i - 1) else {
                    return bottom_pad(s);
                };
                let (media, sib) = (m.clone(), rows.clone());
                el().w_full().px(sz::PAGE_PAD - 10.0).child(
                    list_row(
                        s,
                        m,
                        &format!("saved-song-{i}-{}", short_hash(&m.url)),
                        inner,
                        RowOpts {
                            layout: Layout::Table,
                            third: third.is_some(),
                            full: false,
                        },
                    )
                    .on_press(move |s: &mut App| {
                        crate::player::actions::open_item(s, Tab::Home, &media, &sib)
                    }),
                )
            },
        );
    }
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
            sort,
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

/// One line of the Recently played list: a day's label, or an item (its index in the list).
#[derive(Clone, Copy)]
enum HistLine {
    Notice,
    /// The column header, when the list holds one kind (a table).
    Header,
    Day(Day),
    Item(usize),
    End,
}

fn history_body(app: &App, cx: &mut Cx<App>) -> El {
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
    // Days come from the whole history, so a filter doesn't move an item to another day.
    let days = history_days(&app.library.history, &app.prefs.played_at, unix_now());
    let kept: Vec<(Media, Day)> = app
        .library
        .history
        .iter()
        .zip(days)
        .filter(|(m, _)| kind.keeps(m) && app.page_match([m.title.as_str(), m.creator.as_str()]))
        .map(|(m, d)| (m.clone(), d))
        .collect();
    if kept.is_empty() {
        return scroll_page(app).child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing you played matches that filter.",
        ));
    }
    let inner = cx.layout_size("lib-scroll").map(|s| s[0]).unwrap_or(1180.0) - sz::PAGE_PAD * 2.0;
    // One kind (the chip, or a history of just songs): a table; mixed kinds name theirs under
    // each title.
    let shown: Vec<Media> = kept.iter().map(|(m, _)| m.clone()).collect();
    let layout = if kinds_in(&shown).len() == 1 {
        Layout::Table
    } else {
        Layout::Mixed
    };
    let third = third_label(&shown);
    let mut lines = vec![HistLine::Notice];
    if layout == Layout::Table {
        lines.push(HistLine::Header);
    }
    let mut last = None;
    for (i, (_, d)) in kept.iter().enumerate() {
        if last != Some(*d) {
            lines.push(HistLine::Day(*d));
            last = Some(*d);
        }
        lines.push(HistLine::Item(i));
    }
    lines.push(HistLine::End);
    let items = Rc::new(kept.into_iter().map(|(m, _)| m).collect::<Vec<_>>());
    let lines = Rc::new(lines);
    let total = lines.len();
    let version = (
        items.len(),
        notice.is_some(),
        app.page_filter.clone(),
        kind,
        inner as u32,
        items.first().map(|m| short_hash(&m.url)),
        total,
        layout == Layout::Table,
    );
    virtual_page("lib-scroll", total, ROW_H, version, move |s: &App, i| {
        let t = &s.theme;
        match lines.get(i).copied() {
            Some(HistLine::Notice) => match &notice {
                Some(msg) => el()
                    .w_full()
                    .pb(8.0)
                    .child(banner(t, msg, Some(open_privacy(t)))),
                None => el().h(0.0),
            },
            Some(HistLine::Header) => list_header(s, inner, false, third).pb(4.0),
            Some(HistLine::Day(d)) => row()
                .w_full()
                .px(sz::PAGE_PAD)
                .pt(if i <= 1 { 4.0 } else { 20.0 })
                .pb(6.0)
                .child(text(d.label()).font(ty::LABEL).color(t.muted)),
            Some(HistLine::Item(n)) => {
                let Some(m) = items.get(n) else {
                    return el();
                };
                let media = m.clone();
                el().w_full().px(sz::PAGE_PAD - 10.0).child(
                    list_row(
                        s,
                        m,
                        &format!("hist-{n}-{}", short_hash(&m.url)),
                        inner,
                        RowOpts {
                            layout,
                            third: third.is_some(),
                            full: false,
                        },
                    )
                    .on_press(move |s: &mut App| {
                        crate::player::actions::open_item(
                            s,
                            Tab::Home,
                            &media,
                            std::slice::from_ref(&media),
                        )
                    }),
                )
            }
            Some(HistLine::End) | None => bottom_pad(s),
        }
    })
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
                KindFilter::Playlists,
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
        // Albums and playlists are kinds of their own: square covers, then wide playlists.
        let shapes = |k: KindFilter| -> Vec<Shape> {
            rows.iter()
                .filter_map(|r| match r {
                    GridRow::Tiles(sh, _, t) if KindFilter::of(&t[0]) == k => Some(*sh),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(shapes(KindFilter::Albums), vec![Shape::Square]);
        assert_eq!(shapes(KindFilter::Playlists), vec![Shape::Wide]);
        assert!(
            !KindFilter::Albums.keeps(&items[3]),
            "a playlist is not an album"
        );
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
    fn history_groups_by_local_day_and_never_steps_back_to_a_newer_day() {
        let now = 1_800_000_000;
        let day = 86_400;
        let items: Vec<Media> = ["a", "b", "c", "d", "e"].iter().map(|u| m(u, u)).collect();
        let mut at = std::collections::BTreeMap::new();
        at.insert("a".to_owned(), now - 30);
        at.insert("b".to_owned(), now - day);
        // "c" has no time: it was played after "d" (this week), so it takes that day.
        at.insert("d".to_owned(), now - 3 * day);
        at.insert("e".to_owned(), now - 30);
        let days = history_days(&items, &at, now);
        assert_eq!(
            days,
            vec![
                Day::Today,
                Day::Yesterday,
                Day::ThisWeek,
                Day::ThisWeek,
                // Newer than the one above it in a newest-first list: an old play replayed
                // without a fresh read. It stays in the older group rather than jump back.
                Day::ThisWeek,
            ]
        );
        assert_eq!(day_of(None, now), Day::Earlier);
        // An untimed tail is "Earlier".
        at.clear();
        at.insert("a".to_owned(), now);
        assert_eq!(
            history_days(&items[..3], &at, now),
            vec![Day::Today, Day::Earlier, Day::Earlier]
        );
        assert_eq!(day_of(Some(now - 30 * day), now), Day::Earlier);
    }

    #[test]
    fn list_columns_drop_album_then_artist_as_the_list_narrows() {
        // A list at its widest (LIST_MAX) carries all three columns.
        let wide = list_cols(LIST_MAX, false, Layout::Table, true);
        assert!(wide.artist.is_some() && wide.third.is_some());
        let mid = list_cols(760.0, true, Layout::Table, true);
        assert!(mid.artist.is_some() && mid.third.is_none());
        let narrow = list_cols(560.0, false, Layout::Table, true);
        assert!(narrow.artist.is_none() && narrow.third.is_none());
        assert!(
            wide.title > wide.artist.unwrap() && wide.artist > wide.third,
            "Title, then Artist, then plays: 45 / 25 / 20"
        );
        // A mixed list has the title column only: kind and creator sit under the title.
        let mixed = list_cols(LIST_MAX, false, Layout::Mixed, true);
        assert!(mixed.artist.is_none() && mixed.third.is_none());
        // Rows stop at LIST_MAX, so a wide window can't drift the columns apart.
        assert_eq!(list_width(1800.0), LIST_MAX);
        // No counts anywhere: no third column, the title and artist take its room.
        let bare = list_cols(LIST_MAX, false, Layout::Table, false);
        assert!(bare.third.is_none() && bare.title > wide.title);
        assert_eq!(list_width(700.0), 700.0);
    }

    #[test]
    fn mixed_rows_name_kind_and_creator_under_the_title() {
        let mut album = k("a", MediaKind::Album);
        album.title = "Midnight Drive".into();
        album.creator = "Kitchen Atlas".into();
        assert_eq!(kind_line(&album), "Album · Kitchen Atlas");
        let mut channel = k("c", MediaKind::Channel);
        channel.title = "Aurora Lab".into();
        channel.creator = "Aurora Lab".into();
        assert_eq!(kind_line(&channel), "Channel");
    }

    #[test]
    fn sorting_keeps_recent_order_and_sorts_title_and_creator_case_blind() {
        let mut items = vec![("b", "Zed"), ("A", "yak"), ("c", "Xu")];
        sorted_by(&mut items, Sort::Recent, |x| (x.0, x.1));
        assert_eq!(items[0].0, "b");
        sorted_by(&mut items, Sort::Title, |x| (x.0, x.1));
        assert_eq!(
            items.iter().map(|x| x.0).collect::<Vec<_>>(),
            ["A", "b", "c"]
        );
        sorted_by(&mut items, Sort::Creator, |x| (x.0, x.1));
        assert_eq!(
            items.iter().map(|x| x.1).collect::<Vec<_>>(),
            ["Xu", "yak", "Zed"]
        );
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
