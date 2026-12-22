//! Shelves: a feed whose items carry two or more provider sections ("Quick picks", "Listen
//! again") is shown as titled rows, as YouTube Music and the Android app show it. A shelf of
//! songs is a Quick picks grid (four rows, columns scrolling sideways); any other shelf is a
//! carousel of cards with ‹ › arrows. "Show all" opens a shelf as a grid on the same page.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::{Color, El, Live, ScrollPos, col, el, row, spacer, text};
use vidcue_core::{BrowseRequest, Media, MediaKind};

use crate::app::{App, FeedRoute, Tab};
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets::{self, CardCtx};

const GAP: f32 = widgets::GRID_GAP;
/// Rows in a Quick picks column.
const PICK_ROWS: usize = 4;

/// One titled shelf: its heading and the items under it, in feed order.
#[derive(Clone, Debug, PartialEq)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<Media>,
}

impl Shelf {
    pub fn songs(&self) -> bool {
        self.items.iter().all(|m| m.kind == MediaKind::Song)
    }
    fn playable(&self) -> bool {
        self.items
            .iter()
            .any(|m| !m.collection() && !m.live && !m.url.is_empty())
    }
}

/// Groups a Home or Music feed into shelves by section, when it has at least two named ones.
/// Searches and single-section feeds stay a grid (`None`). Items without a section follow
/// under "More for you".
pub fn group(route: &FeedRoute, items: &[Media]) -> Option<Vec<Shelf>> {
    if route.tab == Tab::Music && matches!(route.request, BrowseRequest::Search(_)) {
        return search_groups(items);
    }
    if route.tab == Tab::Radio
        || crate::feed::search_query(&route.request).is_some()
        || matches!(route.request, BrowseRequest::RadioSearch(_))
    {
        return None;
    }
    let mut shelves: Vec<Shelf> = Vec::new();
    for m in items {
        let title = m.section.trim().to_owned();
        // The shelf heading names the section; cards don't repeat it.
        let mut item = m.clone();
        item.section.clear();
        match shelves.iter_mut().find(|s| s.title == title) {
            Some(s) => s.items.push(item),
            None => shelves.push(Shelf {
                title,
                items: vec![item],
            }),
        }
    }
    if shelves.iter().filter(|s| !s.title.is_empty()).count() < 2 {
        return None;
    }
    for s in &mut shelves {
        if s.title.is_empty() {
            s.title = "More for you".into();
        }
    }
    // Music opens on what you already play: "Listen again" (YouTube Music builds it from your
    // history, so it only exists once there is some) leads, then Quick picks and the rest.
    if route.tab == Tab::Music
        && let Some(i) = shelves
            .iter()
            .position(|s| s.title.eq_ignore_ascii_case("listen again"))
    {
        let s = shelves.remove(i);
        shelves.insert(0, s);
    }
    Some(shelves)
}

/// A music search's "All" results grouped as music apps group them: the top artist, then
/// songs, albums, artists, playlists and videos, each under its heading.
fn search_groups(items: &[Media]) -> Option<Vec<Shelf>> {
    let order = |k: MediaKind| match k {
        MediaKind::Artist | MediaKind::Channel => 0,
        MediaKind::Song => 1,
        MediaKind::Album => 2,
        MediaKind::Playlist => 4,
        MediaKind::Video | MediaKind::Station => 5,
    };
    let mut sorted: Vec<&Media> = items.iter().collect();
    sorted.sort_by_key(|m| order(m.kind));
    let mut shelves: Vec<Shelf> = Vec::new();
    for m in sorted {
        let title = match m.kind {
            MediaKind::Artist | MediaKind::Channel if shelves.is_empty() => "Top result",
            MediaKind::Artist | MediaKind::Channel => "Artists",
            MediaKind::Song => "Songs",
            MediaKind::Album => "Albums",
            MediaKind::Playlist => "Playlists",
            _ => "Videos",
        };
        let mut m = m.clone();
        m.section.clear();
        match shelves.last_mut().filter(|s| s.title == title) {
            Some(s) => s.items.push(m),
            None => shelves.push(Shelf {
                title: title.into(),
                items: vec![m],
            }),
        }
    }
    (shelves.len() >= 2).then_some(shelves)
}

/// The key under which a page remembers its opened shelf.
pub fn open_key(route: &FeedRoute) -> String {
    format!("shelf-open:{}", route.key())
}

