//! The watch page: the stage (video, or the music stage for audio), details, and up next.

use rune::{
    Align, Color, Cx, El, Icon, Link, ScrollSpec, Side, Span, Transition, Tx, col, el, icon, row,
    spacer, text,
};
use vidcue_core::{Media, MediaKind};

use crate::app::{App, Route, Tab};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::session::{self, Source};
use crate::theme::{sz, ty};
use crate::ui::watch_controls;
use crate::ui::widgets::{self, Kind, button};

/// The side panel beside a video, as YouTube's up-next column.
const VIDEO_SIDE_W: f32 = 380.0;

/// Collapse Now Playing back to the page it came from.
static CHEVRON_DOWN: Icon = Icon {
    name: "vc-np-chevron-down",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></g>"#,
};

/// Show or hide the side panel.
static PANEL_RIGHT: Icon = Icon {
    name: "vc-np-panel",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/></g>"#,
};

/// Scratch key: the Now Playing style menu is open.
const STYLE_MENU: &str = "np-style-menu";

/// What the Now Playing side panel shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    UpNext,
    Lyrics,
    Chapters,
}

const PANEL_KEY: &str = "np-panel";

fn panel(app: &App, now: &session::Now) -> Panel {
    if now.is_music() && app.prefs.show_lyrics {
        return Panel::Lyrics;
    }
    match app.scratch.get(PANEL_KEY).map(String::as_str) {
        Some("chapters") if !now.media.chapters.is_empty() => Panel::Chapters,
        _ => Panel::UpNext,
    }
}

fn set_panel(s: &mut App, to: Panel) {
    let lyrics = to == Panel::Lyrics;
    if s.prefs.show_lyrics != lyrics {
        s.edit_prefs(|p| p.show_lyrics = lyrics);
    }
    if lyrics {
        crate::lyrics::load(s, false);
    }
    if to == Panel::Chapters {
        s.scratch.insert(PANEL_KEY.into(), "chapters".into());
    } else {
        s.scratch.remove(PANEL_KEY);
    }
}

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let p = &app.player;
    let Some(now) = &p.now else {
        return col()
            .w_full()
            .h_full()
            .pt(sz::TOPBAR)
            .center()
            .child(widgets::empty_state(
                t,
                &ic::PLAY,
                "Nothing is playing",
                "Pick a video, song or station to start.",
            ));
    };
    let [win_w, win_h] = cx.layout_size("watch-page").unwrap_or([1200.0, 800.0]);

    if p.fullscreen {
        let (w, h) = fit_16_9(win_w, win_h);
        let stage = if now.is_music() {
            crate::ui::music::stage(app, cx, win_w, win_h)
        } else {
            watch_controls::stage(app, cx, w, h)
        };
        return el()
            .key("watch-page")
            .w_full()
            .h_full()
            .fill(Color::BLACK)
            .center()
            .child(stage);
    }

    if now.is_music() {
        return immersive(app, cx, now, win_w, win_h);
    }

    // Wide windows: the video on the left and YouTube's up-next column on the right, which
    // the viewer can collapse to give the video the full width. Narrow windows and theatre
    // mode stack them.
    let split = win_w >= 1000.0 && !p.theater;
    let show_side = split && !p.side_hidden;
    let inset = sz::PANEL_INSET;
    let side_w = VIDEO_SIDE_W;
    let left_w = if show_side {
        win_w - side_w - inset - sz::PAGE_PAD - 24.0
    } else {
        win_w - sz::PAGE_PAD * 2.0
    };
    let room_h = win_h - sz::TOPBAR - inset;

    let max_stage_h = if p.theater {
        win_h - sz::TOPBAR - 40.0
    } else {
        (win_h - sz::TOPBAR - 150.0).max(320.0)
    };
    let (sw, sh) = fit_16_9(left_w, max_stage_h);
    let left = col()
        .w(left_w)
        .gap(18.0)
        .child(
            el().w_full()
                .items_center()
                .child(watch_controls::stage(app, cx, sw, sh)),
        )
        .child(details(app, now, split && p.side_hidden));

    let which = panel(app, now);
    if show_side {
        let body_h = room_h - inset - 56.0;
        let side = side_panel(
            app,
            cx,
            now,
            which,
            side_w,
            room_h - inset,
            body_h,
            Some(false),
        );
        let left_scroll = col()
            .key("watch-left")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(crate::ui::topbar::track(app))
            .child(
                col()
                    .w_full()
                    .pl(sz::PAGE_PAD)
                    .pt(sz::TOPBAR + 4.0)
                    .pb(80.0)
                    .child(left),
            );
        return el().key("watch-page").w_full().h_full().child(
            row().w_full().h_full().gap(24.0).child(left_scroll).child(
                el().key("watch-side")
                    .pt(sz::TOPBAR)
                    .pr(inset)
                    .pb(inset)
                    .child(side),
            ),
        );
    }
    let mut page = col()
        .w_full()
        .px(sz::PAGE_PAD)
        .pt(sz::TOPBAR + 4.0)
        .pb(80.0)
        .gap(28.0)
        .child(left);
    if !split {
        page = page.child(side_panel(app, cx, now, which, left_w, 640.0, 560.0, None));
    }
    col()
        .key("watch-page")
        .w_full()
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
        .child(page)
}

