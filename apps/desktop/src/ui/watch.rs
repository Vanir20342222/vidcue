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
const VIDEO_SIDE_W: f32 = 420.0;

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

/// Add this song to the queue: a list with a plus, unlike the queue's own list glyph.
static QUEUE_ADD: Icon = Icon {
    name: "vc-np-queue-add",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h12M3 12h12M3 18h8M18 15v6M15 18h6"/></g>"#,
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
    // the viewer can collapse to give the video the full width. Compact windows and theatre
    // mode mount one responsive panel: a sheet over the page, opened from the labelled
    // "Up next" control in the actions row (shown whenever the column isn't on screen).
    let theater = p.theater;
    let split = win_w >= COMPACT_W && !theater;
    let show_side = split && !p.side_hidden;
    let sheet = !split && p.side_drawer;
    let inset = sz::PANEL_INSET;
    let room_h = win_h - sz::TOPBAR - inset;
    let which = panel(app, now);

    let page = if theater {
        // Theatre: a black band across the whole content width with the video centred in it,
        // as tall as leaves the title and the actions row on screen. The details and Up next
        // sit side by side under it on wide windows, stacked on narrow ones.
        let band_h = (win_h - sz::TOPBAR - 4.0 - 18.0 - THEATER_ROOM).max(240.0);
        let (sw, sh) = fit_16_9(win_w, band_h);
        let band = el()
            .key("watch-band")
            .w(win_w)
            .h(sh)
            .fill(Color::BLACK)
            .center()
            .child(watch_controls::stage(app, cx, sw, sh));
        // Up next is the sheet its control opens, never a second list under the details.
        let inner = (win_w - sz::PAGE_PAD * 2.0).min(1280.0);
        let below = col().w(inner).child(details(app, now, split, false));
        col()
            .w_full()
            .pt(sz::TOPBAR + 4.0)
            .pb(80.0)
            .gap(18.0)
            .items_center()
            .child(band)
            .child(below)
    } else {
        // The video is capped so the title, creator and actions row and the collapsed
        // description stay in the first view. With the column showing, the video and details
        // fill the room beside it; without it they recentre across the whole width.
        let left_w = if show_side {
            win_w - VIDEO_SIDE_W - inset - sz::PAGE_PAD - 24.0
        } else {
            win_w - sz::PAGE_PAD * 2.0
        };
        let max_stage_h = (win_h - sz::TOPBAR - 4.0 - 18.0 - DETAILS_ROOM).max(240.0);
        let (sw, sh) = fit_16_9(left_w, max_stage_h);
        // Details take the video's width, as on YouTube.
        let col_w = sw.max(left_w.min(640.0));
        let mut left = col().w(col_w).gap(18.0).child(
            el().w_full()
                .items_center()
                .child(watch_controls::stage(app, cx, sw, sh)),
        );
        // Compact: the one Up next trigger sits right under the video, previewing what plays
        // next, with Chapters beside it when the video has them.
        if !split {
            left = left.child(compact_up_next(app, now));
        }
        let left = left.child(details(app, now, split, !split));
        col()
            .w_full()
            .px(if show_side { 0.0 } else { sz::PAGE_PAD })
            .pl(sz::PAGE_PAD)
            .pt(sz::TOPBAR + 4.0)
            .pb(80.0)
            .gap(28.0)
            .items_center()
            .child(left)
    };
    let left_scroll = col()
        .key("watch-left")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
        .child(page);
    let mut body = row().w_full().h_full().gap(24.0).child(left_scroll);
    if show_side {
        body = body.child(
            el().key("watch-side")
                .pt(sz::TOPBAR)
                .pr(inset)
                .pb(inset)
                .child(side_panel(
                    app,
                    cx,
                    now,
                    which,
                    VIDEO_SIDE_W,
                    room_h - inset,
                    Mount::VideoColumn,
                )),
        );
    }
    let mut root = el().key("watch-page").w_full().h_full().child(body);
    if sheet {
        let sheet_w = (win_w - 24.0).min(VIDEO_SHEET_W);
        let close = |s: &mut App| s.player.side_drawer = false;
        root = root
            .child(
                el().key("watch-sheet-scrim")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(Color::BLACK.alpha(0.4))
                    .transition(Transition::opacity())
                    .on_press(close),
            )
            .child(
                el().key("watch-sheet")
                    .pin(None, Some(sz::TOPBAR), Some(inset), Some(inset))
                    .w(sheet_w)
                    .shadow(18.0, 48.0, Color::BLACK.alpha(0.45))
                    .radius(sz::R_SIDEBAR)
                    .transition(Transition::offset(32.0, 0.0).combined(Transition::opacity()))
                    .child(side_panel(
                        app,
                        cx,
                        now,
                        which,
                        sheet_w,
                        room_h - inset,
                        Mount::VideoSheet,
                    )),
            );
    }
    root
}

/// Below this window width the video page keeps only the Up next rail; its control opens the
/// panel as a sheet over the page.
pub const COMPACT_W: f32 = 1100.0;

