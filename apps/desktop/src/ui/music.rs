//! The music stage: what the Watch page shows instead of video for songs, radio stations and
//! "play as audio". Four styles (classic, vinyl, VU, orbit, each with a full-bleed variant)
//! over a blurred-artwork backdrop, with the same transport under all of them.

use rune::{Color, Cx, Drag, El, Phase, SurfaceFit, Tx, col, el, icon, row, spacer, text};

use crate::app::App;
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::mpv::{BAR_H, BAR_MUSIC};
use crate::player::session::{self, Now, Repeat, Source};
use crate::theme::ty;
use crate::ui::widgets::{self, Kind};

#[path = "music_visuals.rs"]
mod visuals;
use visuals::{Style, parse_style, visual_width};

const RADIUS: f32 = 18.0;

pub fn stage(app: &App, cx: &mut Cx<App>, w: f32, h: f32) -> El {
    let _ = cx;
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let (style, full_cfg) = parse_style(&app.config.music_player_style);
    let full = full_cfg || p.fullscreen;
    let radius = if full { 0.0 } else { RADIUS };
    let playing = p.playing() && now.error.is_none() && !now.resolving;
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    let mut root = el()
        .key("music-stage")
        .w(w)
        .h(h)
        .radius(radius)
        .clip_rounded(radius)
        .fill(Color::BLACK)
        .hover_group();
    root = root.child(fill_all(backdrop(app, now, w, h)));

    // Layout: the visual beside the controls on wide stages, above them on tall ones.
    let pad = if full { 44.0 } else { 28.0 };
    let top = 64.0;
    let side_by_side = w >= h * 1.25;
    let (s, info_w) = if side_by_side {
        let s = (h - top - pad).min(w * 0.4).max(140.0);
        (
            s,
            (w - visual_width(style, s) - pad * 3.0).clamp(260.0, 520.0),
        )
    } else {
        let s = (w - pad * 2.0).min((h - top) * 0.42).max(140.0);
        (s, (w - pad * 2.0).clamp(260.0, 560.0))
    };
    let visual = match style {
        Style::Classic => visuals::classic(app, now, s),
        Style::Vinyl => visuals::vinyl(app, now, s, playing),
        Style::Vu => visuals::vu(app, now, s, app.theme.dot_matrix),
        Style::Orbit => visuals::orbit(app, now, s, playing),
    };
    let visual = el().key("music-visual").child(visual);
    let info = info_block(app, now, info_w, full, None, lyrics_toggle(app), false);
    let content = if side_by_side {
        row().center_y().gap(pad * 1.6).child(visual).child(info)
    } else {
        col()
            .items_center()
            .gap(pad * 0.8)
            .child(visual)
            .child(info)
    };
    root = root.child(
        el().pin(Some(0.0), Some(top * 0.6), Some(0.0), Some(0.0))
            .center()
            .child(content),
    );

    // Full screen.
    root = root.child(
        el().key("music-full")
            .pin(None, Some(14.0), Some(14.0), None)
            .group_opacity(if p.fullscreen { 0.0 } else { 1.0 }, 1.0)
            .child(
                widgets::overlay_button(
                    if p.fullscreen {
                        &ic::FULLSCREEN_EXIT
                    } else {
                        &ic::FULLSCREEN
                    },
                    "Full screen (f)",
                    38.0,
                )
                .on_press_tx(|s: &mut App, tx: &mut Tx| {
                    s.player.fullscreen = !s.player.fullscreen;
                    tx.toggle_full_screen();
                }),
            ),
    );
    el().key("music-stage-wrap").w(w).h(h).child(root.shadow(
        if full { 0.0 } else { 18.0 },
        50.0,
        Color::BLACK.alpha(0.45),
    ))
}