/// Shows or hides the side panel: a column on wide windows, a drawer on narrow ones.
fn toggle_side(s: &mut App, narrow: bool) {
    if narrow {
        s.player.side_drawer = !s.player.side_drawer;
    } else {
        s.player.side_hidden = !s.player.side_hidden;
    }
}

/// Music Now Playing: a full-window layer over the artwork's blurred wash. The visual sits
/// above the title, actions and transport as one block; Up next and Lyrics float on the right
/// (a drawer on narrow windows). The chevron, or Escape, collapses back to the capsule.
fn immersive(app: &App, cx: &mut Cx<App>, now: &session::Now, w: f32, h: f32) -> El {
    let t = &app.theme;
    let p = &app.player;
    let narrow = w < 1100.0;
    let side_w = (w * 0.3).clamp(360.0, 440.0);
    let show_side = !narrow && !p.side_hidden;
    let drawer = narrow && p.side_drawer;
    let (pad, top) = (32.0, 68.0);
    let drawer_w = (w * 0.42).clamp(320.0, 400.0);
    // The drawer sits beside the block rather than over it, so the transport stays in reach.
    let left_w = if show_side {
        w - side_w - pad * 3.0
    } else if drawer {
        w - drawer_w - 12.0 - pad * 2.0
    } else {
        w - pad * 2.0
    };
    let room_h = h - top - pad;
    let which = panel(app, now);
    let panel_open = show_side || drawer;
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    let lyrics_on = panel_open && which == Panel::Lyrics;
    let upnext_on = panel_open && which != Panel::Lyrics;
    let toggle = |glyph: &'static Icon, label: &str, on: bool| {
        widgets::overlay_button(glyph, label, 38.0)
            .role("switch")
            .checked(on)
            .opacity(if on { 1.0 } else { 0.62 })
            .fill(if on {
                Color::WHITE.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
    };
    let tail = row()
        .gap(6.0)
        .center_y()
        .child(
            toggle(&ic::LYRICS, "Lyrics", lyrics_on)
                .key("np-lyrics")
                .on_press(move |s: &mut App| {
                    if lyrics_on {
                        toggle_side(s, narrow);
                    } else {
                        set_panel(s, Panel::Lyrics);
                        reveal_side(s, narrow);
                    }
                }),
        )
        .child(
            toggle(&ic::QUEUE, "Up next", upnext_on)
                .key("np-upnext")
                .on_press(move |s: &mut App| {
                    if upnext_on {
                        toggle_side(s, narrow);
                    } else {
                        set_panel(s, Panel::UpNext);
                        reveal_side(s, narrow);
                    }
                }),
        );
    let block = crate::ui::music::immersive(app, left_w, room_h, music_actions(app, now), tail);

    let top_bar = row()
        .key("np-top")
        .pin(
            Some(0.0),
            Some(0.0),
            Some(if drawer { drawer_w + 12.0 } else { 0.0 }),
            None,
        )
        .h(top)
        .px(20.0)
        .gap(6.0)
        .center_y()
        .child(
            widgets::overlay_button(&CHEVRON_DOWN, "Close Now Playing (Esc)", 42.0)
                .key("np-close")
                .on_press(|s: &mut App| {
                    s.player.side_drawer = false;
                    s.go_back();
                }),
        )
        .child(spacer())
        .child(
            widgets::overlay_button(&ic::PALETTE, "Player style", 40.0)
                .key("np-style")
                .on_press(|s: &mut App| {
                    if s.scratch.remove(STYLE_MENU).is_none() {
                        s.scratch.insert(STYLE_MENU.into(), "1".into());
                    }
                }),
        )
        .child(
            widgets::overlay_button(&ic::FULLSCREEN, "Full screen (f)", 40.0).on_press_tx(
                |s: &mut App, tx: &mut Tx| {
                    s.player.fullscreen = true;
                    tx.toggle_full_screen();
                },
            ),
        );

    let mut body = row()
        .key("np-body")
        .pin(Some(pad), Some(top), Some(pad), Some(pad))
        .gap(pad)
        .justify_start()
        .child(el().w(left_w).h_full().center().child(block));
    if show_side {
        body = body.child(side_panel(
            app,
            cx,
            now,
            which,
            side_w,
            room_h,
            room_h - 57.0,
            Some(false),
        ));
    }

    let mut root = el()
        .key("watch-page")
        .w_full()
        .h_full()
        .fill(Color::BLACK)
        .child(fill_all(crate::ui::music::backdrop(app, now, w, h)))
        .child(body)
        .child(top_bar);
    if drawer {
        let dh = h - 24.0;
        root = root.child(
            el().key("np-drawer")
                .pin(None, Some(12.0), Some(12.0), Some(12.0))
                .shadow(18.0, 48.0, Color::BLACK.alpha(0.5))
                .radius(sz::R_SIDEBAR)
                .transition(Transition::offset(40.0, 0.0).combined(Transition::opacity()))
                .child(side_panel(
                    app,
                    cx,
                    now,
                    which,
                    drawer_w,
                    dh,
                    dh - 57.0,
                    Some(true),
                )),
        );
    }
    if app.scratch.contains_key(STYLE_MENU) {
        root = root.child(style_menu(app));
    }
    let _ = t;
    root
}

/// Opens the side panel if it is closed.
fn reveal_side(s: &mut App, narrow: bool) {
    if narrow {
        s.player.side_drawer = true;
    } else {
        s.player.side_hidden = false;
    }
}

/// The visual styles, anchored under the palette button.
fn style_menu(app: &App) -> El {
    let t = &app.theme;
    let mut list = col()
        .key("np-style-list")
        .w(220.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.92))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("menu")
        .focus_group();
    for (label, value, on) in crate::ui::music::styles(app) {
        list = list.child(
            row()
                .key(format!("np-style-{label}"))
                .h(36.0)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_SM)
                .hover(t.hover)
                .focus_highlight(t.hover)
                .role("menuitemradio")
                .checked(on)
                .cursor(rune::Cursor::Pointer)
                .child(
                    text(format!("{label} player"))
                        .font(ty::BODY)
                        .color(t.text)
                        .grow(1.0),
                )
                .child(if on {
                    icon(&ic::CHECK, 15.0).color(t.accent)
                } else {
                    el()
                })
                .on_press(move |s: &mut App| {
                    let v = value.clone();
                    s.edit_config(|c| c.music_player_style = v);
                    s.scratch.remove(STYLE_MENU);
                }),
        );
    }
    list.anchored("np-style", Side::Bottom, Align::End, 6.0)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .modal(true, |s: &mut App| {
            s.scratch.remove(STYLE_MENU);
        })
}