/// Where each sideways strip is scrolled to and whether it overflows either way, so its ‹ ›
/// arrows can page it and fade out at the ends. Every strip in the app keeps its pager here.
#[derive(Default)]
pub struct Offsets(RefCell<HashMap<String, Pager>>);

/// One strip's scroll state, published as live values: the arrows read them without the view
/// re-running as the strip scrolls.
#[derive(Clone)]
pub struct Pager {
    pub offset: Live<f32>,
    pub viewport: Live<f32>,
    /// 1 while there is content before the visible part (the ‹ arrow shows), else 0.
    pub back: Live<f32>,
    /// 1 while there is content after the visible part (the › arrow shows), else 0.
    pub fwd: Live<f32>,
}

impl Pager {
    fn new() -> Self {
        Self {
            offset: Live::new(0.0),
            viewport: Live::new(0.0),
            back: Live::new(0.0),
            fwd: Live::new(0.0),
        }
    }

    /// The strip's scroll handler: keeps the offset and both ends' arrows current.
    pub fn track(&self) -> impl Fn(ScrollPos) + 'static {
        let p = self.clone();
        move |at: ScrollPos| {
            let (x, max) = (at.offset[0], at.max[0]);
            p.offset.set(x);
            p.viewport.set(at.viewport[0]);
            p.back.set(if x > 1.0 { 1.0 } else { 0.0 });
            p.fwd.set(if max - x > 1.0 { 1.0 } else { 0.0 });
        }
    }
}

impl Offsets {
    pub fn pager(&self, key: &str) -> Pager {
        self.0
            .borrow_mut()
            .entry(key.to_owned())
            .or_insert_with(Pager::new)
            .clone()
    }
}

/// A shelf's heading: title, then Play all, Show all and the ‹ › arrows as icons.
fn heading(app: &App, route: &FeedRoute, shelf: &Shelf, scroll_key: &str, step: f32) -> El {
    let t = &app.theme;
    let mut r = row()
        .key(format!("shelf-head-{}", shelf.title))
        .w_full()
        .px(sz::PAGE_PAD)
        .h(40.0)
        .gap(6.0)
        .center_y()
        .child(
            text(&shelf.title)
                .font(ty::SHELF)
                .color(t.text)
                .truncate()
                .shrink(),
        )
        .child(spacer());
    if shelf.playable() {
        let (items, tab, req) = (shelf.items.clone(), route.tab, route.request.clone());
        r = r.child(
            widgets::icon_button(t, &ic::PLAY, "Play all", 34.0)
                .key(format!("shelf-play-{}", shelf.title))
                .on_press(move |s: &mut App| {
                    crate::player::actions::play_all(s, tab, req.clone(), &items, false)
                }),
        );
    }
    if !shelf.songs() && shelf.items.len() > 2 {
        let (k, title, owner) = (open_key(route), shelf.title.clone(), route.clone());
        r = r.child(
            widgets::icon_button(t, &ic::GRID, "Show all", 34.0)
                .key(format!("shelf-all-{}", shelf.title))
                .on_press(move |s: &mut App| {
                    s.scratch.insert(k.clone(), title.clone());
                    // A shelf borrowed from another catalog (Home's hub) opens on its own
                    // page; elsewhere the grid replaces the shelves in place.
                    let here = matches!(&s.route, crate::app::Route::Feed(f) if f.key() == owner.key());
                    if !here {
                        s.go(crate::app::Route::Feed(owner.clone()));
                    }
                }),
        );
    }
    let pager = app.shelf_offsets.pager(scroll_key);
    for dir in [-1.0f32, 1.0] {
        r = r.child(widgets::pager_arrow(
            app,
            scroll_key,
            &pager,
            dir,
            Some(step),
            false,
        ));
    }
    r
}

/// One shelf as a page row: heading and a sideways-scrolling strip.
pub fn shelf_row(app: &App, route: &FeedRoute, shelf: &Shelf, index: usize, width: f32) -> El {
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let scroll_key = format!("shelf-{index}");
    let siblings = Rc::new(shelf.items.clone());
    let (strip, step) = if shelf.songs() {
        quick_picks(app, route, shelf, &siblings, inner)
    } else {
        carousel(app, route, shelf, index, &siblings, inner)
    };
    let pager = app.shelf_offsets.pager(&scroll_key);
    col()
        .w_full()
        .pb(30.0)
        .gap(14.0)
        .child(heading(app, route, shelf, &scroll_key, step))
        // One edge rule for every carousel: the strip clips at the content edge (the same
        // gutter as headings, the hero and the grid). The arrows page it; nothing peeks past.
        .child(
            el().w_full().px(sz::PAGE_PAD).child(
                el().key(scroll_key)
                    .w_full()
                    .scroll_x()
                    .on_scroll_offset(pager.track())
                    .child(strip),
            ),
        )
}