/// Huge blurred artwork, palette mesh and grain, under a scrim that keeps white text legible.
pub(crate) fn backdrop(app: &App, now: &Now, w: f32, h: f32) -> El {
    let mut b = el()
        .w(w)
        .h(h)
        .fill(Color::BLACK.mix(app.theme.accent, 0.12));
    let fill_all = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if let Some(img) = app
        .images
        .get(&thumb_url(&now.media, Size::SQUARE), Size::SQUARE)
    {
        b = b.child(
            el().pin(
                Some(-w * 0.2),
                Some(-h * 0.2),
                Some(-w * 0.2),
                Some(-h * 0.2),
            )
            .pixels_fit(img.pixels(), SurfaceFit::Fill)
            .blur(60.0)
            .opacity(0.75)
            .inert(),
        );
    }
    if app.prefs.effects {
        b = b.child(fill_all(crate::fx::mesh(7, 0.12)).opacity(0.28).inert());
    }
    b = b.child(
        fill_all(el())
            .gradient(Color::BLACK.alpha(0.25), Color::BLACK.alpha(0.68))
            .inert(),
    );
    if app.prefs.effects {
        b = b.child(fill_all(crate::fx::grain(0.05)).inert());
    }
    b
}

/// Title, status, seek bar, transport and volume.
/// `split` says whether Now Playing's panel is a column (wide) or a sheet (narrow), for its
/// Up next control.
fn info_block(
    app: &App,
    now: &Now,
    w: f32,
    full: bool,
    actions: Option<El>,
    tail: El,
    split: bool,
) -> El {
    let t = &app.theme;
    let p = &app.player;
    let radio = matches!(now.source, Source::Radio);
    let live = radio || now.live;
    let white = Color::WHITE;
    // Now Playing's hero (it passes `actions`) is a fixed-height block: a one-line display
    // title, status folded into the seek bar's time row, and volume and Up next sharing the
    // transport row, so the cover can take the height.
    let np = actions.is_some();
    let title_font = if full || np { ty::DISPLAY } else { ty::H1 };
    let subtitle = if radio {
        p.snap
            .title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| now.media.creator.clone())
    } else {
        now.media.creator.clone()
    };
    let mut c = col().key("music-info").w(w).gap(16.0);
    let mut head = col().gap(4.0).child(
        text(&now.media.title)
            .font(title_font)
            .color(white)
            .max_lines(if np { 1 } else { 2 })
            .selectable(true),
    );
    if !subtitle.is_empty() {
        head = head.child(
            text(subtitle)
                .font(ty::H3)
                .color(white.alpha(0.72))
                .max_lines(1),
        );
    }
    if live {
        head = head.child(
            row()
                .gap(8.0)
                .center_y()
                .pt(4.0)
                .child(
                    el().size(8.0, 8.0).radius(4.0).fill(t.error).child(
                        crate::fx::pulse(0, 4, 1.6, 10.0)
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .radius(4.0),
                    ),
                )
                .child(text("Live").font(ty::BADGE).color(white)),
        );
    }
    c = match actions {
        Some(a) => c.child(
            row()
                .w_full()
                .gap(16.0)
                .center_y()
                .child(head.w((w - ACTIONS_W).max(160.0)))
                .child(spacer())
                .child(a),
        ),
        None => c.child(head),
    };

    if let Some(err) = &now.error {
        return c.child(
            col()
                .gap(10.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&ic::WARNING, 18.0).color(t.error))
                        .child(
                            text("This can't play right now")
                                .font(ty::BODY_STRONG)
                                .color(white),
                        ),
                )
                .child(
                    text(err)
                        .font(ty::SMALL)
                        .color(white.alpha(0.75))
                        .wrap()
                        .max_lines(if np { 2 } else { 4 }),
                )
                .child(
                    widgets::button(t, "Try again", Some(&ic::REFRESH), Kind::Glass)
                        .key("music-retry")
                        .on_press_tx(retry),
                ),
        );
    }
    let busy = now.resolving || (!p.snap.loaded && p.unavailable.is_none()) || p.snap.buffering;
    if np {
        let status: Option<El> = if busy {
            let mut r = row()
                .gap(8.0)
                .center_y()
                .child(super::watch_controls::spinner(t.accent).size(14.0, 14.0));
            if !now.resolving {
                r = r.child(
                    text("Buffering…")
                        .font(ty::SMALL_STRONG)
                        .color(white.alpha(0.85)),
                );
            }
            Some(r)
        } else {
            p.unavailable.as_ref().filter(|_| !app.offline()).map(|u| {
                text(u)
                    .font(ty::SMALL)
                    .color(white.alpha(0.75))
                    .max_lines(1)
            })
        };
        if live {
            if let Some(st) = status {
                c = c.child(st);
            }
        } else {
            c = c.child(seek_bar_with(app, w, status));
        }
        return c.child(np_transport(app, w, live, split));
    }
    if busy {
        let mut status = row()
            .gap(12.0)
            .center_y()
            .child(super::watch_controls::spinner(t.accent));
        if !now.resolving {
            status = status.child(
                text("Buffering…")
                    .font(ty::SMALL_STRONG)
                    .color(white.alpha(0.85)),
            );
        }
        c = c.child(status);
    } else if let Some(u) = p.unavailable.as_ref().filter(|_| !app.offline()) {
        c = c.child(text(u).font(ty::SMALL).color(white.alpha(0.75)).wrap());
    }
    if !live {
        c = c.child(seek_bar(app, w));
    }

    // Transport.
    let flag = |glyph: &'static rune::Icon, label: &str, on: bool| {
        widgets::overlay_button(glyph, label, 40.0)
            .role("switch")
            .opacity(if on { 1.0 } else { 0.55 })
            .fill(if on {
                white.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
    };
    let (rglyph, rlabel) = match p.repeat {
        Repeat::One => (&ic::REPEAT_ONE, "Repeat one"),
        Repeat::All => (&ic::REPEAT, "Repeat all"),
        Repeat::Off => (&ic::REPEAT, "Repeat off"),
    };
    let play = el()
        .key("music-play")
        .size(68.0, 68.0)
        .radius(34.0)
        .center()
        .fill(white)
        .press_scale(0.92)
        .hover(Color::WHITE.mix(t.accent, 0.12))
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(if p.snap.paused {
            "Play (k)"
        } else {
            "Pause (k)"
        })
        .shadow(6.0, 18.0, rune::Color::BLACK.alpha(0.35))
        .child(
            icon(
                if p.snap.paused || p.snap.eof {
                    &ic::PLAY
                } else {
                    &ic::PAUSE
                },
                30.0,
            )
            .color(Color::BLACK),
        )
        .on_press(|s: &mut App| s.player.toggle_pause());
    let mut transport = row().key(TRANSPORT_KEY).gap(14.0).center_y().w_full();
    if !live {
        transport = transport.child(
            flag(&ic::SHUFFLE, "Shuffle", p.shuffle)
                .on_press(|s: &mut App| s.player.shuffle = !s.player.shuffle),
        );
    }
    transport = transport
        .child(spacer())
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 46.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 46.0)
                .on_press(|s: &mut App| session::next(s, false)),
        )
        .child(spacer());
    if !live {
        transport = transport.child(flag(rglyph, rlabel, p.repeat != Repeat::Off).on_press(
            |s: &mut App| {
                s.player.repeat = match s.player.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            },
        ));
    }
    c = c.child(transport);

    let vol_glyph = if p.snap.muted || p.volume == 0.0 {
        &ic::MUTE
    } else if p.volume < 50.0 {
        &ic::VOLUME_LOW
    } else {
        &ic::VOLUME
    };
    c.child(
        row()
            .gap(10.0)
            .center_y()
            .w_full()
            .child(
                widgets::overlay_button(vol_glyph, "Mute (m)", 36.0)
                    .on_press(|s: &mut App| s.player.toggle_mute()),
            )
            .child(el().w((w - 130.0).clamp(80.0, 220.0)).child(
                super::watch_controls::volume_slider(
                    app,
                    "vol-music",
                    (w - 130.0).clamp(80.0, 220.0),
                ),
            ))
            .child(spacer())
            .child(tail),
    )
}