/// The floating Now Playing panel: tabs, then the chosen list. `closable` adds the hide button
/// (`Some(narrow)`: a drawer on narrow windows, a column otherwise).
#[allow(clippy::too_many_arguments)]
fn side_panel(
    app: &App,
    cx: &mut Cx<App>,
    now: &session::Now,
    which: Panel,
    w: f32,
    h: f32,
    body_h: f32,
    closable: Option<bool>,
) -> El {
    let t = &app.theme;
    let mut tabs = row()
        .key("np-tabs")
        .w_full()
        .h(56.0)
        .px(20.0)
        .gap(22.0)
        .center_y()
        .role("tablist");
    let mut options = vec![(Panel::UpNext, "Up next")];
    if now.is_music() {
        options.push((Panel::Lyrics, "Lyrics"));
    }
    if !now.media.chapters.is_empty() {
        options.push((Panel::Chapters, "Chapters"));
    }
    for (p, label) in options {
        let on = p == which;
        tabs = tabs.child(
            col()
                .key(format!("np-tab-{label}"))
                .h_full()
                .justify_center()
                .role("tab")
                .label(label)
                .checked(on)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| set_panel(s, p))
                .child(
                    text(label)
                        .font(ty::BODY_STRONG)
                        .color(if on { t.text } else { t.muted }),
                )
                .child(
                    el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                        .h(2.0)
                        .radius(1.0)
                        .fill(if on { t.text } else { Color::TRANSPARENT }),
                ),
        );
    }
    if let Some(narrow) = closable {
        tabs = tabs.child(spacer()).child(
            widgets::icon_button(t, &PANEL_RIGHT, "Hide panel", 34.0)
                .key("np-hide")
                .on_press(move |s: &mut App| toggle_side(s, narrow)),
        );
    }
    let inner_w = w - 24.0;
    let music = now.is_music();
    let body: El = match which {
        Panel::Lyrics => el().w_full().grow(1.0).min_h(0.0).px(16.0).pb(12.0).child(
            crate::ui::lyrics_panel::view(app, cx, inner_w - 8.0, body_h - 12.0),
        ),
        Panel::Chapters => scroll_body(chapters(app, &now.media, inner_w)),
        Panel::UpNext => scroll_body(up_next(app, inner_w)),
    };
    // Over the artwork wash the panel is frosted, so the colour carries through.
    let fill = if music { t.panel.alpha(0.78) } else { t.panel };
    col()
        .key("np-panel")
        .w(w)
        .h(h)
        .radius(sz::R_SIDEBAR)
        .clip_rounded(sz::R_SIDEBAR)
        .fill(fill)
        .backdrop_blur(if music { 30.0 } else { 0.0 })
        .border(1.0, t.hairline)
        .child(tabs)
        .child(el().h(1.0).w_full().fill(t.hairline))
        .child(body)
}

