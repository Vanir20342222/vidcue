//! Search results. Video search reads as YouTube's results list: a large thumbnail beside the
//! title, views and age, the channel, and a snippet; channels show as a round avatar with a
//! Follow button. Music search's "All" leads with a Top result card beside its top songs.

use std::rc::Rc;

use rune::{Color, El, SurfaceFit, col, el, row, spacer, text};
use vidcue_core::{Media, MediaKind};

use crate::app::{App, FeedRoute, Tab};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::theme::{sz, ty};
use crate::ui::shelves::Shelf;
use crate::ui::widgets::{self, Kind, button};

/// Songs shown beside a music search's Top result.
const TOP_SONGS: usize = 4;
/// Height of one track row (`widgets::track_row`).
const SONG_ROW: f32 = 60.0;
/// The Top result card's width beside the songs: compact, so the songs keep the room.
const CARD_MIN: f32 = 360.0;
const CARD_MAX: f32 = 420.0;
/// The narrowest the song list beside the card may get (art, a title of about 280 pt, the
/// duration and ⋮) before the two stack instead.
const LIST_MIN: f32 = 440.0;
/// Gap between the card and the song list.
const PAIR_GAP: f32 = 28.0;

/// The Top result's width and whether the songs sit beside it, for a content width `inner`.
fn pair_layout(inner: f32, has_songs: bool) -> (f32, bool) {
    let card = (inner * 0.36).clamp(CARD_MIN, CARD_MAX);
    let beside = has_songs && inner - card - PAIR_GAP >= LIST_MIN;
    (if beside { card } else { inner.min(520.0) }, beside)
}

/// True on a video search (any filter), which lists results instead of a card grid.
pub fn is_video_search(route: &FeedRoute) -> bool {
    route.tab == Tab::Home && crate::feed::search_query(&route.request).is_some()
}

/// Thumbnail width of a result row for a page of `inner` width. Compact enough that four to
/// five results fit in the first view at 1440×900 (three at 1000×760), so results can be
/// compared at a glance.
fn thumb_w(inner: f32) -> f32 {
    (inner * 0.24).clamp(200.0, 240.0)
}