/// Card width for a carousel: the same tile as the page grid (the shared rule in
/// [`widgets::grid_cols`]), so a shelf's cards line up with the grid under "Show all" and with
/// every other grid in the app. Music shelves are square; video shelves keep 16:9.
fn card_width(tab: Tab, items: &[Media], inner: f32) -> f32 {
    let square = items.iter().any(|m| {
        matches!(
            m.kind,
            MediaKind::Album | MediaKind::Artist | MediaKind::Station | MediaKind::Song
        )
    }) || tab == Tab::Music;
    let aspect = if square {
        widgets::Aspect::Square
    } else {
        widgets::Aspect::Wide
    };
    widgets::grid_cols(inner, aspect).1
}

fn carousel(
    app: &App,
    route: &FeedRoute,
    shelf: &Shelf,
    index: usize,
    siblings: &Rc<Vec<Media>>,
    inner: f32,
) -> (El, f32) {
    let w = card_width(route.tab, &shelf.items, inner);
    let mut strip = row().gap(GAP).items_start();
    for (i, m) in shelf.items.iter().enumerate() {
        let cx = CardCtx {
            key: format!("shelf-{index}-card-{i}"),
            width: w,
            tab: route.tab,
            siblings: siblings.clone(),
        };
        strip = strip.child(widgets::media_card(app, m, &cx));
    }
    let per_page = ((inner + GAP) / (w + GAP)).floor().max(1.0);
    (strip, per_page * (w + GAP))
}

fn quick_picks(
    app: &App,
    route: &FeedRoute,
    shelf: &Shelf,
    siblings: &Rc<Vec<Media>>,
    inner: f32,
) -> (El, f32) {
    let cols_visible = if inner >= 1100.0 {
        3.0
    } else if inner >= 700.0 {
        2.0
    } else {
        1.0
    };
    let col_w = ((inner - 24.0 * (cols_visible - 1.0)) / cols_visible).floor();
    let mut strip = row().gap(24.0).items_start();
    for (c, chunk) in shelf.items.chunks(PICK_ROWS).enumerate() {
        let mut column = col().w(col_w).gap(2.0);
        for (r, m) in chunk.iter().enumerate() {
            let i = c * PICK_ROWS + r;
            let (media, tab, sib) = (m.clone(), route.tab, siblings.clone());
            column = column.child(
                widgets::pick_row(
                    app,
                    m,
                    &format!("pick-{i}-{}", crate::ui::browse::short_hash(&m.url)),
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| {
                    crate::player::actions::open_item(s, tab, &media, &sib)
                }),
            );
        }
        strip = strip.child(column);
    }
    (strip, cols_visible * (col_w + 24.0))
}

/// A loading shelf shaped like the one that will replace it: a heading bar, then either a
/// Quick picks grid of rows (`songs`) or a carousel of square cards, so the page doesn't jump
/// when the feed arrives.
pub fn skeleton_shelf(app: &App, index: usize, width: f32, songs: bool) -> El {
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let head = row()
        .w_full()
        .px(sz::PAGE_PAD)
        .h(40.0)
        .center_y()
        .child(widgets::shimmer_block(
            t,
            160.0 + 40.0 * (index % 2) as f32,
            18.0,
            9.0,
        ))
        .child(spacer())
        .child(widgets::shimmer_block(t, 34.0, 34.0, 17.0))
        .child(el().w(6.0))
        .child(widgets::shimmer_block(t, 34.0, 34.0, 17.0));
    let strip = if songs {
        let cols = if inner >= 1100.0 {
            3.0
        } else if inner >= 700.0 {
            2.0
        } else {
            1.0
        };
        let col_w = ((inner - 24.0 * (cols - 1.0)) / cols).floor();
        let mut r = row().gap(24.0).items_start();
        for c in 0..cols as usize {
            let mut column = col().w(col_w).gap(2.0);
            for k in 0..PICK_ROWS {
                let w1 = 120.0 + ((c * 7 + k * 3) % 5) as f32 * 22.0;
                column = column.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .gap(14.0)
                        .center_y()
                        .child(widgets::shimmer_block(t, 52.0, 52.0, sz::R_SM))
                        .child(
                            col()
                                .gap(8.0)
                                .grow(1.0)
                                .child(widgets::shimmer_block(t, w1, 12.0, 6.0))
                                .child(widgets::shimmer_block(t, w1 * 0.6, 10.0, 5.0)),
                        )
                        .child(widgets::shimmer_block(t, 30.0, 10.0, 5.0)),
                );
            }
            r = r.child(column);
        }
        r
    } else {
        let w = card_width(Tab::Music, &[], inner);
        let n = ((inner + GAP) / (w + GAP)).floor().max(1.0) as usize;
        row()
            .gap(GAP)
            .items_start()
            .children((0..n).map(|i| widgets::skeleton_card(t, w, index * 8 + i, true)))
    };
    col()
        .w_full()
        .pb(30.0)
        .gap(14.0)
        .child(head)
        .child(widgets::clip_strip(
            format!("shelf-skeleton-{index}"),
            strip,
        ))
}