fn scroll_body(content: El) -> El {
    col()
        .key("np-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(18.0)
        .child(el().w_full().px(12.0).pt(10.0).pb(16.0).child(content))
}

/// Save, download, queue and share for a song or station, as icons under the stage.
fn music_actions(app: &App, now: &session::Now) -> El {
    let t = &app.theme;
    let m = &now.media;
    let saved = app.saved_urls.contains(&m.url);
    let (save_m, q_m, dl_m, link) = (m.clone(), m.clone(), m.clone(), m.url.clone());
    let mut r = row().gap(4.0).center_y();
    let mut save = widgets::icon_button(
        t,
        if saved {
            &ic::BOOKMARK_FILLED
        } else {
            &ic::BOOKMARK
        },
        if saved { "Saved" } else { "Save" },
        40.0,
    )
    .key("watch-save")
    .on_press(move |s: &mut App| s.toggle_saved(&save_m));
    if let Some(t0) = crate::fx::burst_at(app, &format!("save-{}", m.url)) {
        save = save.child(
            crate::fx::sparkles(t0, 22)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(sz::R_PILL),
        );
    }
    r = r.child(save);
    if now.source != Source::Radio && !now.live && !matches!(now.source, Source::Movie(_)) {
        r = r.child(
            widgets::icon_button(t, &ic::DOWNLOAD, "Download", 40.0).on_press(
                move |s: &mut App| {
                    crate::downloads::add(s, &dl_m, s.player.now.as_ref().is_some_and(|n| n.audio))
                },
            ),
        );
    }
    r = r
        .child(
            widgets::icon_button(t, &ic::QUEUE, "Add to queue", 40.0)
                .on_press(move |s: &mut App| s.enqueue(&q_m)),
        )
        .child(
            widgets::icon_button(t, &ic::LINK, "Copy link", 40.0).on_press_tx(
                move |s: &mut App, tx: &mut Tx| {
                    tx.copy(link.clone());
                    s.toast(crate::app::ToastKind::Success, "Link copied");
                },
            ),
        );
    if !m.channel_id.is_empty() {
        let media = m.clone();
        r = r.child(
            widgets::icon_button(t, &ic::USER, "Go to artist", 40.0)
                .on_press(move |s: &mut App| s.open_channel(Tab::Music, &media)),
        );
    }
    r
}

fn chapters(app: &App, m: &Media, w: f32) -> El {
    let t = &app.theme;
    let mut ch = col().w(w).gap(2.0);
    let now_t = app.player.snap.time;
    let current = m.chapters.iter().rposition(|c| c.start <= now_t);
    for (i, chap) in m.chapters.iter().enumerate().take(200) {
        let at = chap.start;
        let on = current == Some(i);
        ch = ch.child(
            row()
                .key(format!("chap-{i}"))
                .label(format!("Chapter {}: {}", i + 1, chap.title))
                .w_full()
                .h(44.0)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_MD)
                .fill(if on { t.hover } else { Color::TRANSPARENT })
                .hover(t.hover)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| s.player.seek_to(at, true))
                .child(
                    text(crate::player::mpv::clock(at))
                        .font(ty::NUM)
                        .color(if on { t.accent } else { t.muted })
                        .w(56.0),
                )
                .child(
                    text(&chap.title)
                        .font(if on { ty::BODY_STRONG } else { ty::BODY })
                        .color(t.text)
                        .truncate(),
                ),
        );
    }
    ch
}