/// Avatar size of a channel result: large for a strong match (the channel you searched for),
/// row-sized otherwise.
const CHANNEL_AVATAR: f32 = 72.0;
const CHANNEL_AVATAR_SMALL: f32 = 44.0;

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a channel result is the channel the query names (exactly, or nearly: "kitchen
/// atlas" for "Kitchen Atlas Official"), which earns it the large card at the top.
pub fn strong_channel_match(query: &str, m: &Media) -> bool {
    let (q, t) = (norm(query), norm(&m.title));
    !q.is_empty() && (q == t || (t.starts_with(&q) && q.len() * 10 >= t.len() * 7))
}

/// Video results in the order they are shown: the strongest match leads. A channel only
/// stays on top when it is the channel the query names; otherwise it moves below the first
/// two playable results, as a compact row among them.
pub fn order_results(query: &str, items: &[Media]) -> Vec<Media> {
    let mut out = items.to_vec();
    if let Some(first) = out.first()
        && matches!(first.kind, MediaKind::Channel | MediaKind::Artist)
        && !strong_channel_match(query, first)
    {
        let ch = out.remove(0);
        let at = out
            .iter()
            .enumerate()
            .filter(|(_, m)| !matches!(m.kind, MediaKind::Channel | MediaKind::Artist))
            .nth(1)
            .map_or(out.len(), |(i, _)| i + 1);
        out.insert(at, ch);
    }
    out
}

/// One video-search result row.
pub fn result_row(
    app: &App,
    route: &FeedRoute,
    m: &Media,
    i: usize,
    siblings: &Rc<Vec<Media>>,
    width: f32,
) -> El {
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let tw = thumb_w(inner);
    let th = tw * 9.0 / 16.0;
    let key = format!("result-{i}-{}", crate::ui::browse::short_hash(&m.url));
    let round = matches!(m.kind, MediaKind::Channel | MediaKind::Artist);
    let (media, sib, tab) = (m.clone(), siblings.clone(), route.tab);
    let open = move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &sib);

    if round {
        // A channel: one compact row (avatar, name and count, then Follow right beside the
        // name) so it doesn't push the first playable results down the page.
        let strong = i == 0 && query_of(route).is_some_and(|q| strong_channel_match(&q, m));
        let d = if strong {
            CHANNEL_AVATAR
        } else {
            CHANNEL_AVATAR_SMALL
        };
        let url = if m.channel_thumbnail.is_empty() {
            thumb_url(m, Size::AVATAR)
        } else {
            m.channel_thumbnail.clone()
        };
        let mut av = el()
            .size(d, d)
            .radius(d / 2.0)
            .clip_rounded(d / 2.0)
            .fill(t.accent_soft)
            .center();
        av = match app.images.get(&url, Size::AVATAR) {
            Some(img) => av.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), SurfaceFit::Fill),
            ),
            None => av.child(
                text(m.title.chars().take(1).collect::<String>().to_uppercase())
                    .font(if strong { ty::H1 } else { ty::H3 })
                    .color(t.accent),
            ),
        };
        let mut meta = Vec::new();
        if let Some(n) = m.channel_follower_count {
            meta.push(format!("{} subscribers", count(n)));
        }
        if !m.description.is_empty() {
            meta.push(m.description.clone());
        }
        let id = m.browse_id.clone().unwrap_or_else(|| m.channel_id.clone());
        let following = app.library.local.following(&id);
        let (fid, ftitle, fthumb) = (id.clone(), m.title.clone(), m.channel_thumbnail.clone());
        let mut words = col()
            .shrink()
            .min_w(0.0)
            .max_w((inner * 0.5).max(260.0))
            .gap(4.0)
            .child(
                text(&m.title)
                    .font(if strong { ty::H3 } else { ty::BODY_STRONG })
                    .color(t.text)
                    .max_lines(1),
            );
        if !meta.is_empty() {
            words = words.child(
                text(meta.join("  ·  "))
                    .font(ty::SMALL)
                    .color(t.muted)
                    .max_lines(1),
            );
        }
        let mut r = row()
            .key(key)
            .w_full()
            .px(sz::PAGE_PAD - 10.0)
            .pb(if strong { 8.0 } else { 2.0 })
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .shrink()
                    .min_w(0.0)
                    .padding(if strong { 10.0 } else { 8.0 })
                    .gap(if strong { 18.0 } else { 14.0 })
                    .center_y()
                    .radius(sz::R_CARD)
                    .hover(t.hover)
                    .role("listitem")
                    .label(m.title.as_str())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(open)
                    .child(av)
                    .child(words),
            );
        if crate::ui::browse::is_channel_id(&id) {
            r = r.child(
                el().center().child(
                    button(
                        t,
                        if following { "Following" } else { "Follow" },
                        Some(if following { &ic::CHECK } else { &ic::PLUS }),
                        if following || !strong {
                            Kind::Secondary
                        } else {
                            Kind::Primary
                        },
                    )
                    .on_press(move |s: &mut App| {
                        crate::ui::library_local::toggle_follow(s, &fid, &ftitle, &fthumb)
                    }),
                ),
            );
        }
        return r;
    }

    let mut art = el()
        .w(tw)
        .h(th)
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
                    .pixels_fit(img.pixels(), SurfaceFit::Fill),
            )
        }
        None => art = art.child(widgets::art_fallback(t, m, 30.0)),
    }
    if let Some(d) = widgets::duration_text(m) {
        art = art.child(
            el().pin(None, None, Some(8.0), Some(8.0))
                .child(widgets::badge(
                    &d,
                    if m.live {
                        t.error
                    } else {
                        Color::BLACK.alpha(0.72)
                    },
                    Color::WHITE,
                )),
        );
    }
    if m.collection() {
        art = art.child(
            el().pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(tw * 0.38)
                .fill(Color::BLACK.alpha(0.62))
                .center()
                .child(
                    col()
                        .gap(4.0)
                        .center()
                        .child(rune::icon(&ic::QUEUE, 22.0).color(Color::WHITE))
                        .child(text("Playlist").font(ty::SMALL_STRONG).color(Color::WHITE)),
                ),
        );
    }
    let mut stats: Vec<String> = Vec::new();
    if !m.views_text.is_empty() {
        stats.push(m.views_text.clone());
    } else if let Some(v) = m.view_count {
        stats.push(format!("{} views", count(v)));
    }
    if !m.live
        && let Some(age) = widgets::upload_age(m)
    {
        stats.push(age);
    }
    // Title (two lines), then one meta line (channel · views · age), then a one-line
    // snippet: a compact row, so four or five results compare in the first view.
    if !m.creator.is_empty() {
        stats.insert(0, m.creator.clone());
    }
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(5.0)
        .child(text(&m.title).font(ty::H3).color(t.text).max_lines(2));
    if !stats.is_empty() {
        words = words.child(
            text(stats.join(" · "))
                .font(ty::SMALL)
                .color(t.muted)
                .max_lines(1),
        );
    }
    if !m.description.is_empty() {
        words = words.child(
            text(&m.description)
                .font(ty::SMALL)
                .color(t.faint)
                .max_lines(1)
                .pt(2.0),
        );
    }
    let more_key = format!("{key}-more");
    let items = widgets::media_menu(app, m);
    let more = el()
        .key(more_key.clone())
        .size(34.0, 34.0)
        .radius(17.0)
        .center()
        .group_opacity(0.0, 1.0)
        .hover(t.hover)
        .role("button")
        .label("More actions")
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| widgets::open_menu(s, more_key.clone(), items.clone()))
        .child(rune::icon(&ic::MORE, 16.0).color(t.muted));
    let hover_media = m.clone();
    el().w_full().px(sz::PAGE_PAD - 10.0).child(
        row()
            .key(key)
            .w_full()
            .padding(8.0)
            .gap(18.0)
            .items_start()
            .radius(sz::R_CARD)
            .hover(t.hover)
            .hover_group()
            .role("listitem")
            .label(m.title.as_str())
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .on_press(open)
            .on_hover_change(move |s: &mut App, inside: bool, tx: &mut rune::Tx| {
                crate::player::preview::hover(s, &hover_media, inside, tx)
            })
            .child(art)
            .child(words)
            .child(more),
    )
}

