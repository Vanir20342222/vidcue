//! The floating capsule player, as YouTube Music's and the Android mini player: centred over
//! the bottom of every page except Now Playing, frosted, with its progress running along its
//! lower edge. A press on its artwork or title opens Now Playing; its queue button opens a
//! quick Up next popover over it.

use rune::{Cx, El, SurfaceFit, Transition, col, el, icon, row, spacer, text};

use crate::app::{App, Route};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::mpv::{BAR_DOCK, BAR_H};
use crate::player::session;
use crate::theme::{sz, ty};
use crate::ui::widgets::icon_button;

/// The capsule's width in a page `room_w` wide.
pub fn width(room_w: f32) -> f32 {
    (room_w - 48.0).clamp(420.0, 880.0)
}

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let room = cx.layout_size("main").map(|s| s[0]).unwrap_or(1180.0);
    let w = width(room);
    let roomy = w >= 720.0;

    // Artwork, or the playing video itself, small.
    let video = !now.audio && p.has_video();
    let (aw, ah, ar) = if video {
        (78.0, 44.0, 12.0)
    } else {
        (44.0, 44.0, 22.0)
    };
    let mut art = el()
        .key("dock-art")
        .label("Open Now Playing")
        .w(aw)
        .h(ah)
        .radius(ar)
        .clip_rounded(ar)
        .fill(t.raised)
        .matched(format!("art-{}", now.media.url))
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App| s.go(Route::Watch));
    if video {
        if let Some(m) = &p.mpv {
            let scale = cx.env().scale;
            m.set_target(aw * scale * 2.0, ah * scale * 2.0);
        }
        art = art.child(
            el().w_full()
                .h_full()
                .native_surface(&p.surface, SurfaceFit::Fill),
        );
    } else {
        let size = if now.audio { Size::SQUARE } else { Size::CARD };
        if let Some(img) = app.images.get(&thumb_url(&now.media, size), size) {
            let spin = !p.snap.paused
                && p.snap.loaded
                && now.media.kind == vidcue_core::MediaKind::Song
                && app.config.music_player_style.starts_with("vinyl");
            let pic = el()
                .w_full()
                .h_full()
                .pixels_fit(img.pixels(), SurfaceFit::Fill);
            art = art.child(if spin {
                pic.looping(rune::LoopSpec::rotation(6.0))
            } else {
                pic
            });
        } else {
            art = art
                .center()
                .child(icon(if now.audio { &ic::MUSIC } else { &ic::PLAY }, 18.0).color(t.faint));
        }
    }

    let title = p
        .snap
        .title
        .clone()
        .filter(|_| now.source == session::Source::Radio)
        .unwrap_or_else(|| now.media.title.clone());
    let sub = if now.source == session::Source::Radio {
        now.media.title.clone()
    } else {
        now.media.creator.clone()
    };
    let mut title_row = row().gap(8.0).center_y().child(
        text(title)
            .font(ty::BODY_STRONG)
            .color(t.text)
            .truncate_fade()
            .shrink(),
    );
    if now.live {
        title_row = title_row.child(crate::ui::widgets::badge(
            "Live",
            t.error.alpha(0.18),
            t.error,
        ));
    }
    let failed = now.error.clone();
    let second = row().child(text(sub).font(ty::SMALL).color(t.muted).truncate());
    let words = col()
        .key("dock-words")
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .role("button")
        .label("Open Now Playing")
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App| s.go(Route::Watch))
        .child(title_row)
        .child(second);

    let play = crate::ui::music::primary_button(app, "dock", 40.0, 17.0, t.text, t.bg);
    // Previous, play and next only: shuffle and repeat live in Now Playing.
    let buttons = row()
        .gap(8.0)
        .center_y()
        .child(
            icon_button(t, &ic::PREV, "Previous", 36.0)
                .key("dock-prev")
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            icon_button(t, &ic::NEXT, "Next", 36.0)
                .key("dock-next")
                .on_press(|s: &mut App| session::next(s, false)),
        );

    // Right: volume, the queue (Now Playing's Up next), an overflow for the rarer actions
    // (lyrics, the queue page, stop) and, always at the capsule's far end, the expand control
    // that pairs with Now Playing's collapse control.
    let mut right = row().gap(4.0).center_y();
    if let Some(err) = &failed {
        // A failed item says why in the room volume and the secondary controls leave while it
        // can't play, so the reason is never cut off; the action that helps sits in the play
        // button's place (Retry, Sign in, Next or Remove), with Retry beside the reason when
        // that action isn't Retry.
        let reason = crate::ui::music::failure_reason(err).unwrap_or("Couldn't play this");
        right = right
            .shrink()
            .min_w(0.0)
            .child(
                row()
                    .key("dock-error")
                    .gap(8.0)
                    .shrink()
                    .min_w(0.0)
                    .center_y()
                    .help(err.clone())
                    .child(icon(&ic::WARNING, 15.0).color(t.error))
                    .child(
                        text(reason)
                            .font(ty::SMALL_STRONG)
                            .color(t.text)
                            .wrap()
                            .max_lines(2)
                            .shrink()
                            .min_w(0.0),
                    ),
            )
            .child(crate::ui::music::secondary_retry(app, "dock", t.text));
    } else if roomy {
        right = right
            .child(
                icon_button(
                    t,
                    if p.snap.muted { &ic::MUTE } else { &ic::VOLUME },
                    if p.snap.muted { "Unmute" } else { "Mute" },
                    34.0,
                )
                .on_press(|s: &mut App| s.player.toggle_mute()),
            )
            .child(crate::ui::watch_controls::volume_slider(
                app, "vol-dock", 84.0,
            ))
            .child(el().w(4.0));
    }
    let queued = p.queue.len();
    let quick = crate::ui::watch::QUICK_QUEUE;
    let mut queue_btn = icon_button(t, &ic::QUEUE, "Up next", 34.0)
        .key("dock-queue")
        .help("Up next")
        .role("switch")
        .checked(app.scratch.contains_key(quick))
        .on_press(move |s: &mut App| {
            s.scratch.remove(MORE_KEY);
            if s.scratch.remove(quick).is_none() {
                s.scratch.insert(quick.into(), String::new());
            }
        });
    if queued > 0 {
        queue_btn = queue_btn.child(
            el().pin(None, Some(2.0), Some(1.0), None)
                .min_w(15.0)
                .h(15.0)
                .px(3.0)
                .radius(7.5)
                .center()
                .fill(t.accent)
                .child(
                    text(queued.min(99).to_string())
                        .font(ty::BADGE)
                        .color(t.on_accent),
                ),
        );
    }
    if failed.is_none() {
        right = right.child(queue_btn).child(more_btn(app));
    }
    right = right.child(
        el().key("dock-open")
                .size(38.0, 38.0)
                .radius(19.0)
                .center()
                .fill(t.text.alpha(0.08))
                .hover(t.text.alpha(0.16))
                .press_scale(0.9)
                .role("button")
                .label("Open Now Playing")
                .help("Open Now Playing")
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App| s.go(Route::Watch))
                .child(icon(&ic::UP, 18.0).color(t.text)),
    );

    // Three fixed zones. The transport is centred on the capsule itself (the play button's
    // centre is the capsule's), whatever the title's length; the metadata takes the room to its
    // left and the volume, overflow and expand controls sit at the right end.
    let transport_w = 36.0 * 2.0 + crate::ui::music::primary_width(app, 40.0) + 8.0 * 2.0;
    let side = ((w - transport_w) / 2.0 - 12.0).max(0.0);
    let body = el()
        .key("dock")
        .w_full()
        .h(sz::DOCK)
        .child(
            row()
                .key("dock-meta")
                .pin(Some(10.0), Some(0.0), None, Some(0.0))
                .w(side - 10.0)
                .gap(12.0)
                .center_y()
                .child(art)
                .child(words)
                .child(if failed.is_some() {
                    el()
                } else {
                    crate::ui::watch::heart_button(app, &now.media, 34.0, false).key("dock-heart")
                }),
        )
        .child(
            row()
                .key("dock-transport")
                .pin(Some((w - transport_w) / 2.0), Some(0.0), None, Some(0.0))
                .w(transport_w)
                .center_y()
                .child(buttons),
        )
        .child(
            row()
                .key("dock-end")
                .pin(None, Some(0.0), Some(12.0), Some(0.0))
                .w(side - 12.0)
                .center_y()
                .child(spacer())
                .child(right),
        );

    // Progress along the lower edge, inside the capsule's curve. A taller strip takes drags.
    let bar_w = w - 2.0 * BAR_INSET;
    p.lives.bars[BAR_DOCK].set_width(
        bar_w,
        p.snap.duration.map_or(0.0, |d| (p.snap.time / d) as f32),
    );
    let progress = if now.live || p.snap.duration.is_none() {
        el()
    } else {
        el().key("dock-seek")
            .pin(Some(BAR_INSET), None, Some(BAR_INSET), Some(0.0))
            .h(12.0)
            .cursor(rune::Cursor::Pointer)
            .label("Seek")
            .on_drag(|s: &mut App, d: &mut rune::Drag, tx: &mut rune::Tx| {
                tx.instant();
                if d.phase == rune::Phase::Up
                    && let Some(dur) = s.player.snap.duration
                {
                    s.player
                        .seek_to((d.x / d.w.max(1.0)).clamp(0.0, 1.0) as f64 * dur, true);
                }
            })
            .child(
                el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(3.0)
                    .radius(1.5)
                    .clip_rounded(1.5)
                    .fill(t.text.alpha(0.12))
                    .child(
                        el().absolute(0.0, 0.0)
                            .h(BAR_H)
                            .fill(if now.error.is_some() {
                                t.error
                            } else {
                                t.accent
                            })
                            .live_rect(&p.lives.bars[BAR_DOCK].rect),
                    ),
            )
    };

    let capsule = el()
        .key("dock-wrap")
        .pin(Some(((room - w) / 2.0).max(12.0)), None, None, Some(0.0))
        .w(w)
        .h(sz::DOCK)
        .radius(sz::DOCK / 2.0)
        .clip_rounded(sz::DOCK / 2.0)
        .backdrop_blur(28.0)
        // Near-opaque: the page must not read through the controls, only tint them.
        .fill(t.overlay.alpha(if t.dark { 0.93 } else { 0.96 }))
        .border(1.0, t.border)
        .shadow(14.0, 40.0, t.shadow)
        .transition(Transition::offset(0.0, 40.0).combined(Transition::opacity()))
        .child(body)
        .child(progress);

    // The capsule, the toasts stacked above it on the same centre line, and the overflow.
    let left = ((room - w) / 2.0).max(12.0);
    let mut layer = el()
        .key("dock-layer")
        .pin(Some(0.0), None, Some(0.0), Some(sz::DOCK_GAP))
        .h(sz::DOCK)
        .hover_group()
        .child(capsule);
    // Elapsed and total time over the ends of the progress edge, while the pointer is on the
    // capsule (YouTube Music's mini player shows them the same way).
    if !now.live
        && let Some(d) = p.snap.duration
    {
        let pill = |e: El| {
            e.px(8.0)
                .py(2.0)
                .radius(sz::R_PILL)
                .fill(t.overlay.alpha(0.94))
                .border(1.0, t.border)
                .group_opacity(0.0, 1.0)
        };
        layer = layer
            .child(
                pill(
                    el().key("dock-elapsed").child(
                        text("00:00:00")
                            .live_text(&p.lives.time)
                            .font(ty::NUM)
                            .color(t.muted),
                    ),
                )
                .pin(Some(left + BAR_INSET), None, None, Some(sz::DOCK + 6.0)),
            )
            .child(
                pill(
                    el().key("dock-total").child(
                        text(crate::player::mpv::clock(d))
                            .font(ty::NUM)
                            .color(t.muted),
                    ),
                )
                .pin(
                    None,
                    None,
                    Some((room - left - w).max(0.0) + BAR_INSET),
                    Some(sz::DOCK + 6.0),
                ),
            );
    }
    if let Some(stack) = crate::ui::widgets::toast_stack(app) {
        crate::ui::widgets::TOASTS_HOSTED.with(|c| c.set(true));
        layer = layer.child(
            col()
                .key("dock-toasts")
                .pin(Some(0.0), None, Some(0.0), Some(sz::DOCK + 12.0))
                .items_center()
                .child(stack),
        );
    }
    if more_open(app) {
        layer = layer.child(more_menu(app, now));
    }
    let window_h = cx.layout_size("window").map(|s| s[1]).unwrap_or(900.0);
    if let Some(q) = crate::ui::watch::quick_queue(app, window_h) {
        layer = layer.child(q);
    }
    layer
}