fn fit_16_9(w: f32, h: f32) -> (f32, f32) {
    let (mut sw, mut sh) = (w, w * 9.0 / 16.0);
    if sh > h {
        sh = h;
        sw = h * 16.0 / 9.0;
    }
    (sw.floor(), sh.floor())
}

fn details(app: &App, now: &session::Now, panel_hidden: bool) -> El {
    let t = &app.theme;
    let m = &now.media;
    let mut c = col().gap(14.0).w_full();
    c = c.child(
        text(&m.title)
            .font(ty::H1)
            .color(t.text)
            .max_lines(3)
            .selectable(true),
    );

    // Channel and actions.
    let mut channel = row().gap(12.0).center_y();
    let avatar_url = m.channel_thumbnail.clone();
    let avatar = if let Some(img) = app.images.get(&avatar_url, Size::AVATAR) {
        el().size(42.0, 42.0)
            .radius(21.0)
            .clip_rounded(21.0)
            .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
    } else {
        el().size(42.0, 42.0)
            .radius(21.0)
            .fill(t.accent_soft)
            .center()
            .child(
                text(
                    m.creator
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_default(),
                )
                .font(ty::TITLE)
                .color(t.accent),
            )
    };
    let subs = now.details["subscribers_text"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            m.channel_follower_count
                .map(|n| format!("{} subscribers", widgets::count(n)))
        });
    let mut who = col().gap(2.0).child(
        text(if m.creator.is_empty() {
            "Unknown creator"
        } else {
            &m.creator
        })
        .font(ty::BODY_STRONG)
        .color(t.text),
    );
    if let Some(s) = subs {
        who = who.child(text(s).font(ty::SMALL).color(t.muted));
    }
    channel = channel.child(avatar).child(who);
    if !m.channel_id.is_empty() {
        let media = m.clone();
        channel = channel.child(button(t, "Channel", None, Kind::Secondary).on_press(
            move |s: &mut App| {
                let tab = if media.kind == MediaKind::Song {
                    Tab::Music
                } else {
                    Tab::Home
                };
                s.open_channel(tab, &media)
            },
        ));
    }

    let saved = app.saved_urls.contains(&m.url);
    let (save_m, q_m, dl_m, link) = (m.clone(), m.clone(), m.clone(), m.url.clone());
    let save_key = format!("save-{}", m.url);
    let mut save = button(
        t,
        if saved { "Saved" } else { "Save" },
        Some(if saved {
            &ic::BOOKMARK_FILLED
        } else {
            &ic::BOOKMARK
        }),
        Kind::Secondary,
    )
    .key("watch-save")
    .on_press(move |s: &mut App| s.toggle_saved(&save_m));
    if let Some(t0) = crate::fx::burst_at(app, &save_key) {
        save = save.child(
            crate::fx::sparkles(t0, 22)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(sz::R_PILL),
        );
    }
    let mut actions = row().gap(8.0).center_y().child(save);
    if now.source != Source::Radio && !now.live && !matches!(now.source, Source::Movie(_)) {
        actions = actions.child(
            button(t, "Download", Some(&ic::DOWNLOAD), Kind::Secondary).on_press(
                move |s: &mut App| {
                    crate::downloads::add(s, &dl_m, s.player.now.as_ref().is_some_and(|n| n.audio))
                },
            ),
        );
    }
    actions = actions.child(
        button(t, "Queue", Some(&ic::QUEUE), Kind::Ghost)
            .on_press(move |s: &mut App| s.enqueue(&q_m)),
    );
    if now.is_music() {
        actions = actions.child(
            button(
                t,
                "Lyrics",
                Some(&ic::LYRICS),
                if app.prefs.show_lyrics {
                    Kind::Secondary
                } else {
                    Kind::Ghost
                },
            )
            .on_press(|s: &mut App| {
                s.edit_prefs(|p| p.show_lyrics = !p.show_lyrics);
                crate::lyrics::load(s, false);
            }),
        );
    }
    actions = actions.child(
        widgets::icon_button(t, &ic::LINK, "Copy link", 38.0).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.copy(link.clone());
                s.toast(crate::app::ToastKind::Success, "Link copied");
            },
        ),
    );
    if panel_hidden {
        actions = actions.child(
            button(t, "Up next", Some(&PANEL_RIGHT), Kind::Secondary)
                .key("watch-show-side")
                .on_press(|s: &mut App| s.player.side_hidden = false),
        );
    }
    c = c.child(
        row()
            .w_full()
            .gap(16.0)
            .center_y()
            .flex_wrap()
            .child(channel)
            .child(spacer())
            .child(actions),
    );

    // Description card.
    let mut stats: Vec<String> = Vec::new();
    if !m.views_text.is_empty() {
        stats.push(m.views_text.clone());
    } else if let Some(v) = m.view_count {
        stats.push(format!("{} views", widgets::count(v)));
    }
    if let Some(p) = now.details["published_text"]
        .as_str()
        .or(Some(m.published_text.as_str()).filter(|s| !s.is_empty()))
    {
        stats.push(p.to_owned());
    }
    if let Some(l) = now.details["like_count"].as_u64().or(m.like_count) {
        stats.push(format!("{} likes", widgets::count(l)));
    }
    let mut card = col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .radius(sz::R_PANEL)
        .fill(t.surface);
    if !stats.is_empty() {
        card = card.child(text(stats.join(" · ")).font(ty::BODY_STRONG).color(t.text));
    }
    if !now.provenance.is_empty() {
        for line in &now.provenance {
            card = card.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(icon(&ic::INFO, 14.0).color(t.muted))
                    .child(text(line).font(ty::SMALL).color(t.muted)),
            );
        }
    }
    let open = app.scratch.contains_key("desc-open");
    if !m.description.is_empty() {
        card = card.child(description(app, &m.description, open));
        card = card.child(
            text(if open { "Show less" } else { "Show more" })
                .font(ty::SMALL_STRONG)
                .color(t.text)
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .on_press(|s: &mut App| {
                    if s.scratch.remove("desc-open").is_none() {
                        s.scratch.insert("desc-open".into(), "1".into());
                    }
                }),
        );
    }
    if m.description.is_empty() && stats.is_empty() && now.provenance.is_empty() {
        return c;
    }
    c.child(card.transition(Transition::opacity()))
}

