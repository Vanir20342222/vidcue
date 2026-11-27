//! Channel and artist pages. Both arrive as a collection whose id is a channel (`UC…`):
//! on the video side it is a YouTube channel (banner, avatar, Follow, then its uploads); on
//! the music side it is a YouTube Music artist (a full-bleed hero with the name over it,
//! Play / Shuffle / Follow, then Top songs as a track list and the rest as shelves).

use std::rc::Rc;

use rune::{Color, El, SurfaceFit, col, el, row, spacer, text};
use vidcue_core::{BrowseRequest, Media, MediaKind};

use crate::app::{App, FeedRoute, Tab};
use crate::feed::FeedState;
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::theme::{sz, ty};
use crate::ui::browse::{follow_button, is_channel_id, play_button};
use crate::ui::shelves::{self, Shelf};
use crate::ui::widgets::{self, Kind, button};

/// Rows a Top songs list shows before "Show all".
const TOP_SONGS: usize = 5;

/// The channel id of a channel or artist page, if this route is one.
pub fn channel_of(route: &FeedRoute) -> Option<&str> {
    match &route.request {
        BrowseRequest::Collection(id) if is_channel_id(id) => Some(id),
        _ => None,
    }
}

/// True on a YouTube Music artist page.
pub fn is_artist(route: &FeedRoute) -> bool {
    route.tab == Tab::Music && channel_of(route).is_some()
}

/// The page's name without YouTube's " · Videos" tab suffix.
fn name(route: &FeedRoute, state: &FeedState) -> String {
    let raw = if state.title.is_empty() {
        &route.title
    } else {
        &state.title
    };
    raw.split(" · ").next().unwrap_or(raw).trim().to_owned()
}

fn count(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1e3).replace(".0K", "K"),
        n => n.to_string(),
    }
}

/// A round avatar: the channel's picture, else its initial on the accent tint.
fn avatar(app: &App, url: &str, label: &str, d: f32) -> El {
    let t = &app.theme;
    let mut a = el()
        .size(d, d)
        .radius(d / 2.0)
        .clip_rounded(d / 2.0)
        .fill(t.accent_soft)
        .center()
        .border(4.0, t.bg)
        .shadow(10.0, 30.0, t.shadow);
    match Some(url)
        .filter(|u| !u.is_empty())
        .and_then(|u| app.images.get(u, Size::AVATAR))
    {
        Some(img) => {
            a = a.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), SurfaceFit::Fill),
            )
        }
        None => {
            let initial: String = label.chars().take(1).collect::<String>().to_uppercase();
            a = a.child(text(initial).font(ty::DISPLAY).color(t.accent));
        }
    }
    a
}

/// Header of a channel or artist page (row 0 of the feed).
pub fn header(app: &App, route: &FeedRoute, state: &FeedState, width: f32) -> El {
    if route.tab == Tab::Music {
        artist_hero(app, route, state, width)
    } else {
        channel_header(app, route, state, width)
    }
}