fn count(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1e3).replace(".0K", "K"),
        n => n.to_string(),
    }
}

/// A music search's "Top result" card beside its first songs, drawn in place of those two
/// shelves. The Songs shelf right after it renders empty, since its rows are already shown.
pub fn special_shelf(
    app: &App,
    route: &FeedRoute,
    list: &[Shelf],
    index: usize,
    width: f32,
) -> Option<El> {
    if route.tab != Tab::Music || crate::feed::search_query(&route.request).is_none() {
        return None;
    }
    let shelf = list.get(index)?;
    // The songs that sit beside the Top result: the first Songs shelf, wherever it falls.
    let has_top = list.first().is_some_and(|s| s.title == "Top result");
    let songs_at = list.iter().position(|s| s.title == "Songs" && s.songs());
    if index == 0 && has_top {
        let songs = songs_at.and_then(|i| list.get(i));
        return Some(top_result(app, route, shelf, songs, width));
    }
    if has_top && songs_at == Some(index) {
        // Already beside or under the Top result; the Songs chip lists them all.
        return Some(rest_of_songs());
    }
    None
}

fn top_result(
    app: &App,
    route: &FeedRoute,
    shelf: &Shelf,
    songs: Option<&Shelf>,
    width: f32,
) -> El {
    let t = &app.theme;
    let Some(m) = shelf.items.first() else {
        return el();
    };
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    // Beside the songs whenever both fit, with a compact card so the first screen also
    // reaches Artists and Albums; stacked only when the song titles would be squeezed.
    let (card_w, side_by_side) = pair_layout(inner, songs.is_some());
    let round = matches!(m.kind, MediaKind::Artist | MediaKind::Channel);
    let d = if side_by_side { 112.0 } else { 96.0 };
    let r_art = if round { d / 2.0 } else { sz::R_CARD };
    let mut art = el()
        .size(d, d)
        .radius(r_art)
        .clip_rounded(r_art)
        .fill(t.raised)
        .shadow(10.0, 30.0, t.shadow);
    let url = if round && !m.channel_thumbnail.is_empty() {
        m.channel_thumbnail.clone()
    } else {
        thumb_url(m, Size::SQUARE)
    };
    let size = if round && !m.channel_thumbnail.is_empty() {
        Size::AVATAR
    } else {
        Size::SQUARE
    };
    art = match app.images.get(&url, size) {
        Some(img) => art.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), SurfaceFit::Fill),
        ),
        None => art.child(widgets::art_fallback(t, m, 36.0)),
    };
    let kind = match m.kind {
        MediaKind::Artist | MediaKind::Channel => "Artist",
        MediaKind::Album => "Album",
        MediaKind::Playlist => "Playlist",
        MediaKind::Song => "Song",
        _ => "Video",
    };
    let (media, tab) = (m.clone(), route.tab);
    let sib = Rc::new(shelf.items.clone());
    let sib2 = sib.clone();
    let media2 = m.clone();
    let swatch = app.images.swatch(&url);
    // A compact horizontal card: art on the left, the name, its kind and one primary action
    // on the right. Beside the songs it is as tall as their rows, so both blocks end together.
    let mut card = row()
        .key("top-result")
        .w(card_w)
        .padding(18.0)
        .gap(18.0)
        .center_y()
        .radius(sz::R_PANEL)
        .clip_rounded(sz::R_PANEL)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .hover_group()
        .role("listitem")
        .label(m.title.as_str())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &sib));
    if side_by_side {
        card = card.h(SONG_ROW * TOP_SONGS as f32);
    }
    if let Some(sw) = swatch {
        let c = crate::theme::rgb((sw.0[0], sw.0[1], sw.0[2]));
        card = card.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .gradient(c.alpha(if t.dark { 0.38 } else { 0.22 }), c.alpha(0.0))
                .inert(),
        );
    }
    let sub = if m.creator.is_empty() || round {
        kind.to_owned()
    } else {
        format!("{kind} · {}", m.creator)
    };
    card = card.child(art).child(
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(4.0)
            .child(text(&m.title).font(ty::H2).color(t.text).max_lines(2))
            .child(text(sub).font(ty::BODY).color(t.muted).max_lines(1))
            .child(top_actions(app, tab, &media2, &sib2)),
    );
    let left = col()
        .gap(14.0)
        .child(heading(app, "Top result"))
        .child(card);
    let Some(songs) = songs else {
        return row()
            .key("top-result-row")
            .w_full()
            .px(sz::PAGE_PAD)
            .pb(30.0)
            .child(left.w_full());
    };
    let list_w = if side_by_side {
        inner - card_w - PAIR_GAP
    } else {
        inner
    };
    let siblings = Rc::new(songs.items.clone());
    let mut rows = col().w_full().ml(-10.0);
    for (i, s) in songs.items.iter().take(TOP_SONGS).enumerate() {
        let (media, sib) = (s.clone(), siblings.clone());
        rows = rows.child(
            widgets::track_row(
                app,
                s,
                i,
                &format!("search-song-{i}-{}", crate::ui::browse::short_hash(&s.url)),
                list_w,
            )
            .on_press(move |st: &mut App| crate::player::actions::open_item(st, tab, &media, &sib))
            .cursor(rune::Cursor::Pointer),
        );
    }
    // "See all songs" opens the Songs filter with the same words.
    let query = crate::feed::search_query(&route.request).unwrap_or_default();
    let (rt, rtitle) = (route.tab, route.title.clone());
    let see_all = widgets::button(t, "See all songs", None, widgets::Kind::Ghost)
        .key("top-songs-all")
        .on_press(move |s: &mut App| {
            let f = FeedRoute {
                tab: rt,
                request: vidcue_core::BrowseRequest::MusicSearch {
                    query: query.clone(),
                    category: "songs".into(),
                },
                title: rtitle.clone(),
            };
            s.route = crate::app::Route::Feed(f.clone());
            crate::feed::ensure(s, &f, false);
        });
    let list = col()
        .key("top-songs-list")
        .gap(14.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(heading(app, "Songs"))
                .child(spacer())
                .child(see_all),
        )
        .child(rows);
    if side_by_side {
        row()
            .key("top-result-row")
            .w_full()
            .px(sz::PAGE_PAD)
            .pb(30.0)
            .gap(PAIR_GAP)
            .items_start()
            .child(left)
            .child(list.grow(1.0).shrink().min_w(0.0))
    } else {
        // Narrow: the songs follow straight under the card, so they stay in the first view.
        col()
            .key("top-result-row")
            .w_full()
            .px(sz::PAGE_PAD)
            .pb(30.0)
            .gap(22.0)
            .child(left.w_full())
            .child(list.w_full())
    }
}