/// Description text: URLs open in the browser, timestamps seek.
fn description(app: &App, raw: &str, open: bool) -> El {
    let t = &app.theme;
    let mut spans: Vec<Span> = Vec::new();
    let mut links: Vec<Link> = Vec::new();
    let text_ = raw
        .chars()
        .take(if open { 8000 } else { 360 })
        .collect::<String>();
    let mut offset = 0usize;
    for word in text_.split_inclusive(|c: char| c.is_whitespace()) {
        let w = word.trim_end();
        let start = offset;
        offset += word.len();
        if w.starts_with("http://") || w.starts_with("https://") {
            spans.push(Span::new(start, start + w.len()).color(t.accent));
            links.push(Link::new(start..start + w.len(), w));
        } else if is_timestamp(w) {
            spans.push(Span::new(start, start + w.len()).color(t.accent));
            links.push(Link::new(
                start..start + w.len(),
                format!("vidcue-seek:{}", parse_timestamp(w)),
            ));
        }
    }
    let shown = if !open && raw.chars().count() > 360 {
        format!("{text_}…")
    } else {
        text_
    };
    let mut el_ = rune::rich(shown, spans);
    for l in links {
        el_ = el_.link(l);
    }
    el_.font(ty::BODY)
        .color(t.muted)
        .wrap()
        .selectable(true)
        .on_link(|s: &mut App, url: &str, tx: &mut Tx| {
            if let Some(sec) = url.strip_prefix("vidcue-seek:") {
                if let Ok(sec) = sec.parse::<f64>() {
                    s.player.seek_to(sec, true);
                }
            } else {
                let _ = tx.open_url(url);
            }
        })
}

