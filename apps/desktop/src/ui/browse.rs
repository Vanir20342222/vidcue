//! Feed pages: Home, Music, Radio, searches, channels, playlists and albums.
//!
//! The page is one virtual list: row 0 is the hero (or collection header) with chips; then the
//! grid, one row of cards per list row so only visible rows exist; then a footer that loads the
//! next page as it scrolls into view.

use std::rc::Rc;

use rune::{Color, Cx, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, spacer, text};
use vidcue_core::{BrowseRequest, Media, MediaKind};

use crate::app::{App, FeedRoute, Route, Tab};
use crate::feed::{self, FeedState};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::theme::{sz, ty};
use crate::ui::shelves;
use crate::ui::widgets::{self, CardCtx, Kind, button, chip};

const GAP: f32 = widgets::GRID_GAP;

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Grid { cols: usize, card_w: f32 },
    List,
}

/// `square_hint` shapes the loading grid before any items arrive (music and radio).
fn layout_for(items: &[Media], width: f32, dense: bool, square_hint: bool) -> Layout {
    let songs = items.iter().filter(|m| m.kind == MediaKind::Song).count();
    if !items.is_empty() && songs * 2 > items.len() {
        return Layout::List;
    }
    let square = items
        .iter()
        .filter(|m| {
            matches!(
                m.kind,
                MediaKind::Album | MediaKind::Artist | MediaKind::Station
            )
        })
        .count()
        * 2
        > items.len().max(1)
        || (items.is_empty() && square_hint);
    let inner = width - sz::PAGE_PAD * 2.0;
    let (cols, card_w) = match (square, dense) {
        (true, _) => widgets::grid_cols(inner, widgets::Aspect::Square),
        (false, false) => widgets::grid_cols(inner, widgets::Aspect::Wide),
        // Dense cards narrow video tiles; the same fill rule keeps the right edge flush.
        (false, true) => widgets::grid_fit(inner, 220.0),
    };
    Layout::Grid { cols, card_w }
}

fn rows_for(layout: Layout, n: usize) -> usize {
    match layout {
        Layout::Grid { cols, .. } => n.div_ceil(cols),
        Layout::List => n,
    }
}

pub fn view(app: &App, cx: &mut Cx<App>, route: &FeedRoute) -> El {
    let width = cx
        .layout_size("feed-scroll")
        .map(|s| s[0])
        .unwrap_or(1180.0);
    let empty = FeedState::default();
    let state = app.feeds.get(route).unwrap_or(&empty);
    let page_w = cx.layout_size("feed-page").map(|s| s[0]).unwrap_or(width);
    let split = collection_split(route, state, page_w);
    let square_hint = route.tab != Tab::Home;
    // Provider sections become shelves; "Show all" opens one shelf as a grid.
    let grouped = shelves::group(route, &state.items);
    let open = grouped.as_ref().and_then(|list| {
        let title = app.scratch.get(&shelves::open_key(route))?;
        list.iter().find(|s| &s.title == title).cloned()
    });
    let genre = radio_genre(app, route);
    let items: Rc<Vec<Media>> = Rc::new(match &open {
        Some(shelf) => shelf.items.clone(),
        None => match &genre {
            Some(g) => state
                .items
                .iter()
                .filter(|m| station_genre(m).as_deref() == Some(g.as_str()))
                .cloned()
                .collect(),
            // Home's feed skips what the Continue-watching row above it already offers.
            None if route.tab == Tab::Home && is_front(route) => {
                let shown: std::collections::HashSet<String> = continue_items(app)
                    .into_iter()
                    .map(|(m, _)| m.url)
                    .collect();
                state
                    .items
                    .iter()
                    .filter(|m| !shown.contains(&m.url))
                    .cloned()
                    .collect()
            }
            // Radio's grid leaves out the stations already in "Your stations" above it, so
            // each saved station shows once.
            None if route.tab == Tab::Radio && is_front(route) => {
                let saved: std::collections::HashSet<String> = app
                    .feeds
                    .get(&favorites_route())
                    .map(|f| f.items.iter().map(|m| m.url.clone()).collect())
                    .unwrap_or_default();
                state
                    .items
                    .iter()
                    .filter(|m| !saved.contains(&m.url))
                    .cloned()
                    .collect()
            }
            // Video results lead with the strongest match: a channel only tops the list
            // when it is the one the query names.
            None if crate::ui::search_view::is_video_search(route) => {
                crate::ui::search_view::order_results(
                    &crate::ui::search_view::query_of(route).unwrap_or_default(),
                    &state.items,
                )
            }
            None => state.items.clone(),
        },
    });
    let video_search = crate::ui::search_view::is_video_search(route);
    let layout = if video_search && !items.is_empty() {
        // YouTube lists search results: big thumbnail, then the words beside it.
        Layout::List
    } else {
        layout_for(&items, width, app.prefs.grid_dense, square_hint)
    };
    let loading_first =
        state.items.is_empty() && (state.loading || !state.loaded()) && state.error.is_none();
    let shelf_skeleton = route.tab == Tab::Music
        && route.request == FeedRoute::root(Tab::Music).request
        && open.is_none();
    // Rows before the grid: the opened shelf's heading.
    let lead = usize::from(open.is_some());
    let shelf_rows = grouped.filter(|_| open.is_none()).map(Rc::new);
    // Home is the hub for every catalog: after the first two rows of the feed, a shelf from
    // Music and one of your saved stations (each only once it has loaded and has items).
    let hub: Rc<Vec<(FeedRoute, shelves::Shelf)>> = Rc::new(
        if route.tab == Tab::Home
            && is_front(route)
            && open.is_none()
            && shelf_rows.is_none()
            && !loading_first
            && matches!(layout, Layout::Grid { .. })
        {
            hub_shelves(app)
        } else {
            Vec::new()
        },
    );
    let hub_at = rows_for(layout, items.len()).min(HUB_AFTER);
    let body_rows = if loading_first {
        3
    } else if let Some(list) = &shelf_rows {
        list.len()
    } else {
        lead + rows_for(layout, items.len()) + hub.len()
    };
    let total = body_rows + 2;
    let key = route.key();
    let r = route.clone();
    let r2 = route.clone();
    let est = if shelf_rows.is_some() {
        320.0
    } else {
        match layout {
            Layout::Grid { card_w, .. } => card_w * 9.0 / 16.0 + 96.0,
            Layout::List if video_search => 152.0,
            Layout::List => 60.0,
        }
    };
    // The resume row lives in the header row; re-run the rows when its contents change.
    let resume_sig = if route.tab == Tab::Home && is_front(route) {
        let hub_sig = hub.iter().fold(0u64, |h, (r, shelf)| {
            h.rotate_left(5) ^ short_hash(&r.key()) ^ shelf.items.len() as u64
        });
        continue_items(app).iter().fold(hub_sig, |h, (m, ms)| {
            h.rotate_left(7) ^ short_hash(&m.url) ^ (ms / 10_000)
        })
    } else {
        0
    };
    let open_title = open.as_ref().map(|s| s.title.clone());
    let version_open = open_title.clone().unwrap_or_default();
    let rows = col()
        .key("feed-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            total,
            est,
            move |_s: &App, i| std::borrow::Cow::Owned(format!("row-{i}")),
            move |s: &App, i| {
                let empty = FeedState::default();
                let state = s.feeds.get(&r).unwrap_or(&empty);
                if i == 0 {
                    header(s, &r, state, width, split)
                } else if i == total - 1 {
                    footer(s, &r, state)
                } else if loading_first && shelf_skeleton {
                    // The skeleton takes the order the page will arrive in: YouTube Music only
                    // has "Listen again" (a carousel, which leads) once you have played music,
                    // then Quick picks; on a first start Quick picks lead.
                    let listen_again = s.library.history.iter().any(|m| m.kind == MediaKind::Song);
                    let picks_row = if listen_again { 2 } else { 1 };
                    shelves::skeleton_shelf(s, i - 1, width, i == picks_row)
                } else if loading_first {
                    skeleton_row(s, layout, i - 1, square_hint)
                } else if let Some(list) = &shelf_rows {
                    crate::ui::profile::special_shelf(s, &r, list, i - 1, width)
                        .or_else(|| {
                            list.get(i - 1)
                                .map(|shelf| shelves::shelf_row(s, &r, shelf, i - 1, width))
                        })
                        .unwrap_or_else(el)
                } else if lead == 1 && i == 1 {
                    shelves::open_heading(s, &r, open_title.as_deref().unwrap_or_default())
                } else {
                    let j = i - 1 - lead;
                    if (hub_at..hub_at + hub.len()).contains(&j) {
                        let (owner, shelf) = &hub[j - hub_at];
                        shelves::shelf_row(s, owner, shelf, HUB_SHELF + (j - hub_at), width)
                    } else {
                        let j = if j >= hub_at + hub.len() { j - hub.len() } else { j };
                        body_row(s, &r, layout, j, &items, width)
                    }
                }
            },
        )
        .virtual_rows_version((
            key.as_str(),
            state.items.len(),
            state.generation,
            layout == Layout::List,
            body_rows,
            version_open,
            genre.unwrap_or_default(),
            resume_sig,
            split,
        ));
    let scroll = col()
        .key("feed-scroll")
        .w_full()
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
        .scroll_anchor()
        .on_at_bottom(move |s: &mut App, at: bool| {
            if at {
                feed::more(s, &r2);
            }
        })
        .child(rows);
    // The window places the one capsule scrim over every page (`ui::view`).
    if split {
        let t = &app.theme;
        let wash = state
            .items
            .first()
            .and_then(|m| {
                let size = if route.tab == Tab::Music || m.kind == MediaKind::Song {
                    Size::SQUARE
                } else {
                    Size::CARD
                };
                app.images.swatch(&thumb_url(m, size))
            })
            .map_or_else(el, |sw| widgets::wash(t, sw, 0.0, 0.0));
        return el().key("feed-page").w_full().h_full().child(wash).child(
            row()
                .w_full()
                .h_full()
                .child(collection_side(app, route, state))
                .child(el().grow(1.0).min_w(0.0).h_full().child(scroll)),
        );
    }
    el().key("feed-page").w_full().h_full().child(scroll)
}