/// The Top result's buttons: Play first, then what fits the kind. A song gets Save; an
/// artist, album or playlist gets Shuffle. Collections are fetched first and played from
/// their own tracks, so Play never just opens a page.
fn top_actions(app: &App, tab: Tab, m: &Media, siblings: &Rc<Vec<Media>>) -> El {
    let t = &app.theme;
    let collection = m.collection() || matches!(m.kind, MediaKind::Artist | MediaKind::Channel);
    let (media, sib) = (m.clone(), siblings.clone());
    let play = button(t, "Play", Some(&ic::PLAY), Kind::Primary)
        .key("top-result-play")
        .on_press(move |s: &mut App| {
            if collection {
                play_collection(s, tab, &media, false);
            } else {
                crate::player::actions::open_item(s, tab, &media, &sib);
            }
        });
    let media = m.clone();
    let second = if collection {
        button(t, "Shuffle", Some(&ic::SHUFFLE), Kind::Secondary)
            .key("top-result-shuffle")
            .on_press(move |s: &mut App| play_collection(s, tab, &media, true))
    } else {
        let saved = app.saved_urls.contains(&m.url);
        button(
            t,
            if saved { "Saved" } else { "Save" },
            Some(if saved { &ic::CHECK } else { &ic::PLUS }),
            Kind::Secondary,
        )
        .key("top-result-save")
        .on_press(move |s: &mut App| s.toggle_saved(&media))
    };
    row().gap(10.0).pt(10.0).child(play).child(second)
}