fn channel_header(app: &App, route: &FeedRoute, state: &FeedState, width: f32) -> El {
    let t = &app.theme;
    let title = name(route, state);
    let first = state.items.first();
    let thumb = first
        .map(|m| m.channel_thumbnail.clone())
        .unwrap_or_default();
    // A banner from the newest upload's picture, blurred and darkened, since YouTube's own
    // banner is not part of the browse response.
    let banner_h = if width >= 1100.0 { 188.0 } else { 148.0 };
    let mut banner = el()
        .key("channel-banner")
        .w_full()
        .h(banner_h)
        .radius(sz::R_PANEL)
        .clip_rounded(sz::R_PANEL)
        .fill(t.raised);
    match first.and_then(|m| app.images.get(&thumb_url(m, Size::CARD), Size::CARD)) {
        Some(img) => {
            banner = banner
                .child(
                    el().pin(Some(-60.0), Some(-60.0), Some(-60.0), Some(-60.0))
                        .pixels_fit(img.pixels(), SurfaceFit::Fill)
                        .blur(28.0)
                        .inert(),
                )
                .child(
                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .gradient(Color::BLACK.alpha(0.05), Color::BLACK.alpha(0.45))
                        .inert(),
                );
        }
        None => {
            if let Some(m) = first {
                banner = banner.child(widgets::art_fallback(t, m, 0.0));
            }
        }
    }
    let mut meta: Vec<String> = Vec::new();
    if let Some(n) = first.and_then(|m| m.channel_follower_count) {
        meta.push(format!("{} subscribers", count(n)));
    }
    let n = state.items.len();
    if n > 0 {
        meta.push(format!(
            "{n}{} videos",
            if state.continuation.is_some() {
                "+"
            } else {
                ""
            }
        ));
    }
    let (r1, r2) = (route.clone(), route.clone());
    let (items1, items2) = (state.items.clone(), state.items.clone());
    let words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .pt(18.0)
        .child(text(&title).font(ty::DISPLAY).color(t.text).max_lines(1))
        .child(text(meta.join("  ·  ")).font(ty::BODY).color(t.muted))
        .child(
            row()
                .gap(10.0)
                .pt(12.0)
                .center_y()
                .child(
                    play_button(app)
                        .key("channel-play")
                        .on_press(move |s: &mut App| {
                            crate::player::actions::play_all(
                                s,
                                r1.tab,
                                r1.request.clone(),
                                &items1,
                                false,
                            )
                        }),
                )
                .child(
                    button(t, "Shuffle", Some(&ic::SHUFFLE), Kind::Secondary)
                        .key("channel-shuffle")
                        .on_press(move |s: &mut App| {
                            crate::player::actions::play_all(
                                s,
                                r2.tab,
                                r2.request.clone(),
                                &items2,
                                true,
                            )
                        }),
                )
                .child(follow_button(app, route, &title, first))
                .child(link_menu(app, route, "channel-more")),
        );
    let wash = match first.and_then(|m| app.images.swatch(&thumb_url(m, Size::CARD))) {
        Some(s) => widgets::wash(t, s, -sz::TOPBAR - 20.0, 0.0),
        None => el(),
    };
    // The engine returns only the uploads tab, so a one-tab bar would be a control with
    // nothing to switch; a plain section heading says what follows instead.
    let tabs = row()
        .key("channel-videos-head")
        .w_full()
        .h(40.0)
        .mt(18.0)
        .center_y()
        .child(text("Videos").font(ty::SHELF).color(t.text));
    el().w_full().child(wash).child(
        col()
            .w(width)
            .px(sz::PAGE_PAD)
            .gap(0.0)
            .child(banner)
            .child(
                row()
                    .w_full()
                    .px(28.0)
                    .gap(24.0)
                    .items_start()
                    // The avatar overlaps the banner's lower edge, as on YouTube.
                    .child(el().mt(-48.0).child(avatar(app, &thumb, &title, 136.0)))
                    .child(words),
            )
            .child(tabs),
    )
}