fn skeleton_row(app: &App, layout: Layout, i: usize, square: bool) -> El {
    let t = &app.theme;
    match layout {
        Layout::Grid { cols, card_w } => {
            row().w_full().px(sz::PAGE_PAD).pb(28.0).gap(GAP).children(
                (0..cols).map(|c| widgets::skeleton_card(t, card_w, i * cols + c, square)),
            )
        }
        Layout::List => row()
            .w_full()
            .px(sz::PAGE_PAD)
            .py(8.0)
            .gap(14.0)
            .child(el().size(52.0, 52.0).radius(sz::R_SM).fill(t.raised))
            .child(
                col()
                    .gap(8.0)
                    .child(el().w(320.0).h(12.0).radius(6.0).fill(t.raised))
                    .child(el().w(180.0).h(10.0).radius(5.0).fill(t.surface)),
            )
            .cycle(widgets::PULSE),
    }
}

fn body_row(
    app: &App,
    route: &FeedRoute,
    layout: Layout,
    i: usize,
    siblings: &Rc<Vec<Media>>,
    width: f32,
) -> El {
    let items: &[Media] = siblings;
    match layout {
        Layout::Grid { cols, card_w } => {
            let start = i * cols;
            let end = (start + cols).min(items.len());
            let mut r = row()
                .w_full()
                .px(sz::PAGE_PAD)
                .pb(30.0)
                .gap(GAP)
                .items_start();
            for (n, m) in items[start.min(end)..end].iter().enumerate() {
                let cx = CardCtx {
                    key: format!("card-{}-{}", start + n, short_hash(&m.url)),
                    width: card_w,
                    tab: route.tab,
                    siblings: siblings.clone(),
                };
                r = r.child(widgets::media_card(app, m, &cx));
            }
            r
        }
        Layout::List => {
            let Some(m) = items.get(i) else {
                return el();
            };
            if crate::ui::search_view::is_video_search(route) {
                return crate::ui::search_view::result_row(app, route, m, i, siblings, width);
            }
            let media = m.clone();
            let tab = route.tab;
            let sib = siblings.clone();
            let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
            let cols = widgets::track_cols_for(inner, widgets::any_plays(items));
            el().w_full().px(sz::PAGE_PAD - 10.0).child(
                widgets::track_row_in(app, m, i, &format!("row-{i}-{}", short_hash(&m.url)), cols)
                    .on_press(move |s: &mut App| {
                        crate::player::actions::open_item(s, tab, &media, &sib)
                    })
                    .cursor(rune::Cursor::Pointer),
            )
        }
    }
}

pub fn short_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish() & 0xffff_ffff
}