const MORE_KEY: &str = "dock-more";
/// The progress edge runs the capsule's full width, stopping only where its curve begins.
const BAR_INSET: f32 = 22.0;

/// The capsule's "…" button: the rarer player actions.
fn more_btn(app: &App) -> El {
    icon_button(&app.theme, &ic::MORE, "More player actions", 34.0)
        .key(MORE_KEY)
        .checked(more_open(app))
        .on_press(|s: &mut App| {
            s.scratch.remove(crate::ui::watch::QUICK_QUEUE);
            if s.scratch.remove(MORE_KEY).is_none() {
                s.scratch.insert(MORE_KEY.into(), String::new());
            }
        })
}

fn more_open(app: &App) -> bool {
    app.scratch.contains_key(MORE_KEY)
}

/// The capsule's overflow: save, add to a playlist, the artist or channel, lyrics (music),
/// then stop.
fn more_menu(app: &App, now: &session::Now) -> El {
    let t = &app.theme;
    let item = |key: &str, glyph: &'static rune::Icon, label: &str, danger: bool| {
        row()
            .key(format!("dock-more-{key}"))
            .h(38.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .radius(sz::R_SM)
            .hover(t.hover)
            .focus_highlight(t.hover)
            .role("menuitem")
            .cursor(rune::Cursor::Pointer)
            .child(icon(glyph, 16.0).color(if danger { t.error } else { t.muted }))
            .child(
                text(label)
                    .font(ty::BODY)
                    .color(if danger { t.error } else { t.text })
                    .grow(1.0),
            )
    };
    let m = &now.media;
    let saved = app.saved_urls.contains(&m.url);
    let mut list = col()
        .key("dock-more-menu")
        .w(240.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.94))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("menu")
        .focus_group();
    let save_m = m.clone();
    list = list.child(
        item(
            "save",
            if saved {
                &crate::ui::watch::HEART_FILLED
            } else {
                &crate::ui::watch::HEART
            },
            if saved {
                "Remove from library"
            } else {
                "Save to library"
            },
            false,
        )
        .on_press(move |s: &mut App| {
            s.scratch.remove(MORE_KEY);
            s.toggle_saved(&save_m);
        }),
    );
    let radio = now.source == session::Source::Radio || m.kind == vidcue_core::MediaKind::Station;
    if !radio && !m.live && !m.collection() {
        let pick_m = m.clone();
        list = list.child(
            item("playlist", &ic::PLUS, "Add to playlist…", false).on_press(move |s: &mut App| {
                s.scratch.remove(MORE_KEY);
                let items = crate::ui::widgets::playlist_menu(s, &pick_m);
                crate::ui::widgets::open_menu(s, MORE_KEY.to_owned(), items);
            }),
        );
    }
    if !m.channel_id.is_empty() {
        let music = now.is_music();
        let cm = m.clone();
        list = list.child(
            item(
                "artist",
                &ic::USER,
                if music {
                    "Go to artist"
                } else {
                    "Go to channel"
                },
                false,
            )
            .on_press(move |s: &mut App| {
                s.scratch.remove(MORE_KEY);
                let tab = if music {
                    crate::app::Tab::Music
                } else {
                    crate::app::Tab::Home
                };
                s.open_channel(tab, &cm)
            }),
        );
    }
    if now.is_music() {
        list = list.child(
            item("lyrics", &ic::LYRICS, "Lyrics", false).on_press(|s: &mut App| {
                s.scratch.remove(MORE_KEY);
                s.edit_prefs(|p| p.show_lyrics = true);
                s.go(Route::Watch);
                crate::lyrics::load(s, false);
            }),
        );
    }
    list = list.child(el().h(1.0).mx(8.0).my(4.0).fill(t.hairline));
    list = list.child(
        item("stop", &ic::CLOSE, "Stop playback", true).on_press(|s: &mut App| {
            s.scratch.remove(MORE_KEY);
            session::stop(s);
        }),
    );
    list.anchored(MORE_KEY.to_owned(), rune::Side::Top, rune::Align::End, 10.0)
        .transition(rune::Transition::scale(0.94).combined(rune::Transition::opacity()))
        .modal(true, |s: &mut App| {
            s.scratch.remove(MORE_KEY);
        })
}
