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
                .child(follow_button(app, route, &title, first))
                .child(
                    button(t, "Play all", Some(&ic::PLAY), Kind::Secondary)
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
                    widgets::icon_button(t, &ic::SHUFFLE, "Shuffle", 38.0).on_press(
                        move |s: &mut App| {
                            crate::player::actions::play_all(
                                s,
                                r2.tab,
                                r2.request.clone(),
                                &items2,
                                true,
                            )
                        },
                    ),
                ),
        );
    let wash = match first.and_then(|m| app.images.swatch(&thumb_url(m, Size::CARD))) {
        Some(s) => widgets::wash(t, s, -sz::TOPBAR - 20.0, 0.0),
        None => el(),
    };
    let tabs = row().key("channel-tabs").w_full().gap(28.0).pt(8.0).child(
        col()
            .gap(10.0)
            .child(text("Videos").font(ty::H3).color(t.text))
            .child(el().w_full().h(3.0).radius(1.5).fill(t.text)),
    );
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
            .child(tabs)
            .child(el().w_full().h(1.0).fill(t.hairline)),
    )
}

fn artist_hero(app: &App, route: &FeedRoute, state: &FeedState, width: f32) -> El {
    let t = &app.theme;
    let title = name(route, state);
    let first = state.items.first();
    let hero_h = if width >= 1100.0 { 360.0 } else { 300.0 };
    let reach = sz::TOPBAR + 20.0;
    // The artist's picture when the page carries one, else the lead song's artwork.
    let thumb = first
        .map(|m| m.channel_thumbnail.clone())
        .filter(|u| !u.is_empty());
    let picture = thumb
        .as_deref()
        .and_then(|u| app.images.get(u, Size::AVATAR))
        .or_else(|| first.and_then(|m| app.images.get(&thumb_url(m, Size::SQUARE), Size::SQUARE)));
    let mut bg = el()
        .key("artist-hero-bg")
        .pin(Some(0.0), Some(-reach), Some(0.0), None)
        .h(hero_h + reach)
        .clip_rounded(0.0)
        .fill(t.raised)
        .inert();
    match picture {
        Some(img) => {
            bg = bg.child(
                el().pin(Some(-40.0), Some(-120.0), Some(-40.0), Some(-120.0))
                    .pixels_fit(img.pixels(), SurfaceFit::Fill)
                    .blur(18.0)
                    .opacity(0.9),
            );
        }
        None => {
            if let Some(m) = first {
                bg = bg.child(widgets::art_fallback(t, m, 0.0));
            }
        }
    }
    // Fades into the page so the shelves below sit on plain background.
    bg = bg
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .gradient(Color::BLACK.alpha(0.0), Color::BLACK.alpha(0.35)),
        )
        .child(
            el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(hero_h * 0.55)
                .gradient(t.bg.alpha(0.0), t.bg),
        );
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
    let fg = if t.dark { t.text } else { Color::WHITE };
    let words = col()
        .w_full()
        .h(hero_h)
        .px(sz::PAGE_PAD)
        .pb(8.0)
        .gap(14.0)
        .justify_end()
        .child(text("Artist").font(ty::SMALL_STRONG).color(fg.alpha(0.8)))
        .child(
            text(&title)
                .font(if width >= 1100.0 {
                    ty::HERO
                } else {
                    ty::DISPLAY
                })
                .color(fg)
                .max_lines(1),
        )
        .child(
            row()
                .gap(10.0)
                .pt(6.0)
                .center_y()
                .child(
                    play_button(app)
                        .key("artist-play")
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
                        .key("artist-shuffle")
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
                .child(follow_button(app, route, &title, first)),
        );
    el().w_full().child(bg).child(words)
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
    let mut head = row()
        .key("top-songs-head")
        .w_full()
        .px(sz::PAGE_PAD)
        .h(40.0)
        .center_y()
        .child(text("Top songs").font(ty::H2).color(t.text))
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
    for (i, m) in shelf.items.iter().take(TOP_SONGS).enumerate() {
        let (media, sib, tab) = (m.clone(), siblings.clone(), route.tab);
        list = list.child(
            widgets::track_row(
                app,
                m,
                i,
                &format!("top-song-{i}-{}", crate::ui::browse::short_hash(&m.url)),
                inner,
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