/// Height of the paging footer's one slot: every state is centred in it, so the page never
/// jumps as it goes from loading to more to done.
pub const FOOTER_SLOT: f32 = 44.0;

/// The foot of a feed: one slot showing exactly one [`feed::Footer`] state. The slot lands
/// state changes at once (`instant_changes`), so an outgoing label never fades out on top of
/// the incoming one.
pub(crate) fn footer(app: &App, route: &FeedRoute, state: &FeedState) -> El {
    let t = &app.theme;
    let r = route.clone();
    let shown = match state.footer() {
        // "Caught up" ends feeds that page (Home, search, subscriptions); a fixed catalog
        // (stations, an album, an artist) simply ends.
        feed::Footer::CaughtUp if !endless(route) => feed::Footer::Hidden,
        f => f,
    };
    let slot = match shown {
        feed::Footer::Hidden => el(),
        feed::Footer::LoadingMore => row()
            .gap(10.0)
            .center_y()
            .cycle(widgets::PULSE)
            .child(el().size(8.0, 8.0).radius(4.0).fill(t.accent))
            .child(text("Loading more").font(ty::SMALL).color(t.muted)),
        feed::Footer::More => button(t, "Load more", None, Kind::Secondary)
            .on_press(move |s: &mut App| feed::more(s, &r)),
        feed::Footer::Failed => {
            let detail = state.more_error.clone().unwrap_or_default();
            row()
                .gap(12.0)
                .center_y()
                .child(
                    text("Couldn't load more")
                        .font(ty::SMALL)
                        .color(t.muted)
                        .help(detail),
                )
                .child(
                    button(t, "Retry", Some(&ic::REFRESH), Kind::Secondary)
                        .on_press(move |s: &mut App| feed::more(s, &r)),
                )
        }
        feed::Footer::CaughtUp => row()
            .gap(8.0)
            .center_y()
            .child(icon(&ic::CHECK, 14.0).color(t.faint))
            .child(text("You're all caught up").font(ty::SMALL).color(t.faint)),
    };
    let slot = slot.key(format!("feed-footer-{shown:?}"));
    col()
        .key("feed-footer")
        .w_full()
        .pt(28.0)
        .pb(widgets::dock_inset(app))
        .items_center()
        .instant_changes()
        .child(
            el().key("feed-footer-slot")
                .h(FOOTER_SLOT)
                .center()
                .child(slot),
        )
        .on_visible(move |s: &mut App, visible: bool, _tx: &mut Tx| {
            if !visible {
                return;
            }
            let Some(route) = route_clone(&s.route) else {
                return;
            };
            // A failed page waits for Retry instead of asking again on every scroll.
            if s.feeds
                .pages
                .get(&route.key())
                .is_some_and(|p| p.footer() == feed::Footer::More)
            {
                feed::more(s, &route);
            }
        })
}

/// Feeds that keep paging as you scroll, where reaching the end is news worth a line.
fn endless(route: &FeedRoute) -> bool {
    matches!(
        route.request,
        BrowseRequest::Home
            | BrowseRequest::Subscriptions
            | BrowseRequest::Search(_)
            | BrowseRequest::MusicSearch { .. }
            | BrowseRequest::RadioSearch(_)
            | BrowseRequest::RadioTag(_)
            | BrowseRequest::RadioCountry(_)
            | BrowseRequest::Related(_)
            | BrowseRequest::Continue(_)
            | BrowseRequest::History
            | BrowseRequest::Liked
            | BrowseRequest::WatchLater
    )
}

fn route_clone(r: &Route) -> Option<FeedRoute> {
    if let Route::Feed(f) = r {
        Some(f.clone())
    } else {
        None
    }
}