/// The Up next sheet over a compact or theatre-mode video page.
const VIDEO_SHEET_W: f32 = 420.0;

/// Height kept under the video in the standard layout: a two-line title, the creator and
/// actions row, and the description card collapsed to two lines.
const DETAILS_ROOM: f32 = 262.0;

/// Height kept under the video in theatre mode: a two-line title and the actions row.
const THEATER_ROOM: f32 = 156.0;

/// Below this window width music Now Playing stacks its cover over the controls and opens Up
/// next and Lyrics as a sheet; from it, they sit in a column beside the block.
pub const NARROW_W: f32 = 1000.0;
/// Now Playing's panel never gets narrower than this; below it the panel becomes the sheet.
const PANEL_MIN_W: f32 = 340.0;

/// Shows or hides the side panel: a column on wide windows, a sheet on narrow ones.
fn toggle_side(s: &mut App, narrow: bool) {
    if narrow {
        s.player.side_drawer = !s.player.side_drawer;
    } else {
        s.player.side_hidden = !s.player.side_hidden;
    }
}

/// Music Now Playing: a full-window layer over the artwork's blurred wash. The visual sits
/// above the title, actions and transport as one block; Up next and Lyrics float on the right
/// (a drawer over the page on narrow windows). The chevron, or Escape, collapses back to the
/// capsule. The block is sized the same whatever the style or panel state, so its controls
/// never move when those change.
fn immersive(app: &App, cx: &mut Cx<App>, now: &session::Now, w: f32, h: f32) -> El {
    let p = &app.player;
    let (pad, top) = (32.0, 68.0);
    // One fixed split: the panel takes about 44% of the window (Up next and Lyrics alike), the
    // hero centres in the rest. Switching tabs never moves the artwork.
    // The hero keeps at least the room its title block and transport need; the panel takes
    // the rest (never under PANEL_MIN_W), so at 1000-1200 pt the current track wins.
    let side_w = (w * 0.44)
        .clamp(400.0, 660.0)
        .min(w - pad * 2.0 - crate::ui::music::INFO_MIN_W)
        .max(PANEL_MIN_W)
        .floor();
    // A column from 1000 pt; below that Up next and Lyrics open as a sheet over the cover.
    let narrow = w < NARROW_W;
    let show_side = !narrow && !p.side_hidden;
    let sheet = narrow && p.side_drawer;
    // The block is sized for the room left of the panel whether or not the panel shows, so
    // hiding it only recentres the block. Narrow windows stack a square cover over the
    // controls and give the block the whole width.
    let size_w = if narrow {
        w - pad * 2.0
    } else {
        w - side_w - pad * 2.0
    };
    let room_h = h - top - pad;
    let which = panel(app, now);
    let panel_w = side_w;
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    let compact = crate::ui::music::is_compact(size_w, !narrow);
    let block = crate::ui::music::immersive(
        app,
        size_w,
        room_h,
        music_actions(app, now, compact),
        !narrow,
    );

    let top_bar = row()
        .key("np-top")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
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

    // The hero (visual, title, actions, seek bar, transport) centres in the room left of the
    // panel; the panel runs from the top bar to the window's bottom-right corner.
    let mut body = el()
        .key("np-body")
        .pin(Some(0.0), Some(top), Some(0.0), Some(0.0));
    // With the narrow sheet open the big block steps aside for a compact player under the
    // sheet: the cover, title, seek bar and transport stay on screen, the volume slider waits.
    if !sheet {
        body = body.child(
            el().key("np-hero")
                .pin(
                    Some(0.0),
                    Some(0.0),
                    Some(if show_side { panel_w } else { 0.0 }),
                    Some(0.0),
                )
                .pb(pad * 0.5)
                .center()
                .child(block),
        );
    }
    if show_side {
        body = body.child(
            el().pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(panel_w)
                .child(side_panel(
                    app,
                    cx,
                    now,
                    which,
                    panel_w,
                    h - top,
                    Mount::Flush,
                )),
        );
    }

    let mut root = el()
        .key("watch-page")
        .w_full()
        .h_full()
        .fill(Color::BLACK)
        .child(fill_all(crate::ui::music::backdrop(app, now, w, h)))
        .child(body)
        .child(top_bar);
    if sheet {
        // A tall sheet from the top bar down to the mini player, sized to the window: Up next
        // and Lyrics get the whole height, and the top bar's toggle closes it.
        let mini = crate::ui::music::MINI_H;
        let sheet_w = (w - 24.0).min(640.0);
        let x = ((w - sheet_w) / 2.0).max(12.0);
        let gap = 12.0;
        let sheet_h = (h - top - mini - gap - 16.0).max(200.0);
        root = root
            .child(
                el().key("np-sheet")
                    .pin(Some(x), Some(top), None, None)
                    .w(sheet_w)
                    .h(sheet_h)
                    .radius(sz::R_SIDEBAR)
                    .clip_rounded(sz::R_SIDEBAR)
                    .fill(Color::BLACK.alpha(0.5))
                    .backdrop_blur(30.0)
                    .shadow(18.0, 48.0, Color::BLACK.alpha(0.5))
                    .transition(Transition::offset(0.0, 32.0).combined(Transition::opacity()))
                    .child(side_panel(
                        app,
                        cx,
                        now,
                        which,
                        sheet_w,
                        sheet_h,
                        Mount::Sheet,
                    )),
            )
            .child(
                el().pin(Some(x), None, None, Some(16.0))
                    .w(sheet_w)
                    .transition(Transition::offset(0.0, 16.0).combined(Transition::opacity()))
                    .child(crate::ui::music::mini_player(app, sheet_w)),
            );
    }
    if app.scratch.contains_key(STYLE_MENU) {
        root = root.child(style_menu(app));
    }
    root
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

/// The Now Playing panel: tabs, then the chosen list filling the rest, with "Open queue" as
/// its footer. `Mount::VideoColumn` adds a hide button, used beside a video; music has
/// its toggle in the top bar. Over the artwork wash it is frosted glass, not a card.
fn side_panel(
    app: &App,
    cx: &mut Cx<App>,
    now: &session::Now,
    which: Panel,
    w: f32,
    h: f32,
    mount: Mount,
) -> El {
    let t = &app.theme;
    let music = now.is_music();
    let mut tabs = row()
        .key("np-tabs")
        .w_full()
        .h(TABS_H)
        .px(20.0)
        .gap(22.0)
        .center_y()
        .role("tablist");
    let mut options = vec![(Panel::UpNext, "Up next")];
    if music {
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
                        .font(ty::TITLE)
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
    if mount == Mount::VideoColumn {
        tabs = tabs.child(spacer()).child(
            widgets::icon_button(t, &PANEL_RIGHT, "Hide Up next", 34.0)
                .key("np-hide")
                .on_press(move |s: &mut App| toggle_side(s, false)),
        );
    } else if mount == Mount::VideoSheet || mount == Mount::Sheet {
        tabs = tabs.child(spacer()).child(
            widgets::icon_button(t, &ic::CLOSE, "Close Up next (Esc)", 34.0)
                .key("np-sheet-close")
                .on_press(|s: &mut App| s.player.side_drawer = false),
        );
    }
    let inner_w = w - 24.0;
    let footer = which == Panel::UpNext;
    let body_h = h - TABS_H - 1.0 - if footer { FOOTER_H } else { 0.0 };
    let body: El = match which {
        Panel::Lyrics => el().w_full().grow(1.0).min_h(0.0).px(16.0).pb(12.0).child(
            crate::ui::lyrics_panel::view(app, cx, inner_w - 8.0, body_h - 12.0),
        ),
        Panel::Chapters => scroll_body(chapters(app, &now.media, inner_w)),
        Panel::UpNext => scroll_body(up_next(app, inner_w, music)),
    };
    let (fill, line) = if music {
        (t.panel.alpha(0.42), Color::WHITE.alpha(0.10))
    } else {
        (t.panel, t.hairline)
    };
    let mut c = col()
        .key("np-panel")
        .w(w)
        .h(h)
        .fill(fill)
        .backdrop_blur(if music { 40.0 } else { 0.0 });
    c = if mount == Mount::Flush {
        // Flush with the window's right and bottom edges: only the inner corner is rounded.
        let r = sz::R_SIDEBAR;
        c.corners([r, 0.0, 0.0, 0.0])
            .clip_corners([r, 0.0, 0.0, 0.0])
            .border_sides([1.0, 0.0, 0.0, 1.0], line)
    } else {
        c.radius(sz::R_SIDEBAR)
            .clip_rounded(sz::R_SIDEBAR)
            .border(1.0, line)
    };
    let c = c.child(tabs).child(el().h(1.0).w_full().fill(line));
    // No "Now playing" row here: wherever this panel shows, the playing item is already on
    // screen (the music hero, the video, or the narrow sheet's compact player). The capsule's
    // quick Up next, where nothing else shows it, pins one.
    let mut c = c.child(body);
    if footer {
        c = c.child(queue_footer(
            app,
            "np-footer",
            line,
            button(t, "Open queue", Some(&ic::QUEUE), Kind::Ghost)
                .on_press(|s: &mut App| s.go_root(Route::Library(crate::app::LibraryTab::Queue))),
        ));
    }
    c
}

/// The pinned foot of every Up next list: the way on to the Queue page, then the queue's
/// policy (shuffle and repeat for videos, whose transport has none; Autoplay for all), so
/// they stay put while the list scrolls above them.
fn queue_footer(app: &App, key: &str, line: Color, link: El) -> El {
    let t = &app.theme;
    let p = &app.player;
    let autoplay = app.config.autoplay_related;
    let music = p.now.as_ref().is_some_and(|n| n.is_music());
    let mut r = row()
        .key(key.to_owned())
        .w_full()
        .h(FOOTER_H)
        .pl(8.0)
        .pr(14.0)
        .gap(4.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], line)
        .child(link)
        .child(spacer());
    if !music {
        let shuffle = p.shuffle;
        let (rglyph, rlabel, next) = match p.repeat {
            session::Repeat::Off => (&ic::REPEAT, "Repeat off", session::Repeat::All),
            session::Repeat::All => (&ic::REPEAT, "Repeat all", session::Repeat::One),
            session::Repeat::One => (&ic::REPEAT_ONE, "Repeat one", session::Repeat::Off),
        };
        let flag = |glyph: &'static Icon, label: &str, on: bool| {
            widgets::icon_button(t, glyph, label, 32.0)
                .role("switch")
                .checked(on)
                .fill(if on {
                    t.accent_soft
                } else {
                    Color::TRANSPARENT
                })
        };
        r = r
            .child(
                flag(&ic::SHUFFLE, "Shuffle", shuffle)
                    .on_press(move |s: &mut App| s.player.shuffle = !shuffle),
            )
            .child(
                flag(rglyph, rlabel, p.repeat != session::Repeat::Off)
                    .on_press(move |s: &mut App| s.player.repeat = next),
            )
            .child(el().w(1.0).h(20.0).mx(6.0).fill(line));
    }
    r.child(
        row()
            .key("np-autoplay-switch")
            .gap(8.0)
            .center_y()
            .child(text("Autoplay").font(ty::SMALL_STRONG).color(if autoplay {
                t.text
            } else {
                t.muted
            }))
            .child(
                widgets::switch(t, "autoplay", autoplay)
                    .on_press(move |s: &mut App| s.edit_config(|c| c.autoplay_related = !autoplay)),
            ),
    )
}