/// The opened shelf's heading, with a way back to all shelves.
pub fn open_heading(app: &App, route: &FeedRoute, title: &str) -> El {
    let t = &app.theme;
    let k = open_key(route);
    row()
        .w_full()
        .px(sz::PAGE_PAD)
        .pb(16.0)
        .gap(10.0)
        .center_y()
        .child(
            widgets::icon_button(t, &ic::BACK, "All shelves", 36.0)
                .key("shelf-close")
                .on_press(move |s: &mut App| {
                    s.scratch.remove(&k);
                }),
        )
        .child(text(title).font(ty::SHELF).color(t.text).truncate())
        .fill(Color::TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(section: &str, kind: MediaKind, n: usize) -> Media {
        Media {
            kind,
            url: format!("https://x/{section}/{n}"),
            section: section.into(),
            ..Default::default()
        }
    }

    #[test]
    fn two_named_sections_make_shelves_and_searches_stay_a_grid() {
        let items = vec![
            m("Quick picks", MediaKind::Song, 1),
            m("Quick picks", MediaKind::Song, 2),
            m("Listen again", MediaKind::Album, 3),
            m("", MediaKind::Album, 4),
        ];
        let home = FeedRoute::root(Tab::Music);
        let shelves = group(&home, &items).expect("shelves");
        // Music leads with "Listen again"; the rest keep the feed's order.
        assert_eq!(
            shelves.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
            ["Listen again", "Quick picks", "More for you"]
        );
        assert!(!shelves[0].songs() && shelves[1].songs());
        // Home keeps the provider's order.
        let home_tab = group(&FeedRoute::root(Tab::Home), &items).expect("shelves");
        assert_eq!(home_tab[0].title, "Quick picks");
        // Video searches stay a grid (music searches group by kind; see below).
        let search = FeedRoute {
            tab: Tab::Home,
            request: BrowseRequest::Search("x".into()),
            title: "x".into(),
        };
        assert!(group(&search, &items).is_none());
        assert!(
            group(&home, &items[..2]).is_none(),
            "one section stays a grid"
        );
        assert!(group(&FeedRoute::root(Tab::Radio), &items).is_none());
    }

    #[test]
    fn music_search_groups_by_kind_with_a_top_result() {
        let items = vec![
            m("", MediaKind::Song, 1),
            m("", MediaKind::Artist, 2),
            m("", MediaKind::Album, 3),
            m("", MediaKind::Song, 4),
            m("", MediaKind::Artist, 5),
        ];
        let route = FeedRoute {
            tab: Tab::Music,
            request: BrowseRequest::Search("x".into()),
            title: "x".into(),
        };
        let shelves = group(&route, &items).expect("groups");
        let titles: Vec<&str> = shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Top result", "Artists", "Songs", "Albums"]);
        assert_eq!(shelves[2].items.len(), 2);
    }

    #[test]
    fn carousel_cards_are_the_grid_tile() {
        let inner = 1100.0;
        let w = card_width(Tab::Music, &[m("a", MediaKind::Album, 1)], inner);
        assert_eq!(w, widgets::grid_cols(inner, widgets::Aspect::Square).1);
        // A page of cards fills the row exactly, so the arrows page by whole cards.
        let n = (inner + GAP) / (w + GAP);
        assert!((n - n.round()).abs() < 0.01, "{n}");
        let v = card_width(Tab::Home, &[m("v", MediaKind::Video, 1)], inner);
        assert_eq!(v, widgets::grid_cols(inner, widgets::Aspect::Wide).1);
    }
}