fn header(app: &App, route: &FeedRoute, state: &FeedState, width: f32, split: bool) -> El {
    let t = &app.theme;
    let root = feed::is_chip(route);
    let mut h = col()
        .w_full()
        .pt(sz::TOPBAR + if root { 4.0 } else { 20.0 })
        .gap(18.0)
        .pb(22.0);
    let collection = matches!(
        route.request,
        BrowseRequest::Collection(_) | BrowseRequest::CliampTracks(_)
    );
    if root {
        // The sidebar names the page; the chips sit right under the search bar, as YouTube's.
        let mut chip_row = chips(app, route);
        if route.tab == Tab::Home && is_front(route) {
            chip_row = chip_row.on_visible(|s: &mut App, visible: bool, _tx: &mut Tx| {
                if visible {
                    refresh_resume(s);
                    // The hub shelves load behind Home and slot in when they arrive.
                    feed::ensure(s, &FeedRoute::root(Tab::Music), false);
                    feed::ensure(s, &favorites_route(), false);
                }
            });
        }
        h = h.child(chip_row);
        // The first thing on the page is where you left off: the videos you were watching on
        // Home, the stations you saved on Radio (with genre filters under them).
        if let Some(shelf) = lead_shelf(app, route) {
            h = h.child(if route.tab == Tab::Radio {
                saved_strip(app, route, &shelf.items, width)
            } else {
                shelves::shelf_row(app, route, &shelf, 98, width)
            });
        }
        // Radio's grid gets its own heading under "Your stations", naming the genre picked.
        if route.tab == Tab::Radio && is_front(route) && !state.items.is_empty() {
            let title = match radio_genre(app, route) {
                Some(g) => format!("{} stations", capitalise(&g)),
                None => "All stations".to_owned(),
            };
            h = h.child(
                row()
                    .key("radio-grid-heading")
                    .w_full()
                    .px(sz::PAGE_PAD)
                    .h(32.0)
                    .center_y()
                    .child(text(title).font(ty::SHELF).color(t.text)),
            );
        }
        if route.tab == Tab::Home && is_front(route) {
            let resume = continue_items(app);
            if !resume.is_empty() {
                h = h.child(resume_row(app, &resume, width));
            }
            // The feed under it gets its own heading, so it never reads as a second
            // Continue-watching row.
            if !resume.is_empty() && !state.items.is_empty() {
                h = h.child(
                    row()
                        .w_full()
                        .px(sz::PAGE_PAD)
                        .h(32.0)
                        .center_y()
                        .child(text("Recommended").font(ty::SHELF).color(t.text)),
                );
            }
        }
        // The Vidcue server's recommendations, when switched on (Android's "For you" shelf).
        if route.request == BrowseRequest::Home
            && route.tab == Tab::Home
            && !app.sync.recs.is_empty()
        {
            let shelf = shelves::Shelf {
                title: "For you".into(),
                items: app.sync.recs.clone(),
            };
            h = h.child(shelves::shelf_row(app, route, &shelf, 99, width));
        }
    } else if crate::ui::profile::channel_of(route).is_some() {
        h = h.child(crate::ui::profile::header(app, route, state, width));
    } else if collection {
        // Split pages keep the details in their own column beside the tracks.
        if !split {
            h = h.child(collection_header(app, route, state, width));
        }
        // Column labels over a track list, as music apps head an album's songs.
        if layout_for(&state.items, width, false, false) == Layout::List && state.error.is_none() {
            h = h.child(el().w_full().px(sz::PAGE_PAD - 10.0).pt(6.0).child(
                widgets::track_header_for(
                    app,
                    (width - sz::PAGE_PAD * 2.0).max(320.0),
                    &state.items,
                ),
            ));
        }
    } else {
        let title = if state.title.is_empty()
            || feed::search_query(&route.request).is_some()
            || matches!(route.request, BrowseRequest::RadioSearch(_))
        {
            route.title.clone()
        } else {
            state.title.clone()
        };
        let sub = None;
        h = h.child(
            el().px(sz::PAGE_PAD)
                .child(widgets::page_title(t, &title, sub)),
        );
        let filters = feed::search_filters(route.tab, &route.request);
        if !filters.is_empty() {
            let mut r = row()
                .key("search-filters")
                .w_full()
                .px(sz::PAGE_PAD)
                .gap(8.0)
                .role("tablist")
                .focus_group();
            for (label, req, on) in filters {
                let (tab, title) = (route.tab, route.title.clone());
                r = r.child(chip(t, label, on).key(format!("filter-{label}")).on_press(
                    move |s: &mut App| {
                        // Filters swap the results in place, as the feed chips do.
                        s.route = Route::Feed(FeedRoute {
                            tab,
                            request: req.clone(),
                            title: title.clone(),
                        });
                        if let Route::Feed(f) = s.route.clone() {
                            crate::feed::ensure(s, &f, false);
                        }
                    },
                ));
            }
            h = h.child(r);
        }
    }
    if !state.categories.is_empty() {
        let mut cats = row().w_full().px(sz::PAGE_PAD).gap(8.0).flex_wrap();
        for c in state.categories.iter().take(24) {
            let req = c.request.clone();
            let title = c.title.clone();
            let tab = route.tab;
            cats = cats.child(
                chip(t, &c.title, false)
                    .on_press(move |s: &mut App| s.open_feed(tab, req.clone(), title.clone())),
            );
        }
        h = h.child(cats);
    }
    if let Some(n) = &state.notice
        && !n.is_empty()
    {
        h = h.child(
            row()
                .mx(sz::PAGE_PAD)
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_MD)
                .fill(t.accent_soft)
                .child(icon(&ic::INFO, 16.0).color(t.accent))
                .child(text(n).font(ty::BODY).color(t.text).shrink().wrap()),
        );
    }
    if let Some(e) = &state.error {
        h = h.child(crate::ui::states::feed_error(app, route, e, width));
    } else if state.loaded()
        && state.items.is_empty()
        && !state.loading
        && let Some(q) = crate::feed::search_query(&route.request)
    {
        h = h.child(crate::ui::states::empty_search(app, route, &q));
    } else if state.loaded() && state.items.is_empty() && !state.loading {
        h = h.child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "Nothing here yet",
            empty_hint(route),
        ));
    }
    if root && let Some(first) = state.items.first() {
        let size = if route.tab == Tab::Home {
            Size::CARD
        } else {
            Size::SQUARE
        };
        if let Some(swatch) = app.images.swatch(&thumb_url(first, size)) {
            return el()
                .w_full()
                .child(widgets::wash(t, swatch, 0.0, 420.0))
                .child(h);
        }
    }
    h
}

fn empty_hint(route: &FeedRoute) -> &'static str {
    match route.request {
        BrowseRequest::Favorites => "Save a station with its ⋮ menu and it will wait for you here.",
        BrowseRequest::SavedMedia { .. } => {
            "Save videos and songs from their ⋮ menu to keep them on this computer."
        }
        BrowseRequest::WatchLater
        | BrowseRequest::Liked
        | BrowseRequest::Subscriptions
        | BrowseRequest::Playlists
        | BrowseRequest::Library => {
            "This list comes from your YouTube account. Sign in from Account to see it."
        }
        _ => "Try another search or come back later.",
    }
}

fn chips(app: &App, route: &FeedRoute) -> El {
    if route.tab == Tab::Radio {
        return radio_chips(app, route);
    }
    let t = &app.theme;
    let mut r = row()
        .key("chips")
        .w_full()
        .px(sz::PAGE_PAD)
        .gap(8.0)
        .role("tablist")
        .focus_group();
    for (label, req) in feed::chips(route.tab) {
        let on = req == route.request;
        let tab = route.tab;
        let title = label.to_owned();
        r = r.child(chip(t, label, on).key(format!("chip-{label}")).on_press(
            move |s: &mut App| {
                let target = Route::Feed(FeedRoute {
                    tab,
                    request: req.clone(),
                    title: title.clone(),
                });
                // Chips swap in place rather than stacking history.
                s.route = target;
                if let Route::Feed(f) = s.route.clone() {
                    crate::feed::ensure(s, &f, false);
                }
            },
        ));
    }
    let refresh_route = route.clone();
    r.child(spacer()).child(
        widgets::icon_button(t, &ic::REFRESH, "Refresh", 34.0)
            .on_press(move |s: &mut App| crate::feed::ensure(s, &refresh_route, true)),
    )
}

/// The shelf that leads a tab's front page, above its feed: "Continue watching" on Home (the
/// videos last played, newest first) and "Saved stations" on Radio. `None` when there is
/// nothing to continue, so a first start opens straight onto the feed.
fn lead_shelf(app: &App, route: &FeedRoute) -> Option<shelves::Shelf> {
    if !is_front(route) {
        return None;
    }
    let items: Vec<Media> = match route.tab {
        // Home's lead is the resume row (`resume_row`), not a plain shelf.
        Tab::Home => Vec::new(),
        Tab::Radio if radio_genre(app, route).is_none() => app
            .feeds
            .get(&favorites_route())
            .map(|f| f.items.clone())
            .unwrap_or_default(),
        Tab::Radio => Vec::new(),
        Tab::Music => Vec::new(),
    };
    if items.is_empty() {
        return None;
    }
    Some(shelves::Shelf {
        title: match route.tab {
            Tab::Radio => "Saved stations",
            _ => "Continue watching",
        }
        .into(),
        items,
    })
}