/// Retries the failed item at the same place: the full player's, the compact player's and the
/// capsule's "Try again".
pub fn retry(s: &mut App, tx: &mut Tx) {
    if let Some(n) = &mut s.player.now {
        n.error = None;
        n.renewed = false;
    }
    session::retry(s, tx)
}

/// Width of the transport's middle: shuffle, previous, play, next, repeat.
const NP_CENTER_W: f32 = 40.0 + 46.0 + 68.0 + 46.0 + 40.0 + 4.0 * 12.0;

/// Now Playing's transport row: volume on the left, shuffle · previous · play · next · repeat
/// centred on the block, the labelled Up next control on the right.
fn np_transport(app: &App, w: f32, live: bool, split: bool) -> El {
    let t = &app.theme;
    let p = &app.player;
    let white = Color::WHITE;
    let zone = ((w - NP_CENTER_W) / 2.0).max(0.0).floor();
    let flag = |glyph: &'static rune::Icon, label: &str, on: bool| {
        widgets::overlay_button(glyph, label, 40.0)
            .role("switch")
            .checked(on)
            .opacity(if on { 1.0 } else { 0.55 })
            .fill(if on {
                white.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
    };
    let (rglyph, rlabel) = match p.repeat {
        Repeat::One => (&ic::REPEAT_ONE, "Repeat one"),
        Repeat::All => (&ic::REPEAT, "Repeat all"),
        Repeat::Off => (&ic::REPEAT, "Repeat off"),
    };
    let play = el()
        .key("music-play")
        .size(68.0, 68.0)
        .radius(34.0)
        .center()
        .fill(white)
        .press_scale(0.92)
        .hover(Color::WHITE.mix(t.accent, 0.12))
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(if p.snap.paused {
            "Play (k)"
        } else {
            "Pause (k)"
        })
        .shadow(6.0, 18.0, rune::Color::BLACK.alpha(0.35))
        .child(
            icon(
                if p.snap.paused || p.snap.eof {
                    &ic::PLAY
                } else {
                    &ic::PAUSE
                },
                30.0,
            )
            .color(Color::BLACK),
        )
        .on_press(|s: &mut App| s.player.toggle_pause());
    let slot = |e: El| el().w(40.0).h(40.0).center().child(e);
    let center = row()
        .w(NP_CENTER_W)
        .gap(12.0)
        .center_y()
        .child(slot(if live {
            el()
        } else {
            flag(&ic::SHUFFLE, "Shuffle", p.shuffle)
                .on_press(|s: &mut App| s.player.shuffle = !s.player.shuffle)
        }))
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 46.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 46.0)
                .on_press(|s: &mut App| session::next(s, false)),
        )
        .child(slot(if live {
            el()
        } else {
            flag(rglyph, rlabel, p.repeat != Repeat::Off).on_press(|s: &mut App| {
                s.player.repeat = match s.player.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            })
        }));
    let vol_glyph = if p.snap.muted || p.volume == 0.0 {
        &ic::MUTE
    } else if p.volume < 50.0 {
        &ic::VOLUME_LOW
    } else {
        &ic::VOLUME
    };
    // Room for the mute button, then a clear gap before shuffle.
    let slider_w = (zone - 64.0).clamp(0.0, 140.0);
    let mut volume = row().w(zone).gap(4.0).center_y().child(
        widgets::overlay_button(vol_glyph, "Mute (m)", 36.0)
            .on_press(|s: &mut App| s.player.toggle_mute()),
    );
    if slider_w >= 48.0 {
        volume = volume.child(el().w(slider_w).child(super::watch_controls::volume_slider(
            app,
            "vol-music",
            slider_w,
        )));
    }
    // Below about 128 pt the zone holds the control as an icon with its count.
    let up_next = super::watch::up_next_button(app, split, true, zone < 128.0);
    row()
        .key(TRANSPORT_KEY)
        .w(w)
        .center_y()
        .child(volume)
        .child(center)
        .child(row().w(zone).justify_end().center_y().child(up_next))
}

