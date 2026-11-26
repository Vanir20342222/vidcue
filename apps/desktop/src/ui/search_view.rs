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

/// True on a video search (any filter), which lists results instead of a card grid.
pub fn is_video_search(route: &FeedRoute) -> bool {
    route.tab == Tab::Home && crate::feed::search_query(&route.request).is_some()
}

/// Thumbnail width of a result row for a page of `inner` width.
fn thumb_w(inner: f32) -> f32 {
    (inner * 0.36).clamp(240.0, 400.0)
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
        // A channel: avatar centred in the thumbnail column, then name, count and Follow.
        let d = (th * 0.8).min(136.0);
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
                    .font(ty::DISPLAY)
                    .color(t.accent),
            ),
        };
        let mut meta = Vec::new();
        if let Some(n) = m.channel_follower_count {
            meta.push(format!("{} subscribers", count(n)));
        }
        let id = m.browse_id.clone().unwrap_or_else(|| m.channel_id.clone());
        let following = app.library.local.following(&id);
        let (fid, ftitle, fthumb) = (id.clone(), m.title.clone(), m.channel_thumbnail.clone());
        let mut words = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(4.0)
            .child(text(&m.title).font(ty::H3).color(t.text).max_lines(1));
        if !meta.is_empty() {
            words = words.child(text(meta.join(" · ")).font(ty::SMALL).color(t.muted));
        }
        if !m.description.is_empty() {
            words = words.child(
                text(&m.description)
                    .font(ty::SMALL)
                    .color(t.faint)
                    .max_lines(2),
            );
        }
        let mut r = row()
            .key(key)
            .w_full()
            .px(sz::PAGE_PAD - 10.0)
            .center_y()
            .child(
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .padding(10.0)
                    .gap(20.0)
                    .center_y()
                    .radius(sz::R_CARD)
                    .hover(t.hover)
                    .role("listitem")
                    .label(m.title.as_str())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(open)
                    .child(el().w(tw).h(th).center().child(av))
                    .child(words),
            );
        if crate::ui::browse::is_channel_id(&id) {
            r = r.child(
                el().pl(12.0).pr(10.0).center().child(
                    button(
                        t,
                        if following { "Following" } else { "Follow" },
                        Some(if following { &ic::CHECK } else { &ic::PLUS }),
                        if following {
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
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .pt(2.0)
        .child(text(&m.title).font(ty::H3).color(t.text).max_lines(2));
    if !stats.is_empty() {
        words = words.child(text(stats.join(" · ")).font(ty::SMALL).color(t.muted));
    }
    if !m.creator.is_empty() {
        let initial: String = m.creator.chars().take(1).collect::<String>().to_uppercase();
        let face = match Some(m.channel_thumbnail.as_str())
            .filter(|u| !u.is_empty())
            .and_then(|u| app.images.get(u, Size::AVATAR))
        {
            Some(img) => el()
                .size(24.0, 24.0)
                .radius(12.0)
                .clip_rounded(12.0)
                .pixels_fit(img.pixels(), SurfaceFit::Fill),
            None => el()
                .size(24.0, 24.0)
                .radius(12.0)
                .fill(t.accent_soft)
                .center()
                .child(text(initial).font(ty::BADGE).color(t.accent)),
        };
        words = words.child(
            row()
                .gap(8.0)
                .pt(4.0)
                .center_y()
                .child(face)
                .child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1)),
        );
    }
    if !m.description.is_empty() {
        words = words.child(
            text(&m.description)
                .font(ty::SMALL)
                .color(t.faint)
                .max_lines(2)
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
            .padding(10.0)
            .gap(20.0)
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
        // On a wide page they are already beside the Top result (the Songs chip lists all);
        // on a narrow one they follow as a plain track list.
        return Some(rest_of_songs(app, route, shelf, width));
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
    let side_by_side = inner >= 860.0 && songs.is_some();
    let card_w = if side_by_side {
        (inner * 0.4).clamp(340.0, 480.0)
    } else {
        inner
    };
    let round = matches!(m.kind, MediaKind::Artist | MediaKind::Channel);
    let d = 132.0;
    let mut art = el()
        .size(d, d)
        .radius(if round { d / 2.0 } else { sz::R_CARD })
        .clip_rounded(if round { d / 2.0 } else { sz::R_CARD })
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
    let mut card = col()
        .key("top-result")
        .w(card_w)
        .padding(22.0)
        .gap(14.0)
        .radius(sz::R_PANEL)
        .clip_rounded(sz::R_PANEL)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .hover_group()
        .role("listitem")
        .label(m.title.as_str())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &sib));
    if let Some(sw) = swatch {
        let c = crate::theme::rgb((sw.0[0], sw.0[1], sw.0[2]));
        card = card.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .gradient(c.alpha(if t.dark { 0.38 } else { 0.22 }), c.alpha(0.0))
                .inert(),
        );
    }
    card = card
        .child(art)
        .child(
            col()
                .gap(4.0)
                .child(text(&m.title).font(ty::H1).color(t.text).max_lines(2))
                .child(
                    text(if m.creator.is_empty() || round {
                        kind.to_owned()
                    } else {
                        format!("{kind} · {}", m.creator)
                    })
                    .font(ty::BODY)
                    .color(t.muted),
                ),
        )
        .child(
            row().gap(10.0).pt(4.0).child(
                button(
                    t,
                    if round { "Open" } else { "Play" },
                    Some(if round { &ic::FORWARD } else { &ic::PLAY }),
                    Kind::Primary,
                )
                .key("top-result-open")
                .on_press(move |s: &mut App| {
                    crate::player::actions::open_item(s, tab, &media2, &sib2)
                }),
            ),
        );
    let mut r = row()
        .key("top-result-row")
        .w_full()
        .px(sz::PAGE_PAD)
        .pb(30.0)
        .gap(28.0)
        .items_start();
    let mut left = col()
        .gap(14.0)
        .child(heading(app, "Top result"))
        .child(card);
    if !side_by_side {
        left = left.w_full();
    }
    r = r.child(left);
    if side_by_side && let Some(songs) = songs {
        let list_w = inner - card_w - 28.0;
        let siblings = Rc::new(songs.items.clone());
        let mut list = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(14.0)
            .child(row().w_full().child(heading(app, "Songs")).child(spacer()));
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
                .on_press(move |st: &mut App| {
                    crate::player::actions::open_item(st, tab, &media, &sib)
                })
                .cursor(rune::Cursor::Pointer),
            );
        }
        list = list.child(rows);
        r = r.child(list);
    }
    r
}