/// Where the side panel sits: music Now Playing's column, the video page's collapsible column,
/// the sheet over a compact or theatre-mode video page, or the narrow music sheet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mount {
    /// Music Now Playing's column, flush with the window's right edge.
    Flush,
    VideoColumn,
    VideoSheet,
    Sheet,
}

const TABS_H: f32 = 56.0;
const FOOTER_H: f32 = 52.0;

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

/// Save to library: a heart, as YouTube Music's like. The engine has no like/rating op, so
/// the heart is Vidcue's own Save (Library → Saved).
pub static HEART: Icon = Icon {
    name: "vc-heart",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/></g>"#,
};

/// [`HEART`], filled: the item is saved.
pub static HEART_FILLED: Icon = Icon {
    name: "vc-heart-filled",
    view: 24.0,
    body: r#"<g fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/></g>"#,
};

/// The heart that saves `m` to the library, `d` pt across: filled in the accent once saved,
/// with the save sparkle. Used beside Now Playing's title and in the capsule.
pub fn heart_button(app: &App, m: &Media, d: f32, on_glass: bool) -> El {
    let t = &app.theme;
    let saved = app.saved_urls.contains(&m.url);
    let media = m.clone();
    let rest = if on_glass { Color::WHITE } else { t.text };
    let mut b = el()
        .size(d, d)
        .radius(d / 2.0)
        .center()
        .fill(if saved {
            t.accent.alpha(0.18)
        } else if on_glass {
            Color::WHITE.alpha(0.10)
        } else {
            Color::TRANSPARENT
        })
        .hover(if on_glass {
            Color::WHITE.alpha(0.2)
        } else {
            t.hover
        })
        .press_scale(0.9)
        .role("switch")
        .checked(saved)
        .label(if saved {
            "Saved to library"
        } else {
            "Save to library"
        })
        .help(if saved {
            "Remove from library"
        } else {
            "Save to library"
        })
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.toggle_saved(&media))
        .child(
            icon(
                if saved { &HEART_FILLED } else { &HEART },
                (d * 0.48).round(),
            )
            .color(if saved { t.accent } else { rest }),
        );
    if let Some(t0) = crate::fx::burst_at(app, &format!("save-{}", m.url)) {
        b = b.child(
            crate::fx::sparkles(t0, 22)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(sz::R_PILL),
        );
    }
    b
}