/// The lyrics toggle under the full-screen stage.
fn lyrics_toggle(app: &App) -> El {
    let lyrics_on = app.prefs.show_lyrics;
    widgets::overlay_button(
        &ic::LYRICS,
        if lyrics_on {
            "Hide lyrics"
        } else {
            "Show lyrics"
        },
        38.0,
    )
    .opacity(if lyrics_on { 1.0 } else { 0.6 })
    .on_press(|s: &mut App| s.edit_prefs(|p| p.show_lyrics = !p.show_lyrics))
}

/// The transport row's key: narrow Now Playing ends its Up next sheet just above it.
pub const TRANSPORT_KEY: &str = "np-transport";

/// Height reserved under the visual in [`immersive`] for the title and actions, seek bar,
/// transport and volume. The info block is top-aligned in it, so nothing below the visual
/// moves when the style changes.
pub const INFO_H: f32 = 220.0;
const BLOCK_GAP: f32 = 28.0;
/// The info area is at least this wide (it is the cover's width when the cover is wider), so
/// volume, transport and Up next share one row.
const INFO_MIN_W: f32 = 540.0;
/// Room kept beside the title for the icon actions (up to five 40 pt buttons).
const ACTIONS_W: f32 = 236.0;
/// The slot is the cover's square frame: every style (VU and vinyl's arm included) is drawn
/// inside it at the same width and position, so switching styles never moves anything.
const SLOT_RATIO: f32 = 1.0;