/// Fetches an artist, album or playlist and plays it from its own tracks (shuffled or not).
fn play_collection(app: &mut App, tab: Tab, m: &Media, shuffle: bool) {
    let id = m
        .browse_id
        .clone()
        .or_else(|| Some(m.channel_id.clone()).filter(|c| !c.is_empty()))
        .unwrap_or_else(|| m.url.clone());
    let request = vidcue_core::BrowseRequest::Collection(id);
    let title = m.title.clone();
    app.be.call(
        crate::backend::op(
            "browse",
            serde_json::json!({ "request": request, "tab": tab.id() }),
        ),
        move |s, r, _| {
            let items = r
                .ok()
                .and_then(|v| serde_json::from_value::<vidcue_core::Page>(v).ok())
                .map(|p| p.items)
                .unwrap_or_default();
            // An artist page mixes shelves; its songs are what Play means.
            let songs: Vec<Media> = items
                .iter()
                .filter(|i| i.kind == MediaKind::Song)
                .cloned()
                .collect();
            let list = if songs.is_empty() { items } else { songs };
            if list.iter().all(Media::collection) {
                s.toast(
                    crate::app::ToastKind::Error,
                    format!("Couldn’t play “{title}”. Open it to try again"),
                );
                return;
            }
            crate::player::actions::play_all(s, tab, request, &list, shuffle);
        },
    );
}

/// The Songs shelf after a Top result. Its first rows already sit beside (or under) the Top
/// result at every width, and the Songs chip lists the rest, so it draws nothing here.
fn rest_of_songs() -> El {
    el().key("songs-rest")
}

fn heading(app: &App, title: &str) -> El {
    el().h(40.0)
        .center_y()
        .child(text(title).font(ty::SHELF).color(app.theme.text))
}

/// Where a query can be run again from its results: one of the catalogs, or Movies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Catalog {
    Videos,
    Music,
    Radio,
    Movies,
}

impl Catalog {
    pub fn label(self) -> &'static str {
        match self {
            Catalog::Videos => "Videos",
            Catalog::Music => "Music",
            Catalog::Radio => "Radio",
            Catalog::Movies => "Movies",
        }
    }

    /// The catalog the top bar's scope chip names.
    pub fn of_scope(scope: crate::app::SearchScope) -> Catalog {
        match scope {
            crate::app::SearchScope::Catalog(Tab::Home) => Catalog::Videos,
            crate::app::SearchScope::Catalog(Tab::Music) => Catalog::Music,
            crate::app::SearchScope::Catalog(Tab::Radio) => Catalog::Radio,
            crate::app::SearchScope::Movies => Catalog::Movies,
        }
    }

    pub fn of_route(route: &FeedRoute) -> Catalog {
        match route.tab {
            Tab::Home => Catalog::Videos,
            Tab::Music => Catalog::Music,
            Tab::Radio => Catalog::Radio,
        }
    }
}

/// The query of any search results page, radio's included.
pub fn query_of(route: &FeedRoute) -> Option<String> {
    match &route.request {
        vidcue_core::BrowseRequest::RadioSearch(q) => Some(q.clone()),
        r => crate::feed::search_query(r),
    }
}

/// Runs `query` again in `target`, keeping the words: the results replace the page, as a
/// new search from the top bar does, and the field shows the query.
pub fn search_in(s: &mut App, target: Catalog, query: &str) {
    use vidcue_core::BrowseRequest;
    let q = query.trim().to_owned();
    if q.is_empty() {
        return;
    }
    s.search.replace_text(&q);
    s.search_pick = None;
    let (tab, request) = match target {
        Catalog::Movies => {
            // Movie results are a page of their own; entering it runs the search.
            s.go(crate::app::Route::MovieSearch(q));
            return;
        }
        Catalog::Videos => (Tab::Home, BrowseRequest::Search(q.clone())),
        Catalog::Music => (Tab::Music, BrowseRequest::Search(q.clone())),
        Catalog::Radio => (Tab::Radio, BrowseRequest::RadioSearch(q.clone())),
    };
    s.open_feed(tab, request, format!("“{q}”"));
}

/// The catalogs a query can move to: Movies only while the Movies alpha is on.
pub fn catalogs(app: &App) -> Vec<Catalog> {
    let mut v = vec![Catalog::Videos, Catalog::Music, Catalog::Radio];
    if app.prefs.alpha_movies {
        v.push(Catalog::Movies);
    }
    v
}