/// Beside a song's or station's title: the heart (Save to library) on its own, then download,
/// add to queue, copy link and the artist as smaller icons. A `compact` hero keeps the heart
/// and folds the rest into "…", so the title has the room.
fn music_actions(app: &App, now: &session::Now, compact: bool) -> El {
    let t = &app.theme;
    let m = &now.media;
    let downloadable =
        now.source != Source::Radio && !now.live && !matches!(now.source, Source::Movie(_));
    let mut r = row()
        .gap(2.0)
        .center_y()
        .child(heart_button(app, m, 46.0, true).key("watch-save"))
        .child(el().w(1.0).h(22.0).mx(8.0).fill(Color::WHITE.alpha(0.16)));
    if compact {
        let items = secondary_items(m, downloadable);
        return r.child(
            widgets::icon_button(t, &ic::MORE, "More actions", 36.0)
                .key("np-actions-more")
                .on_press(move |s: &mut App| {
                    widgets::open_menu(s, "np-actions-more".into(), items.clone())
                }),
        );
    }
    let (q_m, dl_m, link) = (m.clone(), m.clone(), m.url.clone());
    if downloadable {
        r = r.child(
            widgets::icon_button(t, &ic::DOWNLOAD, "Download", 36.0).on_press(
                move |s: &mut App| {
                    crate::downloads::add(s, &dl_m, s.player.now.as_ref().is_some_and(|n| n.audio))
                },
            ),
        );
    }
    r = r
        .child(
            widgets::icon_button(t, &QUEUE_ADD, "Add to queue", 36.0)
                .on_press(move |s: &mut App| s.enqueue(&q_m)),
        )
        .child(
            widgets::icon_button(t, &ic::LINK, "Copy link", 36.0).on_press_tx(
                move |s: &mut App, tx: &mut Tx| {
                    tx.copy(link.clone());
                    s.toast(crate::app::ToastKind::Success, "Link copied");
                },
            ),
        );
    if !m.channel_id.is_empty() {
        let media = m.clone();
        r = r.child(
            widgets::icon_button(t, &ic::USER, "Go to artist", 36.0)
                .on_press(move |s: &mut App| s.open_channel(Tab::Music, &media)),
        );
    }
    r
}