/// Now Playing's main block: the chosen visual centred in a fixed slot, with the title,
/// `actions`, seek bar and transport under it in a fixed-height area. `size_w` × `h` sizes the
/// slot; pass the same values whatever the style, panel or lyrics state to keep every control
/// at the same coordinates.
pub fn immersive(app: &App, size_w: f32, h: f32, actions: El, split: bool) -> El {
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let (style, _) = parse_style(&app.config.music_player_style);
    let playing = p.playing() && now.error.is_none() && !now.resolving;
    let s = slot_side(size_w, h);
    // Each visual fills the square slot; vinyl, whose arm reaches past the record, shrinks
    // just enough to keep the arm inside it.
    let vs = (s * SLOT_RATIO / visual_width(style, 1.0)).min(s).floor();
    let visual = match style {
        Style::Classic => visuals::classic(app, now, vs),
        Style::Vinyl => visuals::vinyl(app, now, vs, playing),
        Style::Vu => visuals::vu(app, now, vs, app.theme.dot_matrix),
        Style::Orbit => visuals::orbit(app, now, vs, playing),
    };
    let info_w = s.max(INFO_MIN_W).min(size_w);
    col()
        .key("np-block")
        .items_center()
        .gap(BLOCK_GAP)
        .child(
            el().key("music-slot")
                .w((s * SLOT_RATIO).min(size_w))
                .h(s)
                .center()
                .child(el().key("music-visual").child(visual)),
        )
        .child(
            el().key("music-info-slot")
                .w(info_w)
                .h(INFO_H)
                .child(info_block(
                    app,
                    now,
                    info_w,
                    false,
                    Some(actions),
                    el(),
                    split,
                )),
        )
}

/// How wide the block drawn by [`immersive`] is for the same `size_w` × `h`: the wider of
/// the visual slot and the info area. Callers use it to see how much room the panel may take.
pub fn block_width(size_w: f32, h: f32) -> f32 {
    let s = slot_side(size_w, h);
    (s * SLOT_RATIO)
        .min(size_w)
        .max(s.max(INFO_MIN_W).min(size_w))
}