const RESUME_PREFIX: &str = "resume:";
/// The history head the resume positions were last read for; a new play moves it.
const RESUME_HEAD: &str = "resume-head";

/// Recently watched videos that can carry a resume point: ordinary (not live) videos with a
/// known length, newest first.
fn resume_candidates(app: &App) -> impl Iterator<Item = &Media> {
    app.library
        .history
        .iter()
        .filter(|m| {
            m.kind == MediaKind::Video && !m.live && !m.url.is_empty() && m.duration.is_some()
        })
        .take(16)
}

/// "Continue watching": the videos stopped part-way, with where they stopped (ms). A video
/// barely started (under 5 s) or within 15 s of its end is not unfinished.
pub fn continue_items(app: &App) -> Vec<(Media, u64)> {
    resume_candidates(app)
        .filter_map(|m| {
            let ms: u64 = app
                .scratch
                .get(&format!("{RESUME_PREFIX}{}", m.url))?
                .parse()
                .ok()?;
            let total = m.duration? * 1000;
            (ms >= 5_000 && ms + 15_000 < total).then(|| (m.clone(), ms))
        })
        .take(12)
        .collect()
}

/// Reads the engine's resume points for the recent videos: the ones not read yet, every one
/// when something new was played since (the history head moved), and the playing video.
fn refresh_resume(app: &mut App) {
    let head = app.library.history.first().map(|m| m.url.clone());
    let moved = head.is_some() && app.scratch.get(RESUME_HEAD) != head.as_ref();
    let playing = app.player.now.as_ref().map(|n| n.media.url.clone());
    let urls: Vec<String> = resume_candidates(app)
        .filter(|m| {
            moved
                || playing.as_deref() == Some(m.url.as_str())
                || !app
                    .scratch
                    .contains_key(&format!("{RESUME_PREFIX}{}", m.url))
        })
        .map(|m| m.url.clone())
        .collect();
    if let Some(h) = head {
        app.scratch.insert(RESUME_HEAD.into(), h);
    }
    for url in urls {
        app.be.call(
            crate::backend::op("position", serde_json::json!({ "url": url })),
            move |s, r, _| {
                if let Ok(v) = r {
                    let ms = v["milliseconds"].as_u64().unwrap_or(0);
                    s.scratch
                        .insert(format!("{RESUME_PREFIX}{url}"), ms.to_string());
                }
            },
        );
    }
}

/// Forgets a video's resume point, which takes it off the Continue-watching row.
fn forget_resume(app: &mut App, url: &str) {
    app.scratch
        .insert(format!("{RESUME_PREFIX}{url}"), "0".into());
    app.be.call(
        crate::backend::op(
            "position",
            serde_json::json!({ "url": url, "milliseconds": 0 }),
        ),
        |_, _, _| {},
    );
}

/// "12 min left", "1 h 5 min left".
fn time_left(secs: u64) -> String {
    let m = secs.div_ceil(60);
    match m {
        0 | 1 => "1 min left".into(),
        m if m < 60 => format!("{m} min left"),
        m if m % 60 == 0 => format!("{} h left", m / 60),
        m => format!("{} h {} min left", m / 60, m % 60),
    }
}

/// Home's resume surface: one compact row of smaller cards (five or six across a wide window),
/// each with how far it got as a bar along the thumbnail's foot, the time left, and a × on
/// hover that drops it. It scrolls sideways when there are more; it has no other controls, so
/// the feed starts above the fold.
fn resume_row(app: &App, items: &[(Media, u64)], width: f32) -> El {
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let (_, w) = widgets::grid_fit(inner, 188.0);
    let h = w * 9.0 / 16.0;
    let siblings: Rc<Vec<Media>> = Rc::new(items.iter().map(|(m, _)| m.clone()).collect());
    let mut strip = row().gap(GAP).items_start();
    for (i, (m, ms)) in items.iter().enumerate() {
        let total = m.duration.unwrap_or(1).max(1) * 1000;
        let frac = (*ms as f32 / total as f32).clamp(0.02, 1.0);
        let key = format!("resume-{i}-{}", short_hash(&m.url));
        let mut art = el()
            .w(w)
            .h(h)
            .radius(sz::R_CARD)
            .clip_rounded(sz::R_CARD)
            .fill(t.raised)
            .matched(format!("art-{}", m.url));
        match app
            .images
            .get(&thumb_url(m, Size::CARD), Size::CARD)
            .filter(|_| app.config.thumbnails)
        {
            Some(img) => {
                art = art.child(
                    el().w_full()
                        .h_full()
                        .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
                )
            }
            None => art = art.child(widgets::art_fallback(t, m, 24.0)),
        }
        // Where it stopped, YouTube-style: a red-accent bar over a dim track at the foot.
        art = art.child(
            el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(4.0)
                .fill(Color::WHITE.alpha(0.28))
                .child(el().w(w * frac).h_full().fill(t.accent)),
        );
        let url = m.url.clone();
        art = art.child(
            el().key(format!("{key}-remove"))
                .pin(None, Some(6.0), Some(6.0), None)
                .size(28.0, 28.0)
                .radius(14.0)
                .center()
                .fill(Color::BLACK.alpha(0.62))
                .group_opacity(0.0, 1.0)
                .press_scale(0.9)
                .role("button")
                .label("Remove from Continue watching")
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| forget_resume(s, &url))
                .child(icon(&ic::CLOSE, 14.0).color(Color::WHITE)),
        );
        let left = m.duration.unwrap_or(0).saturating_sub(ms / 1000);
        let (media, sib) = (m.clone(), siblings.clone());
        strip = strip.child(
            col()
                .key(key)
                .w(w)
                .gap(3.0)
                .hover_group()
                .role("listitem")
                .label(m.title.as_str())
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .press_scale(0.975)
                .on_press(move |s: &mut App| {
                    crate::player::actions::open_item(s, Tab::Home, &media, &sib)
                })
                .child(art)
                .child(
                    text(&m.title)
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .max_lines(1)
                        .mt(7.0),
                )
                .child(
                    text(time_left(left))
                        .font(ty::SMALL)
                        .color(t.muted)
                        .max_lines(1),
                ),
        );
    }
    col()
        .key("continue-watching")
        .w_full()
        .gap(12.0)
        .pb(8.0)
        .child(
            row()
                .w_full()
                .px(sz::PAGE_PAD)
                .h(32.0)
                .center_y()
                .child(text("Continue watching").font(ty::SHELF).color(t.text)),
        )
        .child(widgets::edge_strip(app, "continue-strip", strip))
}