/// The compact hero's "…": the same secondary actions as the full row of icons.
fn secondary_items(m: &Media, downloadable: bool) -> Vec<crate::app::MenuItem> {
    use crate::app::{MenuAction, MenuItem};
    let item = |label: &str, glyph: &'static rune::Icon, action: MenuAction| MenuItem {
        label: label.into(),
        icon: Some(glyph),
        action,
        checked: false,
    };
    let mut items = Vec::new();
    if downloadable {
        items.push(item(
            "Download",
            &ic::DOWNLOAD,
            MenuAction::Download(Box::new(m.clone()), true),
        ));
    }
    items.push(item(
        "Add to queue",
        &QUEUE_ADD,
        MenuAction::Enqueue(Box::new(m.clone())),
    ));
    items.push(item(
        "Copy link",
        &ic::LINK,
        MenuAction::CopyLink(m.url.clone()),
    ));
    if !m.channel_id.is_empty() {
        items.push(item(
            "Go to artist",
            &ic::USER,
            MenuAction::OpenChannel(Box::new(m.clone())),
        ));
    }
    items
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

/// The labelled "Up next · N" control (N: what is queued). On the video page it shows or hides
/// the column (`split`) or opens the sheet; in music Now Playing (`on_glass`) it shows or
/// hides the panel, or the sheet on narrow windows (`split` false).
pub fn up_next_button(app: &App, split: bool, on_glass: bool, icon_only: bool) -> El {
    let t = &app.theme;
    let p = &app.player;
    let open = if split { !p.side_hidden } else { p.side_drawer };
    let n = p.visible_queue().len();
    let label = if n > 0 {
        format!("Up next · {}", n.min(99))
    } else {
        "Up next".to_owned()
    };
    let toggle = move |s: &mut App| {
        if split {
            s.player.side_hidden = !s.player.side_hidden;
        } else {
            s.player.side_drawer = !s.player.side_drawer;
        }
    };
    if on_glass {
        // Always labelled. Where room is short (`icon_only`) the count moves from the label
        // into a badge on the icon, but the word "Up next" stays.
        let fg = Color::WHITE;
        let mut glyph = el().child(icon(&ic::QUEUE, 16.0).color(fg));
        if icon_only && n > 0 {
            glyph = glyph.child(
                el().pin(None, Some(-7.0), Some(-9.0), None)
                    .min_w(15.0)
                    .h(15.0)
                    .px(3.0)
                    .radius(7.5)
                    .center()
                    .fill(t.accent)
                    .child(
                        text(n.min(99).to_string())
                            .font(ty::BADGE)
                            .color(t.on_accent),
                    ),
            );
        }
        let shown = if icon_only {
            "Up next".to_owned()
        } else {
            label.clone()
        };
        return row()
            .key("np-up-next")
            .h(36.0)
            .px(12.0)
            .gap(7.0)
            .center_y()
            .radius(sz::R_PILL)
            .fill(if open { fg.alpha(0.18) } else { fg.alpha(0.08) })
            .hover(fg.alpha(0.22))
            .press_scale(0.95)
            .role("switch")
            .checked(open)
            .label(label)
            .help(if open { "Hide Up next" } else { "Show Up next" })
            .cursor(rune::Cursor::Pointer)
            .on_press(toggle)
            .child(glyph)
            .child(text(shown).font(ty::BUTTON).color(fg).max_lines(1));
    }
    button(
        t,
        &label,
        Some(&ic::QUEUE),
        if open { Kind::Secondary } else { Kind::Ghost },
    )
    .key("watch-up-next")
    .role("switch")
    .checked(open)
    .help(if open { "Hide Up next" } else { "Show Up next" })
    .on_press(toggle)
}

/// What plays after the current item: the first queued entry, else the next item of the list
/// being played.
fn next_up(app: &App) -> Option<Media> {
    let p = &app.player;
    p.visible_queue()
        .first()
        .map(|(_, m)| (*m).clone())
        .or_else(|| p.context_items().into_iter().next())
}