/// The slot's height for a `w` × `h` room: as tall as the room allows above the info area,
/// never wider than the room.
pub fn slot_side(w: f32, h: f32) -> f32 {
    (h - INFO_H - BLOCK_GAP)
        .min(w / SLOT_RATIO)
        .max(140.0)
        .floor()
}

/// The visual styles, for Now Playing's style menu: (label, saved value, selected).
pub fn styles(app: &App) -> Vec<(&'static str, String, bool)> {
    let (current, full) = parse_style(&app.config.music_player_style);
    Style::ALL
        .into_iter()
        .map(|st| (st.label(), st.config_value(full), st == current))
        .collect()
}

/// The seek bar: the played part follows playback live; drag to seek.
fn seek_bar(app: &App, w: f32) -> El {
    seek_bar_with(app, w, None)
}

/// [`seek_bar`] with `status` (buffering, unavailable) centred between the two times, so a
/// passing status never changes the block's height.
fn seek_bar_with(app: &App, w: f32, status: Option<El>) -> El {
    let t = &app.theme;
    let p = &app.player;
    let dur = p.snap.duration.unwrap_or(0.0);
    p.lives.bars[BAR_MUSIC].set_width(w, p.snap.duration.map_or(0.0, |d| (p.snap.time / d) as f32));
    let buffered = p
        .snap
        .cached_until
        .zip(p.snap.duration)
        .map_or(0.0, |(c, d)| (c / d).clamp(0.0, 1.0) as f32);
    let track = el()
        .key("music-seek-track")
        .w(w)
        .h(BAR_H)
        .radius(2.0)
        .fill(Color::WHITE.alpha(0.22))
        .child(
            el().absolute(0.0, 0.0)
                .w(w * buffered)
                .h(BAR_H)
                .radius(2.0)
                .fill(Color::WHITE.alpha(0.28)),
        )
        .child(
            el().absolute(0.0, 0.0)
                .h(BAR_H)
                .radius(2.0)
                .fill(t.accent)
                .live_rect(&p.lives.bars[BAR_MUSIC].rect),
        );
    let mut hit = el()
        .key("music-seek")
        .w(w)
        .h(20.0)
        .cursor(rune::Cursor::Pointer)
        .role("slider")
        .label("Seek")
        .hover_group()
        .child(el().absolute(0.0, 8.0).child(track));
    if let Some(f) = p.seek_preview {
        let x = f * w;
        hit = hit
            .child(
                el().absolute(x - 7.0, 3.0)
                    .size(14.0, 14.0)
                    .radius(7.0)
                    .fill(Color::WHITE)
                    .shadow(1.0, 6.0, Color::BLACK.alpha(0.4)),
            )
            .child(
                el().absolute((x - 34.0).clamp(0.0, (w - 68.0).max(0.0)), -32.0)
                    .w(68.0)
                    .h(26.0)
                    .radius(8.0)
                    .center()
                    .fill(Color::BLACK.alpha(0.75))
                    .child(
                        text(crate::player::mpv::clock(f as f64 * dur))
                            .font(ty::NUM)
                            .color(Color::WHITE),
                    ),
            );
    }
    let hit = hit.on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
        tx.instant();
        let f = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
        if d.phase == Phase::Up {
            s.player.seek_preview = None;
            if let Some(dur) = s.player.snap.duration {
                s.player.seek_to(f as f64 * dur, true);
            }
        } else {
            s.player.seek_preview = Some(f);
        }
    });
    let total = p
        .snap
        .duration
        .map(crate::player::mpv::clock)
        .unwrap_or_default();
    col().gap(2.0).w(w).child(hit).child(
        row()
            .w_full()
            .child(
                text("00:00:00")
                    .live_text(&p.lives.time)
                    .font(ty::NUM)
                    .color(Color::WHITE.alpha(0.7)),
            )
            .child(spacer())
            .child(status.unwrap_or_else(el))
            .child(spacer())
            .child(
                text(total)
                    .key("music-total")
                    .font(ty::NUM)
                    .color(Color::WHITE.alpha(0.7)),
            ),
    )
}