/// Feed rows on Home before the hub shelves from the other catalogs.
const HUB_AFTER: usize = 2;
/// Shelf indices (scroll keys, pagers) for the hub, clear of the lead shelf's 98.
const HUB_SHELF: usize = 90;

/// Home's shelves from the other catalogs: Music's "Listen again" (or its first card shelf)
/// and your saved stations. Each appears only once its feed has loaded with items; the
/// header asks for both when Home shows, so Home itself never waits on them.
fn hub_shelves(app: &App) -> Vec<(FeedRoute, shelves::Shelf)> {
    let mut out = Vec::new();
    let music = FeedRoute::root(Tab::Music);
    if let Some(groups) = app
        .feeds
        .get(&music)
        .and_then(|st| shelves::group(&music, &st.items))
    {
        let pick = groups
            .iter()
            .find(|s| s.title.eq_ignore_ascii_case("listen again") && !s.items.is_empty())
            .or_else(|| {
                groups
                    .iter()
                    .find(|s| !s.title.is_empty() && !s.songs() && s.items.len() >= 3)
            });
        if let Some(shelf) = pick {
            out.push((music, shelf.clone()));
        }
    }
    let saved = favorites_route();
    if let Some(st) = app.feeds.get(&saved).filter(|st| !st.items.is_empty()) {
        out.push((
            saved,
            shelves::Shelf {
                title: "Your stations".into(),
                items: st.items.clone(),
            },
        ));
    }
    out
}

/// The tab's front page (Home's "For you", Music's home, Radio's channels).
fn is_front(route: &FeedRoute) -> bool {
    route.request == FeedRoute::root(route.tab).request
}

fn favorites_route() -> FeedRoute {
    FeedRoute {
        tab: Tab::Radio,
        request: BrowseRequest::Favorites,
        title: "Saved stations".into(),
    }
}

const GENRE_KEY: &str = "radio-genre";

/// The genre the Radio front page is filtered to, if one is picked.
fn radio_genre(app: &App, route: &FeedRoute) -> Option<String> {
    (route.tab == Tab::Radio && is_front(route))
        .then(|| app.scratch.get(GENRE_KEY).cloned())
        .flatten()
}