/// The Songs shelf after a Top result: rows beyond those already beside it, as a track list.
fn rest_of_songs(app: &App, route: &FeedRoute, shelf: &Shelf, width: f32) -> El {
    let inner = (width - sz::PAGE_PAD * 2.0).max(320.0);
    // Beside the Top result when the page is wide enough; otherwise listed here.
    if inner >= 860.0 {
        return el().key("songs-rest");
    }
    let rest = shelf.items.iter().take(TOP_SONGS * 2);
    let siblings = Rc::new(shelf.items.clone());
    let tab = route.tab;
    let mut rows = col().w_full().px(sz::PAGE_PAD - 10.0);
    for (i, s) in rest.enumerate() {
        let (media, sib) = (s.clone(), siblings.clone());
        rows = rows.child(
            widgets::track_row(
                app,
                s,
                i,
                &format!("search-song-{i}-{}", crate::ui::browse::short_hash(&s.url)),
                inner,
            )
            .on_press(move |st: &mut App| crate::player::actions::open_item(st, tab, &media, &sib))
            .cursor(rune::Cursor::Pointer),
        );
    }
    col()
        .key("songs-rest")
        .w_full()
        .pb(30.0)
        .gap(8.0)
        .child(el().px(sz::PAGE_PAD).child(heading(app, "Songs")))
        .child(rows)
}

fn heading(app: &App, title: &str) -> El {
    el().h(40.0)
        .center_y()
        .child(text(title).font(ty::H2).color(app.theme.text))
}