fn artist_hero(app: &App, route: &FeedRoute, state: &FeedState, width: f32) -> El {
    let t = &app.theme;
    let title = name(route, state);
    let first = state.items.first();
    let wide = width >= 1100.0;
    // Short enough that Top songs and the start of Albums share the first screen.
    let hero_h = if wide { 284.0 } else { 240.0 };
    let portrait = if wide { 200.0 } else { 168.0 };
    let reach = sz::TOPBAR + 20.0;
    // The artist's picture when the page carries one, else the lead song's artwork.
    let thumb = first
        .map(|m| m.channel_thumbnail.clone())
        .filter(|u| !u.is_empty());
    let picture = thumb
        .as_deref()
        .and_then(|u| app.images.get(u, Size::AVATAR))
        .or_else(|| first.and_then(|m| app.images.get(&thumb_url(m, Size::SQUARE), Size::SQUARE)));
    // A soft wash of the picture behind the header: atmosphere only, the crisp portrait in
    // front carries the identity.
    let mut bg = el()
        .key("artist-hero-bg")
        .pin(Some(0.0), Some(-reach), Some(0.0), None)
        .h(hero_h + reach)
        .clip_rounded(0.0)
        .fill(t.bg)
        .inert();
    if let Some(img) = &picture {
        bg = bg.child(
            el().pin(Some(-80.0), Some(-160.0), Some(-80.0), Some(-160.0))
                .pixels_fit(img.pixels(), SurfaceFit::Fill)
                .blur(48.0)
                .opacity(if t.dark { 0.55 } else { 0.4 }),
        );
    }
    bg = bg.child(
        el().pin(Some(0.0), None, Some(0.0), Some(0.0))
            .h((hero_h + reach) * 0.7)
            .gradient(t.bg.alpha(0.0), t.bg),
    );
    let mut face = el()
        .key("artist-portrait")
        .size(portrait, portrait)
        .radius(portrait / 2.0)
        .clip_rounded(portrait / 2.0)
        .fill(t.raised)
        .shadow(18.0, 40.0, t.shadow);
    face = match (&picture, first) {
        (Some(img), _) => face.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), SurfaceFit::Fill),
        ),
        (None, Some(m)) => face.child(widgets::art_fallback(t, m, 48.0)),
        (None, None) => face.child(
            text(title.chars().take(1).collect::<String>().to_uppercase())
                .font(ty::HERO)
                .color(t.accent),
        ),
    };
    let (r1, r2) = (route.clone(), route.clone());
    let songs: Vec<Media> = state
        .items
        .iter()
        .filter(|m| m.kind == MediaKind::Song)
        .cloned()
        .collect();
    let playlist = if songs.is_empty() {
        state.items.clone()
    } else {
        songs
    };
    let (items1, items2) = (playlist.clone(), playlist);
    let mut meta: Vec<String> = Vec::new();
    if let Some(n) = first.and_then(|m| m.channel_follower_count) {
        meta.push(format!("{} subscribers", count(n)));
    }
    let actions = row()
        .key("artist-actions")
        .gap(10.0)
        .pt(8.0)
        .center_y()
        .flex_wrap()
        .child(
            play_button(app)
                .key("artist-play")
                .on_press(move |s: &mut App| {
                    crate::player::actions::play_all(s, r1.tab, r1.request.clone(), &items1, false)
                }),
        )
        .child(
            button(t, "Shuffle", Some(&ic::SHUFFLE), Kind::Secondary)
                .key("artist-shuffle")
                .on_press(move |s: &mut App| {
                    crate::player::actions::play_all(s, r2.tab, r2.request.clone(), &items2, true)
                }),
        )
        .child(follow_button(app, route, &title, first))
        .child(link_menu(app, route, "artist-more"));
    // The section shortcuts get their own row under the hero, apart from the playback and
    // follow actions, so the two kinds of control never read as one group.
    let jumps = jump_targets(route, state);
    let jump_row = (!jumps.is_empty()).then(|| {
        let mut r = row()
            .key("artist-jumps")
            .w_full()
            .px(sz::PAGE_PAD)
            .pb(18.0)
            .gap(8.0)
            .center_y()
            .child(
                text("Jump to")
                    .font(ty::SMALL_STRONG)
                    .color(t.muted)
                    .mr(4.0),
            );
        for (label, row_index) in jumps {
            r = r.child(jump_chip(app, label, row_index));
        }
        r
    });
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .child(text("Artist").font(ty::SMALL_STRONG).color(t.muted))
        .child(
            text(&title)
                .font(if wide { ty::HERO } else { ty::DISPLAY })
                .color(t.text)
                .max_lines(1),
        );
    if !meta.is_empty() {
        words = words.child(text(meta.join("  ·  ")).font(ty::BODY).color(t.muted));
    }
    words = words.child(actions);
    let mut head = col().w_full().child(
        row()
            .key("artist-hero")
            .w_full()
            .h(hero_h)
            .px(sz::PAGE_PAD)
            .pb(24.0)
            .gap(if wide { 36.0 } else { 28.0 })
            .items_end()
            .child(face)
            .child(words),
    );
    if let Some(r) = jump_row {
        head = head.child(r);
    }
    el().w_full().child(bg).child(head)
}

/// The artist page's section shortcuts: a label and the feed row its shelf sits on (row 0
/// is this header, so shelf `i` is row `i + 1`). Only sections the page has get one.
fn jump_targets(route: &FeedRoute, state: &FeedState) -> Vec<(&'static str, usize)> {
    let Some(list) = shelves::group(route, &state.items) else {
        return Vec::new();
    };
    let find = |word: &str| {
        list.iter()
            .position(|s| s.title.to_lowercase().contains(word))
    };
    let mut out = Vec::new();
    if let Some(i) = list.iter().position(Shelf::songs).or_else(|| find("song")) {
        out.push(("Songs", i + 1));
    }
    if let Some(i) = find("album") {
        out.push(("Albums", i + 1));
    }
    if let Some(i) = find("single") {
        out.push(("Singles", i + 1));
    }
    out
}

/// Feed-row key of shelf row `row` (see `browse::view`'s virtual rows).
pub fn row_key(row: usize) -> String {
    format!("row-{row}")
}