/// Radio's one filter row, at the top of the page: All, then the commonest genres
/// among the channels (they narrow the station grid in place), then pinned countries, with
/// Refresh at the end. The row also asks for the saved stations once it shows, so the strip
/// of saved stations under it fills in on the first visit.
fn radio_chips(app: &App, route: &FeedRoute) -> El {
    let t = &app.theme;
    let front = FeedRoute::root(Tab::Radio);
    let mut counts: Vec<(String, usize)> = Vec::new();
    for m in app
        .feeds
        .get(&front)
        .map(|f| f.items.as_slice())
        .unwrap_or_default()
    {
        let Some(g) = station_genre(m) else {
            continue;
        };
        match counts.iter_mut().find(|(n, _)| *n == g) {
            Some((_, c)) => *c += 1,
            None => counts.push((g, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let picked = radio_genre(app, route);
    let on_front = is_front(route);
    let go_front = |s: &mut App| {
        let front = FeedRoute::root(Tab::Radio);
        s.route = Route::Feed(front.clone());
        feed::ensure(s, &front, false);
    };
    let mut chips_row = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .flex_wrap()
        .role("tablist")
        .focus_group()
        .child(
            chip(t, "All", on_front && picked.is_none())
                .key("genre-all")
                .on_press(move |s: &mut App| {
                    s.scratch.remove(GENRE_KEY);
                    go_front(s);
                }),
        );
    if counts.len() >= 2 {
        for (g, _) in counts.into_iter().take(8) {
            let label = capitalise(&g);
            let on = on_front && picked.as_deref() == Some(g.as_str());
            chips_row = chips_row.child(chip(t, &label, on).key(format!("genre-{g}")).on_press(
                move |s: &mut App| {
                    s.scratch.insert(GENRE_KEY.into(), g.clone());
                    go_front(s);
                },
            ));
        }
    }
    for (label, cc) in radio_countries(app) {
        chips_row = chips_row.child(chip(t, &label, false).on_press(move |s: &mut App| {
            s.open_feed(
                Tab::Radio,
                BrowseRequest::RadioCountry(cc.clone()),
                label.clone(),
            )
        }));
    }
    let refresh_route = route.clone();
    row()
        .key("chips")
        .w_full()
        .px(sz::PAGE_PAD)
        .gap(12.0)
        .items_start()
        .on_visible(|s: &mut App, visible: bool, _tx: &mut Tx| {
            if visible {
                feed::ensure(s, &favorites_route(), false);
            }
        })
        .child(chips_row)
        .child(
            widgets::icon_button(t, &ic::REFRESH, "Refresh", 34.0)
                .on_press(move |s: &mut App| crate::feed::ensure(s, &refresh_route, true)),
        )
}

/// The stations you saved, as a row of square art cards (the station card the grid below
/// uses, so the playing one carries the same equaliser and "Playing" badge), like YouTube
/// Music's "Listen again". The strip pages with ‹ › when there are more than fit; it is the
/// one place saved stations show (the grid below leaves them out).
fn saved_strip(app: &App, route: &FeedRoute, items: &[Media], width: f32) -> El {
    let t = &app.theme;
    let sib = Rc::new(items.to_vec());
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let card_w = widgets::grid_cols(inner, widgets::Aspect::Square).1;
    let mut strip = row().gap(GAP).items_start();
    for (i, m) in items.iter().enumerate() {
        let cx = CardCtx {
            key: format!("saved-station-{i}"),
            width: card_w,
            tab: route.tab,
            siblings: sib.clone(),
        };
        strip = strip.child(widgets::media_card(app, m, &cx));
    }
    col()
        .key("saved-stations")
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .h(40.0)
                .px(sz::PAGE_PAD)
                .center_y()
                .child(text("Your stations").font(ty::SHELF).color(t.text)),
        )
        .child(widgets::edge_strip(app, "saved-strip-scroll", strip))
}

/// A station's genre, lower-cased: cliamp names it in the creator slot ("cliamp radio" when it
/// has none). Several genres ("jazz, soul") count under the first.
fn station_genre(m: &Media) -> Option<String> {
    if m.kind != MediaKind::Station {
        return None;
    }
    let g = m
        .creator
        .split([',', '/', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    (!g.is_empty() && g != "cliamp radio" && g != "internet radio").then_some(g)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn radio_countries(app: &App) -> Vec<(String, String)> {
    let mut list: Vec<String> = app.config.radio_pinned_countries.clone();
    if list.is_empty() {
        let lang = std::env::var("LANG").unwrap_or_default();
        if let Some(cc) = lang.split(['_', '.']).nth(1).filter(|c| c.len() == 2) {
            list.push(cc.to_uppercase());
        }
    }
    list.into_iter()
        .take(4)
        .map(|cc| (format!("Stations in {cc}"), cc))
        .collect()
}

/// The screen's one primary action.
pub fn play_button(app: &App) -> El {
    let t = &app.theme;
    // Same height as `widgets::button`, so it lines up with the buttons beside it.
    row()
        .h(38.0)
        .px(18.0)
        .gap(8.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(Color::WHITE)
        .hover(Color::WHITE.mix(t.accent, 0.12))
        .press_scale(0.95)
        .role("button")
        .label("Play")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .shadow(6.0, 18.0, Color::BLACK.alpha(0.3))
        .child(icon(&ic::PLAY, 17.0).color(Color::BLACK))
        .child(text("Play").font(ty::BUTTON).color(Color::BLACK))
}

/// Content width from which an album or playlist page splits into two columns, as YouTube
/// Music's album pages do: the artwork and details stay put on the left while the tracks
/// scroll on the right.
const SPLIT_MIN: f32 = 1080.0;
/// The details column's width in the split layout (its left padding included).
const SIDE_W: f32 = 420.0;

/// Whether `route` (at a page `page_w` wide) shows as two columns.
fn collection_split(route: &FeedRoute, state: &FeedState, page_w: f32) -> bool {
    matches!(
        route.request,
        BrowseRequest::Collection(_) | BrowseRequest::CliampTracks(_)
    ) && crate::ui::profile::channel_of(route).is_none()
        && state.error.is_none()
        && !state.items.is_empty()
        && page_w >= SPLIT_MIN
}

/// What an album or playlist page says about itself, laid out by the stacked header or the
/// split layout's details column.
struct CollectionParts {
    art: El,
    title: String,
    meta: String,
    play: El,
    shuffle: El,
    extras: Vec<El>,
    swatch: Option<crate::images::Swatch>,
}

fn collection_parts(
    app: &App,
    route: &FeedRoute,
    state: &FeedState,
    art_w: f32,
) -> CollectionParts {
    let t = &app.theme;
    let first = state.items.first();
    let square = route.tab == Tab::Music || first.is_some_and(|m| m.kind == MediaKind::Song);
    let art_h = if square { art_w } else { art_w * 9.0 / 16.0 };
    let size = if square { Size::SQUARE } else { Size::CARD };
    let mut art = el()
        .w(art_w)
        .h(art_h)
        .radius(sz::R_PANEL)
        .clip_rounded(sz::R_PANEL)
        .fill(t.raised)
        .shadow(20.0, 50.0, t.shadow)
        .center();
    let img = first.and_then(|m| app.images.get(&thumb_url(m, size), size));
    if let Some(i) = &img {
        art = art.child(
            el().w_full()
                .h_full()
                .pixels_fit(i.pixels(), rune::SurfaceFit::Fill),
        );
    } else if let Some(m) = first {
        art = art.child(widgets::art_fallback(t, m, 40.0));
    } else {
        art = art.child(icon(&ic::QUEUE, 40.0).color(t.faint));
    }
    let art = art.matched(format!(
        "art-{}",
        first.map(|m| m.url.as_str()).unwrap_or("")
    ));
    let title = if state.title.is_empty() {
        route.title.clone()
    } else {
        state.title.clone()
    };
    let n = state.items.len();
    let total: u64 = state.items.iter().filter_map(|m| m.duration).sum();
    let mut meta = format!("{n} item{}", if n == 1 { "" } else { "s" });
    if total > 0 {
        meta.push_str(&format!(" · {}", human_duration(total)));
    }
    let creator = first.map(|m| m.creator.clone()).unwrap_or_default();
    // The kind leads the meta line instead of sitting above the title as a label.
    let kind = if square { "Collection" } else { "Playlist" };
    let meta = if creator.is_empty() {
        format!("{kind} · {meta}")
    } else {
        format!("{kind} by {creator} · {meta}")
    };
    let (r1, r2, r3) = (route.clone(), route.clone(), route.clone());
    let (items1, items2) = (state.items.clone(), state.items.clone());
    let play = play_button(app).on_press(move |s: &mut App| {
        crate::player::actions::play_all(s, r1.tab, r1.request.clone(), &items1, false)
    });
    let shuffle =
        button(t, "Shuffle", Some(&ic::SHUFFLE), Kind::Secondary).on_press(move |s: &mut App| {
            crate::player::actions::play_all(s, r2.tab, r2.request.clone(), &items2, true)
        });
    // One row: Play is the only primary; Follow (channels) keeps its label; the rest are
    // equal round secondary pills, ending with ⋮.
    let link = collection_url(route);
    let more_key = format!("coll-more-{}", route.key().len());
    let more_items = vec![
        crate::app::MenuItem {
            label: "Copy link".into(),
            icon: Some(&ic::LINK),
            action: crate::app::MenuAction::CopyLink(link.clone()),
            checked: false,
        },
        crate::app::MenuItem {
            label: "Open in browser".into(),
            icon: Some(&ic::EXTERNAL),
            action: crate::app::MenuAction::OpenInBrowser(link),
            checked: false,
        },
    ];
    let extras = vec![
        follow_button(app, route, &title, first),
        widgets::icon_pill(t, &ic::QUEUE, "Add all to queue")
            .key("coll-queue")
            .on_press({
                let r = route.clone();
                move |s: &mut App| crate::downloads::enqueue_collection(s, &r)
            }),
        widgets::icon_pill(t, &ic::DOWNLOAD, "Download all")
            .key("coll-download")
            .on_press(move |s: &mut App| crate::downloads::add_collection(s, &r3)),
        widgets::icon_pill(t, &ic::MORE, "More")
            .key(more_key.clone())
            .on_press(move |s: &mut App| {
                widgets::open_menu(s, more_key.clone(), more_items.clone())
            }),
    ];
    let swatch = first.and_then(|m| app.images.swatch(&thumb_url(m, size)));
    CollectionParts {
        art,
        title,
        meta,
        play,
        shuffle,
        extras,
        swatch,
    }
}

fn collection_header(app: &App, route: &FeedRoute, state: &FeedState, width: f32) -> El {
    let t = &app.theme;
    let first = state.items.first();
    let square = route.tab == Tab::Music || first.is_some_and(|m| m.kind == MediaKind::Song);
    // YouTube Music's album pages lead with big artwork; it scales down on narrow windows.
    let big = width >= 1100.0;
    let art_w = match (square, big) {
        (true, true) => 264.0,
        (true, false) => 220.0,
        (false, true) => 360.0,
        (false, false) => 300.0,
    };
    let p = collection_parts(app, route, state, art_w);
    let words = col()
        .grow(1.0)
        .shrink()
        .gap(10.0)
        .justify_end()
        .child(text(&p.title).font(ty::DISPLAY).color(t.text).max_lines(2))
        .child(text(&p.meta).font(ty::BODY).color(t.muted))
        .child(
            row()
                .gap(10.0)
                .pt(8.0)
                .center_y()
                .child(p.play)
                .child(p.shuffle)
                .children(p.extras),
        );
    // A wash of the artwork's colours behind the header.
    let wash = match p.swatch {
        Some(s) => widgets::wash(t, s, -sz::TOPBAR - 20.0, 0.0),
        None => el(),
    };
    el().w_full().child(wash).child(
        row()
            .w(width)
            .px(sz::PAGE_PAD)
            .gap(28.0)
            .items_end()
            .child(p.art)
            .child(words),
    )
}

/// The split layout's details column: artwork, title, meta and actions, fixed beside the
/// scrolling tracks.
fn collection_side(app: &App, route: &FeedRoute, state: &FeedState) -> El {
    let t = &app.theme;
    let art_w = SIDE_W - sz::PAGE_PAD - 24.0;
    let p = collection_parts(app, route, state, art_w);
    col()
        .key("collection-side")
        .w(SIDE_W)
        .h_full()
        .pt(sz::TOPBAR + 24.0)
        .pl(sz::PAGE_PAD)
        .pr(24.0)
        .gap(14.0)
        .child(p.art)
        .child(
            text(&p.title)
                .font(ty::DISPLAY)
                .color(t.text)
                .max_lines(3)
                .pt(10.0),
        )
        .child(text(&p.meta).font(ty::BODY).color(t.muted).max_lines(2))
        .child(
            row()
                .gap(8.0)
                .pt(6.0)
                .center_y()
                .child(p.play)
                .child(p.shuffle)
                .children(p.extras),
        )
}

/// A web link for a collection page: playlists, albums and channels by their id.
pub(crate) fn collection_url(route: &FeedRoute) -> String {
    let BrowseRequest::Collection(id) = &route.request else {
        return String::new();
    };
    if id.starts_with("http") {
        id.clone()
    } else if is_channel_id(id) {
        format!("https://www.youtube.com/channel/{id}")
    } else if id.starts_with("MPRE") || id.starts_with("MPLA") {
        format!("https://music.youtube.com/browse/{id}")
    } else {
        let list = id.strip_prefix("VL").unwrap_or(id);
        let host = if route.tab == Tab::Music {
            "music.youtube.com"
        } else {
            "www.youtube.com"
        };
        format!("https://{host}/playlist?list={list}")
    }
}

/// Follow or unfollow a channel page (kept in the engine's library and synced).
pub fn follow_button(app: &App, route: &FeedRoute, title: &str, first: Option<&Media>) -> El {
    let t = &app.theme;
    let BrowseRequest::Collection(id) = &route.request else {
        return el();
    };
    if !is_channel_id(id) {
        return el();
    }
    let following = app.library.local.following(id);
    let (id, title) = (id.clone(), title.to_owned());
    let thumb = first
        .map(|m| m.channel_thumbnail.clone())
        .unwrap_or_default();
    button(
        t,
        if following { "Following" } else { "Follow" },
        Some(if following { &ic::CHECK } else { &ic::PLUS }),
        // Play is a page's one primary action; Follow sits with the secondaries.
        Kind::Secondary,
    )
    .key("follow-channel")
    .on_press(move |s: &mut App| crate::ui::library_local::toggle_follow(s, &id, &title, &thumb))
}

/// YouTube channel ids: "UC" and 22 URL-safe characters.
pub fn is_channel_id(id: &str) -> bool {
    id.len() == 24
        && id.starts_with("UC")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn human_duration(s: u64) -> String {
    if s >= 3600 {
        format!("{} h {} min", s / 3600, s / 60 % 60)
    } else {
        format!("{} min", (s / 60).max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_reads_like_youtube() {
        assert_eq!(time_left(30), "1 min left");
        assert_eq!(time_left(12 * 60), "12 min left");
        assert_eq!(time_left(12 * 60 + 1), "13 min left");
        assert_eq!(time_left(120 * 60), "2 h left");
        assert_eq!(time_left(65 * 60), "1 h 5 min left");
    }

    #[test]
    fn album_cards_name_their_kind_once_with_artist_or_year() {
        let mut m = video(MediaKind::Album);
        m.creator = "Kitchen Atlas".into();
        assert_eq!(widgets::collection_meta(&m), "Album · Kitchen Atlas");
        m.creator.clear();
        m.upload_date = Some("20240131".into());
        assert_eq!(widgets::collection_meta(&m), "Album · 2024");
    }

    fn video(kind: MediaKind) -> Media {
        Media {
            kind,
            url: "u".into(),
            ..Default::default()
        }
    }

    #[test]
    fn songs_list_videos_grid_and_columns_fit_the_width() {
        let songs = vec![video(MediaKind::Song); 6];
        assert!(layout_for(&songs, 1200.0, false, false) == Layout::List);
        let vids = vec![video(MediaKind::Video); 6];
        match layout_for(&vids, 1280.0, false, false) {
            Layout::Grid { cols, card_w } => {
                // The shared grid rule: tiles at least 260 wide, and the row fills the width
                // exactly, so the right edge lines up with the page's.
                assert!(cols >= 3 && card_w >= 260.0, "{cols} {card_w}");
                let used = cols as f32 * card_w + (cols as f32 - 1.0) * GAP;
                assert!((used - (1280.0 - sz::PAGE_PAD * 2.0)).abs() < 0.5, "{used}");
            }
            Layout::List => panic!("videos should grid"),
        }
        assert_eq!(
            rows_for(
                Layout::Grid {
                    cols: 4,
                    card_w: 300.0
                },
                9
            ),
            3
        );
    }
}