/// Compact Watch's Up next trigger: a full-width bar under the video showing the next title and
/// its thumbnail; it opens the Up next sheet. A Chapters chip beside it opens the same sheet
/// on the Chapters tab when the video has chapters.
fn compact_up_next(app: &App, now: &session::Now) -> El {
    let t = &app.theme;
    let p = &app.player;
    let n = p.visible_queue().len();
    let next = next_up(app);
    let open_upnext = |s: &mut App| {
        set_panel(s, Panel::UpNext);
        s.player.side_drawer = true;
    };
    let mut thumb = el()
        .w(80.0)
        .h(45.0)
        .radius(sz::R_SM)
        .clip_rounded(sz::R_SM)
        .fill(t.raised)
        .center();
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(if n > 0 {
            format!("Up next · {}", n.min(99))
        } else {
            "Up next".to_owned()
        })
        .font(ty::LABEL)
        .color(t.muted),
    );
    if let Some(m) = &next {
        if let Some(img) = app
            .images
            .get(&thumb_url(m, Size::CARD), Size::CARD)
            .filter(|_| app.config.thumbnails)
        {
            thumb = thumb.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
            );
        } else {
            thumb = thumb.child(icon(&ic::QUEUE, 18.0).color(t.faint));
        }
        words = words.child(
            text(&m.title)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .max_lines(1),
        );
    } else {
        thumb = thumb.child(icon(&ic::QUEUE, 18.0).color(t.faint));
        words = words.child(
            text("Nothing queued")
                .font(ty::BODY_STRONG)
                .color(t.muted)
                .max_lines(1),
        );
    }
    let bar = row()
        .key("watch-up-next-bar")
        .grow(1.0)
        .min_w(0.0)
        .h(61.0)
        .px(8.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(t.raised)
        .hover(t.hover)
        .press_scale(0.99)
        .role("button")
        .focusable(true)
        .label("Open Up next")
        .help("Up next")
        .cursor(rune::Cursor::Pointer)
        .on_press(open_upnext)
        .child(thumb)
        .child(words)
        .child(icon(&ic::QUEUE, 18.0).color(t.muted))
        .child(el().w(6.0));
    let mut r = row().key("watch-compact-up-next").w_full().gap(10.0).center_y().child(bar);
    if !now.media.chapters.is_empty() {
        r = r.child(
            button(
                t,
                &format!("Chapters · {}", now.media.chapters.len()),
                Some(&ic::CLOCK),
                Kind::Secondary,
            )
            .key("watch-chapters")
            .on_press(|s: &mut App| {
                set_panel(s, Panel::Chapters);
                s.player.side_drawer = true;
            }),
        );
    }
    r
}

/// The title, creator row and description under the video. `compact` leaves Up next out of
/// the actions row: compact Watch has its own trigger under the video.
fn details(app: &App, now: &session::Now, split: bool, compact: bool) -> El {
    let t = &app.theme;
    let m = &now.media;
    let mut c = col().gap(14.0).w_full();
    c = c.child(
        text(&m.title)
            .font(ty::H1)
            .color(t.text)
            .max_lines(2)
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
    // The avatar and name open the channel; Follow is the primary action beside them.
    let mut ident = row()
        .key("watch-channel")
        .gap(12.0)
        .center_y()
        .child(avatar)
        .child(who);
    if !m.channel_id.is_empty() {
        let media = m.clone();
        ident = ident
            .role("button")
            .label(format!("Open {}", m.creator))
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App| {
                let tab = if media.kind == MediaKind::Song {
                    Tab::Music
                } else {
                    Tab::Home
                };
                s.open_channel(tab, &media)
            });
    }
    channel = channel.child(ident);
    if !m.channel_id.is_empty() {
        let following = app.library.local.following(&m.channel_id);
        let (id, name, thumb) = (
            m.channel_id.clone(),
            m.creator.clone(),
            m.channel_thumbnail.clone(),
        );
        channel = channel.child(el().w(4.0)).child(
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
            .key("watch-follow")
            .on_press(move |s: &mut App| {
                crate::ui::library_local::toggle_follow(s, &id, &name, &thumb)
            }),
        );
    }

    // Right: one grouped pill (Save | Download | Share), then Up next when its column isn't
    // already on screen, then "…" for the rest. The item here is the one playing, so "Add to
    // queue" (which would queue it again) is not offered.
    let saved = app.saved_urls.contains(&m.url);
    let (save_m, dl_m, link) = (m.clone(), m.clone(), m.url.clone());
    let segment = |key: &str, glyph: &'static Icon, label: &str, on: bool| {
        row()
            .key(key.to_owned())
            .h(38.0)
            .px(14.0)
            .gap(8.0)
            .center_y()
            .hover(t.hover)
            .role("button")
            .label(label.to_owned())
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .child(icon(glyph, 17.0).color(if on { t.accent } else { t.text }))
            .child(text(label.to_owned()).font(ty::BUTTON).color(t.text))
    };
    let sep = || el().w(1.0).h(20.0).fill(t.hairline);
    let save_key = format!("save-{}", m.url);
    let mut save = segment(
        "watch-save",
        if saved {
            &ic::BOOKMARK_FILLED
        } else {
            &ic::BOOKMARK
        },
        if saved { "Saved" } else { "Save" },
        saved,
    )
    .role("switch")
    .checked(saved)
    .on_press(move |s: &mut App| s.toggle_saved(&save_m));
    if let Some(t0) = crate::fx::burst_at(app, &save_key) {
        save = save.child(
            crate::fx::sparkles(t0, 22)
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(sz::R_PILL),
        );
    }
    let mut pill = row()
        .key("watch-actions")
        .h(38.0)
        .center_y()
        .radius(sz::R_PILL)
        .clip_rounded(sz::R_PILL)
        .fill(t.raised)
        .child(save);
    if now.source != Source::Radio && !now.live && !matches!(now.source, Source::Movie(_)) {
        pill = pill.child(sep()).child(
            segment("watch-download", &ic::DOWNLOAD, "Download", false).on_press(
                move |s: &mut App| {
                    crate::downloads::add(s, &dl_m, s.player.now.as_ref().is_some_and(|n| n.audio))
                },
            ),
        );
    }
    pill = pill.child(sep()).child(
        segment("watch-share", &ic::LINK, "Share", false).on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                tx.copy(link.clone());
                s.toast(crate::app::ToastKind::Success, "Link copied");
            },
        ),
    );
    let mut actions = row().gap(8.0).center_y().child(pill);
    // Up next: shown only when its column isn't already beside the video (hidden, compact or
    // theatre), where it opens the column or the sheet.
    let column_showing = split && !app.player.side_hidden;
    if !column_showing && !compact {
        actions = actions.child(up_next_button(app, split, false, false));
    }
    let more_items = watch_more_items(m);
    actions = actions.child(
        widgets::icon_button(t, &ic::MORE, "More actions", 38.0)
            .key("watch-more")
            .on_press(move |s: &mut App| {
                widgets::open_menu(s, "watch-more".to_owned(), more_items.clone())
            }),
    );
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