fn jump_chip(app: &App, label: &'static str, row_index: usize) -> El {
    let t = &app.theme;
    row()
        .key(format!("artist-jump-{}", label.to_lowercase()))
        .h(34.0)
        .px(14.0)
        .center_y()
        .radius(sz::R_PILL)
        .border(1.0, t.border)
        .hover(t.hover)
        .press_scale(0.95)
        .role("button")
        .label(format!("Jump to {label}"))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |_s: &mut App, tx: &mut rune::Tx| {
            // Bring the shelf in (a virtual row may not be mounted yet), then land its
            // heading just under the top bar.
            tx.scroll_into_view_in("feed-rows", row_key(row_index));
        })
        .child(text(label).font(ty::SMALL_STRONG).color(t.text))
}

/// Shelves that the channel, artist and search pages draw their own way. `None` leaves the
/// shelf to the ordinary carousel.
pub fn special_shelf(
    app: &App,
    route: &FeedRoute,
    list: &[Shelf],
    index: usize,
    width: f32,
) -> Option<El> {
    let shelf = list.get(index)?;
    if route.tab == Tab::Music && is_people(shelf) && shelf.title != "Top result" {
        return Some(circles(app, route, shelf, width));
    }
    if is_artist(route) && shelf.songs() {
        // Only the first songs shelf becomes Top songs; later ones (Singles) stay carousels.
        let first_songs = list.iter().position(Shelf::songs) == Some(index);
        if first_songs {
            return Some(top_songs(app, route, shelf, width));
        }
    }
    crate::ui::search_view::special_shelf(app, route, list, index, width)
}

/// An artist's Top songs: a heading and the first five as track rows.
fn top_songs(app: &App, route: &FeedRoute, shelf: &Shelf, width: f32) -> El {
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let siblings = Rc::new(shelf.items.clone());
    let rows: Vec<Media> = shelf.items.iter().take(TOP_SONGS).map(plays_row).collect();
    let cols = widgets::track_cols_for(inner, widgets::any_plays(&rows));
    // The heading and its "Show all" span the table's own width, so the action sits above
    // the table's right edge rather than at the page's.
    let mut head = row()
        .key("top-songs-head")
        .w(cols.row + sz::PAGE_PAD * 2.0 - 10.0)
        .px(sz::PAGE_PAD)
        .h(40.0)
        .center_y()
        .child(text("Top songs").font(ty::SHELF).color(t.text))
        .child(spacer());
    if shelf.items.len() > TOP_SONGS {
        let (k, title) = (shelves::open_key(route), shelf.title.clone());
        head = head.child(
            button(t, "Show all", None, Kind::Ghost)
                .key("top-songs-all")
                .on_press(move |s: &mut App| {
                    s.scratch.insert(k.clone(), title.clone());
                }),
        );
    }
    let mut list = col().w_full().px(sz::PAGE_PAD - 10.0);
    for (i, (m, row_m)) in shelf.items.iter().zip(&rows).enumerate() {
        let (media, sib, tab) = (m.clone(), siblings.clone(), route.tab);
        list = list.child(
            widgets::track_row_in(
                app,
                row_m,
                i,
                &format!("top-song-{i}-{}", crate::ui::browse::short_hash(&m.url)),
                cols,
            )
            .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &sib))
            .cursor(rune::Cursor::Pointer),
        );
    }
    col()
        .key("top-songs")
        .w_full()
        .pb(30.0)
        .gap(8.0)
        .child(head)
        .child(list)
}

/// A Top songs row's copy of `m` whose second column says how often it was played, instead
/// of repeating the artist the whole page is about. Without a play count the column stays
/// empty.
fn plays_row(m: &Media) -> Media {
    let plays = if !m.views_text.is_empty() {
        m.views_text.replace(" views", " plays")
    } else {
        m.view_count
            .map(|n| format!("{} plays", count(n)))
            .unwrap_or_default()
    };
    Media {
        creator: plays,
        views_text: String::new(),
        view_count: None,
        published_text: String::new(),
        upload_date: None,
        section: String::new(),
        ..m.clone()
    }
}

/// True for a shelf of artists or channels, drawn as round portraits.
fn is_people(shelf: &Shelf) -> bool {
    !shelf.items.is_empty()
        && shelf
            .items
            .iter()
            .all(|m| matches!(m.kind, MediaKind::Artist | MediaKind::Channel))
}