fn is_timestamp(w: &str) -> bool {
    let parts: Vec<&str> = w.split(':').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit()))
}

fn parse_timestamp(w: &str) -> f64 {
    w.split(':')
        .fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0))
}

fn up_next(app: &App, w: f32) -> El {
    let t = &app.theme;
    let p = &app.player;
    let mut c = col().key("up-next").w(w).gap(4.0);
    let autoplay = app.config.autoplay_related;
    let music = p.now.as_ref().is_some_and(|n| n.is_music());
    let mut head = row().w_full().pb(8.0).gap(6.0).center_y();
    // Songs have shuffle and repeat in their transport; videos get them here.
    if !music {
        let shuffle = p.shuffle;
        let (rglyph, rlabel, next) = match p.repeat {
            session::Repeat::Off => (&ic::REPEAT, "Repeat off", session::Repeat::All),
            session::Repeat::All => (&ic::REPEAT, "Repeat all", session::Repeat::One),
            session::Repeat::One => (&ic::REPEAT_ONE, "Repeat one", session::Repeat::Off),
        };
        let flag = |glyph: &'static Icon, label: &str, on: bool| {
            widgets::icon_button(t, glyph, label, 34.0)
                .role("switch")
                .checked(on)
                .fill(if on {
                    t.accent_soft
                } else {
                    Color::TRANSPARENT
                })
        };
        head = head
            .child(
                flag(&ic::SHUFFLE, "Shuffle", shuffle)
                    .on_press(move |s: &mut App| s.player.shuffle = !shuffle),
            )
            .child(
                flag(rglyph, rlabel, p.repeat != session::Repeat::Off)
                    .on_press(move |s: &mut App| s.player.repeat = next),
            );
    }
    c = c.child(
        head.child(spacer())
            .child(text("Autoplay").font(ty::SMALL).color(t.muted))
            .child(
                widgets::switch(t, "autoplay", autoplay)
                    .on_press(move |s: &mut App| s.edit_config(|c| c.autoplay_related = !autoplay)),
            ),
    );
    if !p.queue.is_empty() {
        c = c.child(
            text(format!("Your queue · {}", p.queue.len()))
                .font(ty::LABEL)
                .color(t.muted)
                .py(6.0),
        );
        for (i, m) in p.queue.iter().enumerate().take(30) {
            c = c.child(next_row(app, m, &format!("q-{i}"), true));
        }
    }
    let ctx = p.context_items();
    if !ctx.is_empty() {
        let label = if p.context["related"].as_bool().unwrap_or(false) {
            "Related"
        } else {
            "From this list"
        };
        c = c.child(text(label).font(ty::LABEL).color(t.muted).py(6.0));
        for (i, m) in ctx.iter().enumerate().take(40) {
            c = c.child(next_row(app, m, &format!("ctx-{i}"), false));
        }
    } else if p.queue.is_empty() {
        c = c.child(
            text(if autoplay {
                "Related videos will appear here."
            } else {
                "Turn on Autoplay, or add items to your queue."
            })
            .font(ty::SMALL)
            .color(t.muted)
            .py(10.0),
        );
    }
    c.child(
        button(t, "Open queue", Some(&ic::QUEUE), Kind::Ghost)
            .on_press(|s: &mut App| s.go_root(Route::Library(crate::app::LibraryTab::Queue))),
    )
}