/// The "now playing" mark: three bars that move with the audio level, bottom-aligned in an
/// [`EQ_BOX`](crate::player::mpv::EQ_BOX) square. Every list marks the playing item with it.
pub fn eq_bars(app: &App, color: Color) -> El {
    use crate::player::mpv::EQ_BOX;
    let lv = &app.player.lives;
    let mut b = el().size(EQ_BOX, EQ_BOX).role("img").label("Now playing");
    for live in lv.eq.iter() {
        b = b.child(
            el().absolute(0.0, 0.0)
                .radius(1.0)
                .fill(color)
                .live_rect(live)
                .inert(),
        );
    }
    b
}

/// Height of [`mini_player`], for laying out the narrow sheet above it.
pub const MINI_H: f32 = 132.0;

/// The compact player pinned under narrow Now Playing's Up next / Lyrics sheet: cover, title
/// and artist beside the transport, then a full-width seek bar with both times. What is
/// playing and where it is never leave the screen while the sheet is open.
pub fn mini_player(app: &App, w: f32) -> El {
    let p = &app.player;
    let Some(now) = &p.now else { return el() };
    let white = Color::WHITE;
    let live = matches!(now.source, Source::Radio) || now.live;
    let cover = 56.0;
    let play = el()
        .key("mini-play")
        .size(52.0, 52.0)
        .radius(26.0)
        .center()
        .fill(white)
        .press_scale(0.92)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(if p.snap.paused {
            "Play (k)"
        } else {
            "Pause (k)"
        })
        .child(
            icon(
                if p.snap.paused || p.snap.eof {
                    &ic::PLAY
                } else {
                    &ic::PAUSE
                },
                24.0,
            )
            .color(Color::BLACK),
        )
        .on_press(|s: &mut App| s.player.toggle_pause());
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(&now.media.title)
            .font(ty::BODY_STRONG)
            .color(white)
            .max_lines(1),
    );
    if !now.media.creator.is_empty() {
        words = words.child(
            text(&now.media.creator)
                .font(ty::SMALL)
                .color(white.alpha(0.7))
                .max_lines(1),
        );
    }
    let top = row()
        .w_full()
        .gap(14.0)
        .center_y()
        .child(visuals::art(app, now, cover, 8.0, true))
        .child(words)
        .child(
            widgets::overlay_button(&ic::PREV, "Previous (p)", 42.0)
                .on_press(|s: &mut App| session::previous(s)),
        )
        .child(play)
        .child(
            widgets::overlay_button(&ic::NEXT, "Next (n)", 42.0)
                .on_press(|s: &mut App| session::next(s, false)),
        );
    let mut c = col()
        .key("np-mini")
        .w(w)
        .h(MINI_H)
        .px(18.0)
        .py(14.0)
        .gap(10.0)
        .justify_center()
        .radius(22.0)
        .clip_rounded(22.0)
        .fill(Color::BLACK.alpha(0.42))
        .backdrop_blur(30.0)
        .border(1.0, white.alpha(0.10))
        .child(top);
    if now.error.is_some() {
        // A failed item says so where the seek bar was, with the full player's retry, so the
        // open sheet survives the recovery.
        let t = &app.theme;
        c = c.child(
            row()
                .key("mini-error")
                .w_full()
                .h(30.0)
                .gap(8.0)
                .center_y()
                .child(icon(&ic::WARNING, 16.0).color(t.error))
                .child(
                    text("Couldn't play this")
                        .font(ty::SMALL_STRONG)
                        .color(white)
                        .max_lines(1)
                        .shrink(),
                )
                .child(spacer())
                .child(
                    widgets::button(t, "Try again", Some(&ic::REFRESH), Kind::Glass)
                        .key("mini-retry")
                        .on_press_tx(retry),
                ),
        );
    } else if !live {
        c = c.child(seek_bar(app, w - 36.0));
    }
    c
}