/// Narrowest a portrait gets before the row drops a column, and the largest it grows.
const CIRCLE_MIN: f32 = 136.0;
const CIRCLE_MAX: f32 = 160.0;
const CIRCLE_GAP: f32 = 24.0;

/// Artists as YouTube Music lists them: round portraits (no media badges) with the name
/// centred underneath, one row that fills the width, and "Show all" for the rest.
fn circles(app: &App, route: &FeedRoute, shelf: &Shelf, width: f32) -> El {
    let t = &app.theme;
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    let cols = ((inner + CIRCLE_GAP) / (CIRCLE_MIN + CIRCLE_GAP))
        .floor()
        .max(1.0) as usize;
    let d = ((inner - CIRCLE_GAP * (cols as f32 - 1.0)) / cols as f32).min(CIRCLE_MAX);
    let open_key = format!("{}#people:{}", shelves::open_key(route), shelf.title);
    let open = app.scratch.contains_key(&open_key);
    let shown = if open { shelf.items.len() } else { cols };
    let slug = crate::ui::browse::short_hash(&shelf.title);
    let mut head = row()
        .key(format!("people-head-{slug}"))
        .w_full()
        .px(sz::PAGE_PAD)
        .h(40.0)
        .center_y()
        .child(text(&shelf.title).font(ty::SHELF).color(t.text))
        .child(spacer());
    if shelf.items.len() > cols {
        let k = open_key.clone();
        head = head.child(
            button(
                t,
                if open { "Show less" } else { "Show all" },
                None,
                Kind::Ghost,
            )
            .key(format!("people-all-{slug}"))
            .on_press(move |s: &mut App| {
                if s.scratch.remove(&k).is_none() {
                    s.scratch.insert(k.clone(), String::new());
                }
            }),
        );
    }
    let siblings = Rc::new(shelf.items.clone());
    let mut grid = col().w_full().px(sz::PAGE_PAD).gap(22.0);
    for chunk in shelf.items[..shown.min(shelf.items.len())].chunks(cols) {
        let mut r = row().gap(CIRCLE_GAP).items_start();
        for m in chunk {
            r = r.child(circle_tile(app, route, m, &siblings, d));
        }
        grid = grid.child(r);
    }
    col()
        .key(format!("people-{slug}"))
        .w_full()
        .pb(30.0)
        .gap(12.0)
        .child(head)
        .child(grid)
}

fn circle_tile(app: &App, route: &FeedRoute, m: &Media, siblings: &Rc<Vec<Media>>, d: f32) -> El {
    let t = &app.theme;
    let url = if m.channel_thumbnail.is_empty() {
        thumb_url(m, Size::SQUARE)
    } else {
        m.channel_thumbnail.clone()
    };
    let size = if m.channel_thumbnail.is_empty() {
        Size::SQUARE
    } else {
        Size::AVATAR
    };
    let mut face = el()
        .size(d, d)
        .radius(d / 2.0)
        .clip_rounded(d / 2.0)
        .fill(t.raised);
    face = match app.images.get(&url, size).filter(|_| app.config.thumbnails) {
        Some(img) => face.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), SurfaceFit::Fill),
        ),
        None => face.child(widgets::art_fallback(t, m, 32.0)),
    };
    // A soft veil on hover, kept inside the circle.
    face = face.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.18))
            .group_opacity(0.0, 1.0)
            .inert(),
    );
    let (media, sib, tab) = (m.clone(), siblings.clone(), route.tab);
    col()
        .key(format!("person-{}", crate::ui::browse::short_hash(&m.url)))
        .w(d)
        .gap(10.0)
        .items_center()
        .hover_group()
        .role("listitem")
        .label(m.title.as_str())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &sib))
        .child(face)
        .child(
            text(&m.title)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .max_lines(2)
                .align(rune::Align::Center),
        )
        .child(
            text(if m.kind == MediaKind::Channel {
                "Channel"
            } else {
                "Artist"
            })
            .font(ty::SMALL)
            .color(t.muted),
        )
}

/// ⋮ for an artist or channel page: copy or open its link.
fn link_menu(app: &App, route: &FeedRoute, key: &str) -> El {
    let t = &app.theme;
    let link = crate::ui::browse::collection_url(route);
    let items = vec![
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
    let key = key.to_owned();
    widgets::icon_pill(t, &ic::MORE, "More")
        .key(key.clone())
        .on_press(move |s: &mut App| widgets::open_menu(s, key.clone(), items.clone()))
}