/// An Up next row: artwork (16:9 for videos, square for music), a title on up to two lines
/// and the creator; the duration sits on a video's thumbnail and beside a song.
fn next_row(app: &App, m: &Media, key: &str, queued: bool) -> El {
    let t = &app.theme;
    let square = matches!(
        m.kind,
        MediaKind::Song | MediaKind::Album | MediaKind::Station | MediaKind::Artist
    );
    let (aw, ah) = if square { (56.0, 56.0) } else { (112.0, 63.0) };
    let size = if square { Size::SQUARE } else { Size::CARD };
    let mut art = el()
        .w(aw)
        .h(ah)
        .radius(sz::R_SM)
        .clip_rounded(sz::R_SM)
        .fill(t.raised);
    if let Some(img) = app
        .images
        .get(&thumb_url(m, size), size)
        .filter(|_| app.config.thumbnails)
    {
        art = art.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
        );
    }
    let duration = widgets::duration_text(m);
    if !square && let Some(d) = &duration {
        art = art.child(
            el().pin(None, None, Some(4.0), Some(4.0))
                .px(4.0)
                .py(1.0)
                .radius(4.0)
                .fill(Color::BLACK.alpha(0.78))
                .child(text(d).font(ty::BADGE).color(Color::WHITE)),
        );
    }
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(if playing { t.accent } else { t.text })
            .wrap()
            .max_lines(2),
    );
    if !m.creator.is_empty() {
        words = words.child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    let more_key = format!("{key}-more");
    let menu_items = widgets::media_menu(app, m);
    let mut r = row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w_full()
        .px(8.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .hover_group()
        .fill(if playing {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .child(art)
        .child(words);
    if square && let Some(d) = duration {
        r = r.child(text(d).font(ty::NUM).color(t.muted));
    }
    let r = r.child(
        el().key(more_key.clone())
            .size(30.0, 30.0)
            .radius(15.0)
            .center()
            .group_opacity(0.0, 1.0)
            .hover(t.hover)
            .role("button")
            .label("More actions")
            .on_press(move |s: &mut App| {
                widgets::open_menu(s, more_key.clone(), menu_items.clone())
            })
            .child(icon(&ic::MORE, 16.0).color(t.muted)),
    );
    let media = m.clone();
    r.cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| session::play_next_item(s, media.clone(), queued))
        .transition(Transition::offset(12.0, 0.0).combined(Transition::opacity()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_in_descriptions_seek() {
        assert!(is_timestamp("1:23"));
        assert!(is_timestamp("01:02:03"));
        assert!(!is_timestamp("12:3456"));
        assert!(!is_timestamp("hello"));
        assert_eq!(parse_timestamp("1:02:03"), 3723.0);
    }

    #[test]
    fn stage_keeps_16_by_9_inside_the_room() {
        assert_eq!(fit_16_9(1600.0, 2000.0), (1600.0, 900.0));
        let (w, h) = fit_16_9(1600.0, 450.0);
        assert!((w / h - 16.0 / 9.0).abs() < 0.01 && h <= 450.0);
    }
}