/// The Watch page's "…": the rarer actions on the playing video.
fn watch_more_items(m: &Media) -> Vec<crate::app::MenuItem> {
    use crate::app::{MenuAction, MenuItem};
    let item = |label: &str, glyph: &'static Icon, action: MenuAction| MenuItem {
        label: label.into(),
        icon: Some(glyph),
        action,
        checked: false,
    };
    let b = || Box::new(m.clone());
    let mut items = Vec::new();
    if !m.live && !m.collection() {
        items.push(item(
            "Add to playlist…",
            &ic::PLUS,
            MenuAction::PickPlaylist(b()),
        ));
    }
    if !m.channel_id.is_empty() {
        items.push(item(
            "Go to channel",
            &ic::USER,
            MenuAction::OpenChannel(b()),
        ));
    }
    items.push(item(
        "Open in browser",
        &ic::EXTERNAL,
        MenuAction::OpenInBrowser(m.url.clone()),
    ));
    items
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
    if !open {
        el_ = el_.max_lines(2);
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

fn up_next(app: &App, w: f32, on_glass: bool) -> El {
    use crate::ui::queue_row::{Opts, queue_row};
    let t = &app.theme;
    let p = &app.player;
    let mut c = col().key("up-next").w(w).gap(2.0);
    let autoplay = app.config.autoplay_related;
    // Section headers are light dividers: a small label and a hairline, so the artwork leads.
    let line = if on_glass {
        Color::WHITE.alpha(0.10)
    } else {
        t.hairline
    };
    let section = |label: String| {
        row()
            .w_full()
            .pt(10.0)
            .pb(4.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .child(text(label).font(ty::LABEL).color(t.faint))
            .child(el().h(1.0).grow(1.0).fill(line))
    };
    // The same sections as the Queue page: Next in queue, Next from the list being played,
    // then Suggested. Rows are queue ENTRIES: a song queued twice is two rows, and none is
    // styled as playing because it shares the playing song's link.
    let now_url = p.now.as_ref().map(|n| n.media.url.as_str()).unwrap_or("");
    // Videos' column is artwork-led, as YouTube's; music's panel keeps compact rows.
    let opts = Opts {
        on_glass,
        wide: !on_glass,
        ..Opts::default()
    };
    // Deliberate repeats of the playing item stay listed; only its own pending entry hides.
    let queued: Vec<(usize, &Media)> = p.visible_queue().into_iter().take(30).collect();
    if !queued.is_empty() {
        c = c.child(section(format!("Next in queue · {}", queued.len())));
        for (i, m) in queued {
            c = c.child(queue_row(app, Some(i), m, opts));
        }
    }
    // Suggestions are set apart under their own label. The Autoplay switch that governs them
    // lives in the pinned footer (`queue_footer`), so it is never scrolled away or covered.
    let divider = || {
        row()
            .key("np-autoplay")
            .w_full()
            .pt(14.0)
            .pb(6.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .child(icon(&ic::SPARKLES, 13.0).color(if autoplay { t.accent } else { t.faint }))
            .child(text("Suggested").font(ty::LABEL).color(t.faint))
            .child(el().h(1.0).grow(1.0).fill(line))
    };
    let ctx: Vec<Media> = p
        .context_items()
        .into_iter()
        .filter(|m| m.url != now_url && !p.queue.iter().any(|q| q.url == m.url))
        .collect();
    let related = p.context["related"].as_bool().unwrap_or(false);
    if !ctx.is_empty() {
        if related {
            c = c.child(divider());
        } else {
            c = c.child(section(p.context_heading()));
        }
        for (n, m) in ctx.iter().enumerate().take(40) {
            c = c.child(queue_row(
                app,
                None,
                m,
                Opts {
                    n,
                    dim: related && !autoplay,
                    ..opts
                },
            ));
        }
    } else {
        c = c.child(divider()).child(
            text(if autoplay {
                "Related picks will appear here."
            } else {
                "Turn on Autoplay, or add items to your queue."
            })
            .font(ty::SMALL)
            .color(t.muted)
            .px(8.0)
            .py(10.0),
        );
    }
    c
}

/// The playing item at the top of Up next: its artwork with the equalizer mark, title and
/// creator, under a "Now playing" label (the Queue page's first section). Pressing it does
/// nothing; it is the anchor the list below follows.
fn now_playing_row(app: &App, now: &session::Now, w: f32) -> El {
    let t = &app.theme;
    let m = &now.media;
    let square = now.is_music() || m.kind == MediaKind::Station;
    let (aw, ah) = if square { (48.0, 48.0) } else { (85.0, 48.0) };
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
    art = art.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(Color::BLACK.alpha(0.45))
            .child(crate::ui::music::eq_bars(app, Color::WHITE)),
    );
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(text(&m.title).font(ty::TITLE).color(t.text).max_lines(1));
    if !m.creator.is_empty() {
        words = words.child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    col()
        .key("np-now")
        .w(w + 24.0)
        .px(12.0)
        .pt(10.0)
        .pb(6.0)
        .gap(4.0)
        .child(
            text("Now playing")
                .font(ty::LABEL)
                .color(t.muted)
                .px(8.0)
                .pb(2.0),
        )
        .child(
            row()
                .key("np-now-row")
                .label(format!("Now playing: {}", m.title))
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(12.0)
                .center_y()
                .radius(sz::R_MD)
                .fill(t.accent_soft)
                .child(art)
                .child(words),
        )
}

/// Scratch key: the capsule's quick Up next popover is open.
pub const QUICK_QUEUE: &str = "dock-quick-queue";

/// The capsule's quick Up next: a popover over the capsule, anchored to its queue button,
/// with the same sections and editing as Now Playing's panel and one way on to the full
/// Queue page. Checking or reordering what plays next never leaves the page being browsed.
pub fn quick_queue(app: &App, window_h: f32) -> Option<El> {
    if !app.scratch.contains_key(QUICK_QUEUE) {
        return None;
    }
    let t = &app.theme;
    let now = app.player.now.as_ref()?;
    let w = 420.0;
    let h = (window_h * 0.6).clamp(320.0, 640.0);
    let close = |s: &mut App| {
        s.scratch.remove(QUICK_QUEUE);
    };
    let head = row()
        .key("qq-head")
        .w_full()
        .h(52.0)
        .pl(20.0)
        .pr(10.0)
        .center_y()
        .child(text("Up next").font(ty::H3).color(t.text))
        .child(spacer())
        .child(
            widgets::icon_button(t, &ic::CLOSE, "Close (Esc)", 32.0)
                .key("qq-close")
                .on_press(close),
        );
    let footer = queue_footer(
        app,
        "qq-footer",
        t.hairline,
        button(t, "Open full queue", Some(&ic::QUEUE), Kind::Ghost)
            .key("qq-full")
            .on_press(|s: &mut App| {
                s.scratch.remove(QUICK_QUEUE);
                s.go_root(Route::Library(crate::app::LibraryTab::Queue))
            }),
    );
    let inner_w = w - 24.0;
    let panel = col()
        .key("quick-queue")
        .w(w)
        .h(h)
        .radius(sz::R_CARD)
        .clip_rounded(sz::R_CARD)
        .fill(t.overlay.alpha(0.97))
        .backdrop_blur(28.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("dialog")
        .label("Up next")
        .child(head)
        .child(el().h(1.0).w_full().fill(t.hairline))
        .child(now_playing_row(app, now, inner_w))
        .child(scroll_body(up_next(app, inner_w, false)))
        .child(footer);
    Some(
        panel
            .anchored("dock-queue".to_owned(), Side::Top, Align::End, 12.0)
            .transition(Transition::offset(0.0, 12.0).combined(Transition::opacity()))
            .modal(true, close),
    )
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
