//! Shared building blocks. Every screen draws with these so spacing, motion and colour stay
//! consistent: buttons and chips spring on press, cards lift on hover, menus and toasts enter
//! with presence transitions, sliders follow the pointer without re-running layout.

use rune::tok::motion;
use rune::{
    Align, Color, Cycle, Drag, El, Icon, Phase, Side, Transition, Tx, col, el, icon, row, spacer,
    text,
};
use vidcue_core::{Media, MediaKind};

use crate::app::{App, MenuAction, MenuItem, MenuState, ToastKind};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::theme::{Theme, sz, ty};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one inverted pill per screen.
    Primary,
    Secondary,
    Ghost,
    Danger,
    Glass,
}

/// A pill button. Attach `.on_press(..)` to the result.
pub fn button(t: &Theme, label: &str, glyph: Option<&'static Icon>, kind: Kind) -> El {
    let (bg, fg, hover) = match kind {
        Kind::Primary => (t.text, t.bg, t.text.mix(t.bg, 0.12)),
        Kind::Secondary => (t.raised, t.text, t.overlay),
        Kind::Ghost => (Color::TRANSPARENT, t.text, t.hover),
        Kind::Danger => (t.error.alpha(0.16), t.error, t.error.alpha(0.24)),
        Kind::Glass => (
            Color::WHITE.alpha(0.14),
            Color::WHITE,
            Color::WHITE.alpha(0.24),
        ),
    };
    let mut b = row()
        .h(38.0)
        .px(16.0)
        .gap(8.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(bg)
        .hover(hover)
        .press_scale(0.96)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer);
    if kind == Kind::Glass {
        b = b.border(1.0, Color::WHITE.alpha(0.22));
    }
    if let Some(g) = glyph {
        b = b.child(icon(g, 17.0).color(fg));
    }
    b.child(text(label).font(ty::BUTTON).color(fg))
}

/// A round icon-only button with a tooltip.
pub fn icon_button(t: &Theme, glyph: &'static Icon, label: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .hover(t.hover)
        .press_scale(0.9)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .child(icon(glyph, (size * 0.5).round()).color(t.text))
}

/// A round secondary button: the same fill and height as a `Kind::Secondary` pill, icon only,
/// with a tooltip. Header action rows use it after their labelled pills so every secondary
/// action reads as one weight.
pub fn icon_pill(t: &Theme, glyph: &'static Icon, label: &str) -> El {
    el().size(38.0, 38.0)
        .radius(19.0)
        .center()
        .fill(t.raised)
        .hover(t.overlay)
        .press_scale(0.94)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .child(icon(glyph, 17.0).color(t.text))
}

/// The same over video: white glyph on a translucent disc.
pub fn overlay_button(glyph: &'static Icon, label: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .hover(Color::WHITE.alpha(0.16))
        .press_scale(0.88)
        .role("button")
        .label(label)
        .help(label)
        .cursor(rune::Cursor::Pointer)
        .child(icon(glyph, (size * 0.52).round()).color(Color::WHITE))
}

pub fn chip(t: &Theme, label: &str, selected: bool) -> El {
    let (bg, fg) = if selected {
        (t.text, t.bg)
    } else {
        (t.raised, t.text)
    };
    row()
        .h(34.0)
        .px(14.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(bg)
        .hover(if selected { bg } else { t.overlay })
        .press_scale(0.95)
        .motion(motion::SNAP)
        .role("tab")
        .checked(selected)
        .label(label)
        .cursor(rune::Cursor::Pointer)
        .child(
            text(label)
                .font(if selected {
                    ty::SMALL_STRONG
                } else {
                    ty::SMALL
                })
                .color(fg),
        )
}

/// A wash of a picture's colours behind the top of a page, as YouTube Music's: its two
/// sampled colours across the top, fading into the page. Plain gradients, so scrolling over
/// it costs nothing extra. `top` places it relative to its parent; a `height` of 0 fills the
/// parent (with a little bleed below).
pub fn wash(t: &Theme, swatch: crate::images::Swatch, top: f32, height: f32) -> El {
    let rgb = |c: [u8; 3]| crate::theme::rgb((c[0], c[1], c[2]));
    let strength = if t.dark { 0.5 } else { 0.32 };
    let (a, b) = (rgb(swatch.0).alpha(strength), rgb(swatch.1).alpha(strength));
    let mut w = el().key("page-wash");
    w = if height > 0.0 {
        w.pin(Some(0.0), Some(top), Some(0.0), None).h(height)
    } else {
        w.pin(Some(0.0), Some(top), Some(0.0), Some(-40.0))
    };
    w.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, a), (1.0, b)]),
    )
    .child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .gradient(t.bg.alpha(0.0), t.bg),
    )
}

pub fn badge(text_: &str, bg: Color, fg: Color) -> El {
    row()
        .h(20.0)
        .px(7.0)
        .center_y()
        .radius(sz::R_XS)
        .fill(bg)
        .child(text(text_).font(ty::BADGE).color(fg))
}

/// A switch with a knob that springs across.
pub fn switch(t: &Theme, key: &str, on: bool) -> El {
    let knob = el()
        .key(format!("{key}-knob"))
        .size(18.0, 18.0)
        .radius(9.0)
        .fill(if on { t.on_accent } else { Color::WHITE })
        .shadow(1.0, 3.0, Color::BLACK.alpha(0.25))
        .absolute(if on { 21.0 } else { 3.0 }, 3.0);
    el().key(key.to_owned())
        .role("switch")
        .checked(on)
        .focusable(true)
        .size(42.0, 24.0)
        .radius(12.0)
        .fill(if on { t.accent } else { t.overlay })
        .motion(motion::POP)
        .cursor(rune::Cursor::Pointer)
        .child(knob)
}

/// A setting row: title, optional description, and a control on the right.
pub fn setting_row(t: &Theme, title: &str, detail: &str, control: El) -> El {
    let mut words = col()
        .grow(1.0)
        .shrink()
        .gap(3.0)
        .child(text(title).font(ty::BODY_STRONG).color(t.text));
    if !detail.is_empty() {
        words = words.child(text(detail).font(ty::SMALL).color(t.muted).wrap());
    }
    row()
        .w_full()
        .py(12.0)
        .gap(24.0)
        .center_y()
        .child(words)
        .child(control)
}

/// A horizontal slider. `on_change` gets the new value in `0..=1` while dragging.
pub fn slider(
    t: &Theme,
    key: &str,
    value: f32,
    width: f32,
    on_change: fn(&mut App, f32, bool),
) -> El {
    let v = value.clamp(0.0, 1.0);
    let track = el()
        .w(width)
        .h(4.0)
        .radius(2.0)
        .fill(t.overlay)
        .child(el().w(width * v).h(4.0).radius(2.0).fill(t.accent));
    let knob = el()
        .size(16.0, 16.0)
        .radius(8.0)
        .fill(Color::WHITE)
        .shadow(1.0, 4.0, Color::BLACK.alpha(0.35))
        .absolute(width * v - 8.0, 2.0);
    el().key(key.to_owned())
        .w(width)
        .h(20.0)
        .role("slider")
        .range_value(v as f64, 0.0, 1.0)
        .cursor(rune::Cursor::Pointer)
        .child(el().absolute(0.0, 8.0).child(track))
        .child(knob)
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            on_change(
                s,
                (d.x / d.w.max(1.0)).clamp(0.0, 1.0),
                d.phase == Phase::Up,
            );
        })
}

/// A segmented control; `on_pick` receives the index.
pub fn segmented(
    t: &Theme,
    key: &str,
    labels: &[&str],
    selected: usize,
    on_pick: fn(&mut App, usize),
) -> El {
    let mut r = row()
        .key(key.to_owned())
        .padding(3.0)
        .gap(2.0)
        .radius(sz::R_PILL)
        .fill(t.raised)
        .focus_group();
    for (i, l) in labels.iter().enumerate() {
        let on = i == selected;
        r = r.child(
            row()
                .key(format!("{key}-{i}"))
                .h(30.0)
                .px(14.0)
                .center()
                .radius(sz::R_PILL)
                .fill(if on { t.overlay } else { Color::TRANSPARENT })
                .shadow(
                    if on { 1.0 } else { 0.0 },
                    if on { 4.0 } else { 0.0 },
                    Color::BLACK.alpha(if on { 0.2 } else { 0.0 }),
                )
                .hover(if on { t.overlay } else { t.hover })
                .motion(motion::SNAP)
                .role("radio")
                .checked(on)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| on_pick(s, i))
                .child(
                    text(*l)
                        .font(if on { ty::SMALL_STRONG } else { ty::SMALL })
                        .color(if on { t.text } else { t.muted }),
                ),
        );
    }
    r
}

pub fn section_header(t: &Theme, title: &str, subtitle: Option<&str>) -> El {
    let mut c = col().gap(2.0).child(text(title).font(ty::H2).color(t.text));
    if let Some(s) = subtitle {
        c = c.child(text(s).font(ty::SMALL).color(t.muted));
    }
    c
}

pub fn page_title(t: &Theme, title: &str, subtitle: Option<&str>) -> El {
    let mut c = col()
        .gap(4.0)
        .pb(8.0)
        .child(text(title).font(ty::H1).color(t.text));
    if let Some(s) = subtitle {
        c = c.child(text(s).font(ty::BODY).color(t.muted));
    }
    c
}

/// A card surface.
pub fn panel(t: &Theme) -> El {
    col()
        .radius(sz::R_PANEL)
        .fill(t.surface)
        .border(1.0, t.hairline)
}

pub fn empty_state(t: &Theme, glyph: &'static Icon, title: &str, body: &str) -> El {
    col()
        .w_full()
        .py(64.0)
        .gap(12.0)
        .center()
        .transition(Transition::scale(0.96))
        .child(
            el().size(72.0, 72.0)
                .radius(36.0)
                .fill(t.accent_soft)
                .center()
                .child(icon(glyph, 32.0).color(t.accent)),
        )
        .child(text(title).font(ty::H3).color(t.text))
        .child(
            text(body)
                .font(ty::BODY)
                .color(t.muted)
                .max_w(460.0)
                .wrap()
                .align(rune::Align::Center),
        )
}

/// A soft pulse for loading placeholders.
pub const PULSE: Cycle = Cycle {
    period: 1.4,
    phase: 0.0,
    stops: &[(0.0, 0.55), (0.5, 1.0), (1.0, 0.55)],
    still: 0.8,
    fps: 30.0,
};

/// A placeholder block with a soft glint gliding across it, as Android's `shimmer`.
pub fn shimmer_block(t: &Theme, w: f32, h: f32, radius: f32) -> El {
    let base = t.raised;
    let glint = base.mix(t.text, 0.09);
    let band = (w * 0.9).max(120.0);
    el().w(w)
        .h(h)
        .radius(radius)
        .clip_rounded(radius)
        .fill(base)
        .child(
            el().absolute(0.0, 0.0)
                .w(band)
                .h(h)
                .linear_gradient(
                    std::f32::consts::FRAC_PI_2,
                    [(0.0, base.alpha(0.0)), (0.5, glint), (1.0, base.alpha(0.0))],
                )
                .looping(rune::LoopSpec::slide(1.6, [-band, 0.0], [w + band, 0.0])),
        )
}

/// A loading card shaped like the cards that replace it: 16:9 with a channel avatar for
/// videos, square for music and stations.
pub fn skeleton_card(t: &Theme, width: f32, i: usize, square: bool) -> El {
    let art_h = if square { width } else { width * 9.0 / 16.0 };
    let lines = col()
        .gap(8.0)
        .grow(1.0)
        .child(shimmer_block(
            t,
            (width - if square { 0.0 } else { 46.0 }) * 0.82,
            14.0,
            6.0,
        ))
        .child(shimmer_block(
            t,
            (width - if square { 0.0 } else { 46.0 }) * 0.5,
            12.0,
            6.0,
        ));
    let mut info = row().w(width).gap(10.0).pt(2.0);
    if !square {
        info = info.child(shimmer_block(t, 36.0, 36.0, 18.0));
    }
    col()
        .key(format!("skeleton-{i}"))
        .w(width)
        .gap(12.0)
        .label("Loading…")
        .child(shimmer_block(t, width, art_h, sz::R_CARD))
        .child(info.child(lines))
}

pub fn count(n: u64) -> String {
    vidcue_core::compact_count(n)
}

pub fn duration_text(m: &Media) -> Option<String> {
    if m.live {
        return Some("Live".into());
    }
    m.duration.map(|d| crate::player::mpv::clock(d as f64))
}

/// "Channel · 1.2M views · 3 years ago", by the user's card settings.
pub fn meta_line(app: &App, m: &Media) -> String {
    meta_parts(app, m, true)
}

/// How long ago an item was uploaded, as Android's cards say it ("3 days ago"). Provider text
/// wins (it can be hour-precise); otherwise the upload date is counted from today.
pub fn upload_age(m: &Media) -> Option<String> {
    if !m.published_text.is_empty() {
        return Some(m.published_text.clone());
    }
    let d = m
        .upload_date
        .as_deref()
        .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))?;
    let (y, mo, da) = (
        d[..4].parse::<i64>().ok()?,
        d[4..6].parse::<i64>().ok()?,
        d[6..].parse::<i64>().ok()?,
    );
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64
        / 86_400;
    Some(age_text(today - days_from_civil(y, mo, da)))
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn age_text(days: i64) -> String {
    let (n, unit) = match days.max(0) {
        0 => return "Today".into(),
        1 => return "Yesterday".into(),
        d if d < 7 => (d, "day"),
        d if d < 31 => (d / 7, "week"),
        d if d < 365 => (d / 30, "month"),
        d => (d / 365, "year"),
    };
    let n = n.max(1);
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// The meta line, with or without the upload age (cards give the age its own line).
fn meta_parts(app: &App, m: &Media, with_age: bool) -> String {
    let info = &app.config.card_info;
    let mut parts: Vec<String> = Vec::new();
    if info.channel && !m.creator.is_empty() {
        parts.push(m.creator.clone());
    }
    if info.views {
        if !m.views_text.is_empty() {
            parts.push(m.views_text.clone());
        } else if let Some(v) = m.view_count {
            parts.push(format!("{} views", count(v)));
        }
    }
    if info.upload_date
        && with_age
        && let Some(age) = upload_age(m)
    {
        parts.push(age);
    }
    if info.section && !m.section.is_empty() {
        parts.push(m.section.clone());
    }
    parts.join(" · ")
}

/// An album's or playlist's line under its title, as YouTube Music writes it: its kind once,
/// then the artist (or owner), else the release year: "Album · Kitchen Atlas", "Album · 2024".
pub fn collection_meta(m: &Media) -> String {
    let mut parts = vec![kind_label(m.kind).to_owned()];
    if !m.creator.is_empty() {
        parts.push(m.creator.clone());
    } else if let Some(y) = release_year(m) {
        parts.push(y);
    }
    parts.join(" · ")
}

/// The release year, from the upload date ("20240131") or a bare year in the provider text.
pub fn release_year(m: &Media) -> Option<String> {
    let year = |s: &str| {
        (s.len() >= 4 && s[..4].bytes().all(|b| b.is_ascii_digit())).then(|| s[..4].to_owned())
    };
    m.upload_date
        .as_deref()
        .and_then(year)
        .or_else(|| year(m.published_text.trim()).filter(|_| m.published_text.trim().len() == 4))
}

fn kind_label(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Playlist => "Playlist",
        MediaKind::Album => "Album",
        MediaKind::Artist => "Artist",
        MediaKind::Channel => "Channel",
        MediaKind::Station => "Station",
        MediaKind::Song => "Song",
        MediaKind::Video => "Video",
    }
}

/// The ⋮ menu for a media item.
pub fn media_menu(app: &App, m: &Media) -> Vec<MenuItem> {
    let b = || Box::new(m.clone());
    let mut items = Vec::new();
    let item = |label: &str, icon: &'static Icon, action: MenuAction| MenuItem {
        label: label.into(),
        icon: Some(icon),
        action,
        checked: false,
    };
    if !m.collection() {
        items.push(item("Play", &ic::PLAY, MenuAction::Play(b())));
        if m.kind == MediaKind::Video {
            items.push(item(
                "Play as audio",
                &ic::MUSIC,
                MenuAction::PlayAudio(b()),
            ));
            items.push(item("Preview", &ic::MINI, MenuAction::Preview(b())));
        }
        items.push(item("Play next", &ic::NEXT, MenuAction::PlayNext(b())));
        items.push(item("Add to queue", &ic::QUEUE, MenuAction::Enqueue(b())));
    }
    let saved = app.saved_urls.contains(&m.url);
    items.push(item(
        if saved { "Remove from saved" } else { "Save" },
        if saved {
            &ic::BOOKMARK_FILLED
        } else {
            &ic::BOOKMARK
        },
        MenuAction::Save(b()),
    ));
    if m.kind != MediaKind::Station && !m.live {
        if !m.collection() {
            items.push(item(
                "Download video",
                &ic::DOWNLOAD,
                MenuAction::Download(b(), false),
            ));
        }
        items.push(item(
            "Download audio",
            &ic::MUSIC,
            MenuAction::Download(b(), true),
        ));
        if !m.collection() {
            items.push(item(
                "Add to playlist…",
                &ic::PLUS,
                MenuAction::PickPlaylist(b()),
            ));
        }
    }
    if !m.channel_id.is_empty() {
        items.push(item(
            "Go to channel",
            &ic::USER,
            MenuAction::OpenChannel(b()),
        ));
    }
    if m.kind != MediaKind::Station && (!m.channel_id.is_empty() || !m.creator.is_empty()) {
        items.push(item(
            "Hide this channel",
            &ic::CLOSE,
            MenuAction::HideChannel(b()),
        ));
    }
    items.push(item(
        "Copy link",
        &ic::LINK,
        MenuAction::CopyLink(m.url.clone()),
    ));
    items.push(item(
        "Open in browser",
        &ic::EXTERNAL,
        MenuAction::OpenInBrowser(m.url.clone()),
    ));
    items
}

/// The playlist picker: the library's playlists, a new one, then offline playlists.
pub fn playlist_menu(app: &App, m: &Media) -> Vec<MenuItem> {
    let b = || Box::new(m.clone());
    let mut items = Vec::new();
    for p in app
        .library
        .local
        .playlists
        .iter()
        .filter(|p| !p.member() || p.shared)
        .take(12)
    {
        items.push(MenuItem {
            label: p.title.clone(),
            icon: Some(&ic::LIBRARY),
            action: MenuAction::AddToLocal(b(), p.id.clone()),
            checked: false,
        });
    }
    items.push(MenuItem {
        label: "New playlist".into(),
        icon: Some(&ic::PLUS),
        action: MenuAction::NewLocalWith(b()),
        checked: false,
    });
    for p in app.library.playlists.iter().take(8) {
        items.push(MenuItem {
            label: p.title.clone(),
            icon: Some(&ic::DOWNLOAD),
            action: MenuAction::AddToPlaylist(b(), p.id.to_string()),
            checked: false,
        });
    }
    items.push(MenuItem {
        label: "New offline playlist".into(),
        icon: Some(&ic::DOWNLOAD),
        action: MenuAction::NewPlaylistWith(b()),
        checked: false,
    });
    items
}

pub fn open_menu(s: &mut App, anchor: String, items: Vec<MenuItem>) {
    if s.menu.as_ref().is_some_and(|m| m.anchor == anchor) {
        s.menu = None;
    } else {
        s.menu = Some(MenuState { anchor, items });
    }
}

/// Where a card sits, for its keys, context and artwork shape.
#[derive(Clone)]
pub struct CardCtx {
    pub key: String,
    pub width: f32,
    pub tab: crate::app::Tab,
    pub siblings: std::rc::Rc<Vec<Media>>,
}

/// An artwork-led media card: thumbnail with duration, title, creator and meta. It lifts on
/// hover, shows its ⋮ button, and (for videos, when enabled) plays a muted preview in place.
/// Whether `m` sits on its own creator's channel or artist page, where naming the creator on
/// every card only repeats the page header. Items whose channel is unknown count as the
/// page's own (a channel page lists its uploads).
pub fn on_own_page(app: &App, m: &Media) -> bool {
    let crate::app::Route::Feed(r) = &app.route else {
        return false;
    };
    crate::ui::profile::channel_of(r)
        .is_some_and(|id| m.channel_id.is_empty() || m.channel_id == id)
}

pub fn media_card(app: &App, m: &Media, cx: &CardCtx) -> El {
    let t = &app.theme;
    let square = matches!(
        m.kind,
        MediaKind::Song | MediaKind::Album | MediaKind::Artist | MediaKind::Station
    );
    let round = matches!(m.kind, MediaKind::Artist | MediaKind::Channel);
    let size = if square { Size::SQUARE } else { Size::CARD };
    let art_h = if square {
        cx.width
    } else {
        cx.width * 9.0 / 16.0
    };
    let radius = if round { art_h / 2.0 } else { sz::R_CARD };
    let key = cx.key.clone();
    if m.kind == MediaKind::Station {
        return station_card(app, m, cx);
    }
    let mut art = el()
        .key(format!("{key}-art"))
        .w(cx.width)
        .h(art_h)
        .radius(radius)
        .clip_rounded(radius)
        .fill(t.raised)
        .matched(format!("art-{}", m.url));
    if app.config.thumbnails {
        if let Some(img) = app.images.get(&thumb_url(m, size), size) {
            art = art.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                    .transition(Transition::opacity()),
            );
        } else {
            art = art.child(art_fallback(t, m, 30.0));
        }
    } else {
        art = art.child(art_fallback(t, m, 30.0));
    }
    if let Some(p) = crate::player::preview::surface_for(app, &m.url) {
        art = art.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .native_surface(p, rune::SurfaceFit::Fill)
                .transition(Transition::opacity()),
        );
    }
    // Albums and playlists name their kind once, in the line under the title, and carry no
    // song-length badge; round (artist/channel) art never carries badges.
    if let Some(d) = duration_text(m).filter(|_| {
        app.config.card_info.duration && m.kind != MediaKind::Station && !m.collection() && !round
    }) {
        let live = m.live;
        art = art.child(el().pin(None, None, Some(8.0), Some(8.0)).child(badge(
            &d,
            if live {
                t.error
            } else {
                Color::BLACK.alpha(0.72)
            },
            Color::WHITE,
        )));
    }
    let more_key = format!("{key}-more");
    let menu_items = media_menu(app, m);
    // On round art the button sits inside the circle (on the 45° chord), not in the clipped
    // corner of its bounding square.
    let inset = if round { radius * 0.293 } else { 8.0 };
    let more = el()
        .key(more_key.clone())
        .pin(None, Some(inset), Some(inset), None)
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .fill(Color::BLACK.alpha(0.55))
        .group_opacity(0.0, 1.0)
        .press_scale(0.9)
        .role("button")
        .label("More actions")
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| open_menu(s, more_key.clone(), menu_items.clone()))
        .child(icon(&ic::MORE, 16.0).color(Color::WHITE));
    art = art.child(more);

    let title = text(&m.title).font(ty::TITLE).color(t.text).max_lines(2);
    let mut words = col().gap(3.0).w_full().shrink().child(title);
    // On a creator's own page every card is theirs: no avatar or name repeated on each one.
    let own_page = on_own_page(app, m);
    if m.kind == MediaKind::Video && !m.collection() {
        // YouTube's two muted lines: the channel, then "978K views · 3 days ago".
        let info = &app.config.card_info;
        if info.channel && !own_page && !m.creator.is_empty() {
            words = words.child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1));
        }
        let mut stats: Vec<String> = Vec::new();
        if info.views {
            if !m.views_text.is_empty() {
                stats.push(m.views_text.clone());
            } else if let Some(v) = m.view_count {
                stats.push(format!("{} views", count(v)));
            }
        }
        if info.upload_date
            && !m.live
            && let Some(age) = upload_age(m)
        {
            stats.push(age);
        }
        if info.section && !m.section.is_empty() {
            stats.push(m.section.clone());
        }
        if !stats.is_empty() {
            words = words.child(
                text(stats.join(" · "))
                    .font(ty::SMALL)
                    .color(t.muted)
                    .max_lines(1),
            );
        }
    } else {
        let meta = if m.collection() {
            collection_meta(m)
        } else {
            meta_parts(app, m, true)
        };
        if !meta.is_empty() {
            words = words.child(text(meta).font(ty::SMALL).color(t.muted).max_lines(1));
        }
    }
    if app.config.card_info.description && !m.description.is_empty() {
        words = words.child(
            text(&m.description)
                .font(ty::SMALL)
                .color(t.faint)
                .max_lines(2),
        );
    }
    let mut info = row().w(cx.width).gap(10.0).pt(10.0);
    if m.kind == MediaKind::Video && !m.collection() && !own_page {
        if let Some(avatar) = Some(m.channel_thumbnail.as_str())
            .filter(|u| !u.is_empty())
            .and_then(|u| app.images.get(u, Size::AVATAR))
        {
            info = info.child(
                el().size(32.0, 32.0)
                    .radius(16.0)
                    .clip_rounded(16.0)
                    .fill(t.raised)
                    .pixels_fit(avatar.pixels(), rune::SurfaceFit::Fill),
            );
        } else if !m.creator.is_empty() {
            let initial: String = m.creator.chars().take(1).collect::<String>().to_uppercase();
            info = info.child(
                el().size(32.0, 32.0)
                    .radius(16.0)
                    .fill(t.accent_soft)
                    .center()
                    .child(text(initial).font(ty::SMALL_STRONG).color(t.accent)),
            );
        }
    }
    info = info.child(words);

    let media = m.clone();
    let siblings = cx.siblings.clone();
    let tab = cx.tab;
    let hover_media = m.clone();
    col()
        .key(key)
        .w(cx.width)
        .hover_group()
        .role("listitem")
        .label(m.title.as_str())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .press_scale(0.975)
        .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &siblings))
        .on_hover_change(move |s: &mut App, inside: bool, tx: &mut Tx| {
            crate::player::preview::hover(s, &hover_media, inside, tx)
        })
        .child(
            el().w(cx.width)
                .h(art_h)
                .radius(radius)
                .shadow(0.0, 0.0, t.shadow)
                .child(art),
        )
        .child(info)
}

/// What a station is airing right now, when it is the one playing and its stream names the
/// track (ICY metadata arrives as mpv's media title).
pub fn station_now(app: &App, m: &Media) -> Option<String> {
    let now = app.player.now.as_ref()?;
    if now.media.url != m.url {
        return None;
    }
    app.player
        .snap
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != m.title && !s.starts_with("http"))
        .map(str::to_owned)
}

/// The tint behind a station's logo: its picture's own colours once sampled, else the
/// title-seeded pair the art fallback uses, both pulled toward the page so the logo reads.
fn station_tint(app: &App, m: &Media) -> (Color, Color) {
    let t = &app.theme;
    let url = thumb_url(m, Size::SQUARE);
    let base = |c: [u8; 3]| crate::theme::rgb((c[0], c[1], c[2]));
    let (a, b) = match app.images.swatch(&url) {
        Some((l, r)) => (base(l), base(r)),
        None => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            m.title.hash(&mut h);
            let v = h.finish();
            let hue = (v % 360) as f32 / 360.0 * std::f32::consts::TAU;
            let c = 0.10;
            let l = if t.dark { 0.42 } else { 0.78 };
            let a = Color::from_oklab([l, c * hue.cos(), c * hue.sin(), 1.0]);
            let b =
                Color::from_oklab([l - 0.12, c * (hue + 0.8).cos(), c * (hue + 0.8).sin(), 1.0]);
            (a, b)
        }
    };
    let pull = if t.dark { 0.55 } else { 0.35 };
    (a.mix(t.bg, pull), b.mix(t.bg, pull + 0.1))
}

/// A radio station card, shaped like an album card: its picture fills the square at the card
/// radius. A small logo (under [`STATION_LOGO_MIN`] px) would blur when stretched, so it sits
/// contained on a tint sampled from its own colours instead. Every station is live, so a LIVE
/// badge would say nothing; only the playing station is marked, with the equaliser and
/// "Playing". The line under the name is what is on air when the stream says, else
/// "Genre · Country".
pub fn station_card(app: &App, m: &Media, cx: &CardCtx) -> El {
    let t = &app.theme;
    let key = cx.key.clone();
    let side = cx.width;
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    let picture = app
        .images
        .get(&thumb_url(m, Size::SQUARE), Size::SQUARE)
        .filter(|_| app.config.thumbnails);
    let small = picture
        .as_ref()
        .and_then(|img| img.size())
        .is_some_and(|[w, h]| w.min(h) < STATION_LOGO_MIN);
    let mut art = el()
        .key(format!("{key}-art"))
        .w(side)
        .h(side)
        .radius(sz::R_CARD)
        .clip_rounded(sz::R_CARD)
        .fill(t.raised)
        .matched(format!("art-{}", m.url));
    art = match picture {
        Some(img) if small => {
            let (a, b) = station_tint(app, m);
            let logo_side = (side * 0.62).round();
            let r = (logo_side * 0.14).max(8.0);
            art.linear_gradient(0.75, [(0.0, a), (1.0, b)])
                .center()
                .child(
                    el().size(logo_side, logo_side)
                        .radius(r)
                        .clip_rounded(r)
                        .shadow(0.0, 10.0, Color::BLACK.alpha(0.28))
                        .child(
                            el().w_full()
                                .h_full()
                                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                                .transition(Transition::opacity()),
                        ),
                )
        }
        Some(img) => art.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill)
                .transition(Transition::opacity()),
        ),
        None => art.child(art_fallback(t, m, side * 0.22)),
    };
    let more_key = format!("{key}-more");
    let menu_items = media_menu(app, m);
    if playing {
        // The playing station's artwork dims under its equaliser, so it reads as "on".
        art = art.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::BLACK.alpha(0.35))
                .inert(),
        );
    }
    art = art.child(
        el().key(more_key.clone())
            .pin(None, Some(8.0), Some(8.0), None)
            .size(32.0, 32.0)
            .radius(16.0)
            .center()
            .fill(Color::BLACK.alpha(0.55))
            .group_opacity(0.0, 1.0)
            .press_scale(0.9)
            .role("button")
            .label("More actions")
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App| open_menu(s, more_key.clone(), menu_items.clone()))
            .child(icon(&ic::MORE, 16.0).color(Color::WHITE)),
    );
    // A play mark on hover; the playing station keeps its equaliser showing.
    art = art.child(
        el().pin(None, None, Some(10.0), Some(10.0))
            .size(40.0, 40.0)
            .radius(20.0)
            .center()
            .fill(if playing { t.accent } else { Color::WHITE })
            .group_opacity(if playing { 1.0 } else { 0.0 }, 1.0)
            .shadow(0.0, 6.0, Color::BLACK.alpha(0.3))
            .child(if playing {
                equalizer(t.on_accent, 14.0)
            } else {
                icon(&ic::PLAY, 18.0).color(Color::BLACK)
            }),
    );
    let line = match (station_now(app, m), playing) {
        (Some(track), _) => track,
        (None, true) => "Playing".to_owned(),
        (None, false) => {
            let s = station_subtitle(m);
            if s.is_empty() { "Radio".to_owned() } else { s }
        }
    };
    let mut sub = row().gap(6.0).center_y().min_w(0.0);
    if playing {
        sub = sub.child(text("Playing").font(ty::SMALL_STRONG).color(t.accent));
        if line != "Playing" {
            sub = sub.child(text("·").font(ty::SMALL).color(t.faint));
        }
    }
    if !(playing && line == "Playing") {
        sub = sub.child(
            text(line)
                .font(ty::SMALL)
                .color(if playing { t.text } else { t.muted })
                .max_lines(1)
                .shrink(),
        );
    }
    let words = col()
        .gap(3.0)
        .w(side)
        .pt(10.0)
        .child(text(&m.title).font(ty::TITLE).color(t.text).max_lines(1))
        .child(sub);
    let media = m.clone();
    let siblings = cx.siblings.clone();
    let tab = cx.tab;
    col()
        .key(key)
        .w(side)
        .hover_group()
        .role("listitem")
        .label(m.title.as_str())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .press_scale(0.975)
        .on_press(move |s: &mut App| crate::player::actions::open_item(s, tab, &media, &siblings))
        .child(
            el().w(side)
                .h(side)
                .radius(sz::R_CARD)
                .shadow(0.0, 0.0, t.shadow)
                .child(art),
        )
        .child(words)
}

/// Below this many pixels on its short side a station picture is a logo, not a photo: it is
/// shown contained on a tint rather than stretched across the card.
pub const STATION_LOGO_MIN: u32 = 160;

/// A station's line when nothing is known to be on air: "Genre · Country". cliamp names the
/// genre in the creator slot; radio-browser puts the country there and its tags in the
/// description, so the first tag is the genre.
pub fn station_subtitle(m: &Media) -> String {
    let cap = |s: &str| {
        let s = s.trim();
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().chain(c).collect::<String>(),
            None => String::new(),
        }
    };
    let generic = |s: &str| {
        let s = s.trim().to_lowercase();
        s.is_empty() || s == "cliamp radio" || s == "internet radio"
    };
    let tags = m.description.trim();
    // radio-browser tags are a lower-case list ("jazz,smooth jazz"); a cliamp description is
    // prose, so it never counts as tags.
    let tag_list = !tags.is_empty()
        && tags == tags.to_lowercase()
        && !tags.contains(". ")
        && tags.len() <= 160;
    let first_tag = tag_list
        .then(|| {
            tags.split([',', ';', '/'])
                .next()
                .unwrap_or_default()
                .trim()
        })
        .filter(|g| !g.is_empty() && g.len() <= 24 && g.split_whitespace().count() <= 3);
    let creator = m.creator.split([',', '/', ';']).next().unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    match first_tag {
        // radio-browser: tags hold the genre, the creator slot holds the country.
        Some(g) => {
            parts.push(cap(g));
            if !generic(creator) && !creator.eq_ignore_ascii_case(g) {
                parts.push(cap(creator));
            }
        }
        _ if !generic(creator) => parts.push(cap(creator)),
        _ => {}
    }
    parts.join(" · ")
}

/// Artwork for an item whose picture is missing (or switched off): a two-colour gradient
/// seeded by the item's title, so every card stays distinct and colourful instead of a grey
/// tile, with its kind's glyph faintly on top. It fills its parent.
pub fn art_fallback(t: &Theme, m: &Media, glyph: f32) -> El {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let seed = if m.title.is_empty() { &m.url } else { &m.title };
    seed.hash(&mut h);
    let v = h.finish();
    let hue = |n: u64| (n % 360) as f32 / 360.0 * std::f32::consts::TAU;
    let (h1, h2) = (hue(v), hue(v >> 16) * 0.35 + hue(v) + 0.9);
    let (l1, l2, c) = if t.dark {
        (0.46, 0.30, 0.11)
    } else {
        (0.74, 0.58, 0.09)
    };
    let a = Color::from_oklab([l1, c * h1.cos(), c * h1.sin(), 1.0]);
    let b = Color::from_oklab([l2, c * h2.cos(), c * h2.sin(), 1.0]);
    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .linear_gradient(0.7, [(0.0, a), (1.0, b)])
        .child(icon(placeholder_icon(m.kind), glyph).color(Color::WHITE.alpha(0.55)))
}

fn placeholder_icon(k: MediaKind) -> &'static Icon {
    match k {
        MediaKind::Song | MediaKind::Album => &ic::MUSIC,
        MediaKind::Station => &ic::RADIO,
        MediaKind::Artist | MediaKind::Channel => &ic::USER,
        MediaKind::Playlist => &ic::QUEUE,
        MediaKind::Video => &ic::PLAY,
    }
}

/// The "this one is playing" mark every list shares: three equaliser bars in the accent
/// colour, bouncing while motion is allowed (they hold mid-height under reduced motion).
/// Use it wherever a row, card or number marks the item that is playing.
pub fn now_playing_marker(t: &Theme) -> El {
    equalizer(t.accent, 16.0)
}

/// [`now_playing_marker`] in any colour and height (white over dimmed artwork).
pub fn equalizer(color: Color, h: f32) -> El {
    let bar_w = (h * 0.2).round().max(2.0);
    // Each bar is a clipped window over a taller bar that rises and drops back, out of step
    // with its neighbours, so the three never move together.
    let bar = |i: usize, period: f64, low: f32, high: f32| {
        el().key(format!("eq-{i}"))
            .w(bar_w)
            .h(h)
            .radius(bar_w / 2.0)
            .clip_rounded(bar_w / 2.0)
            .child(
                el().absolute(0.0, 0.0)
                    .w(bar_w)
                    .h(h)
                    .radius(bar_w / 2.0)
                    .fill(color)
                    .looping(
                        rune::LoopSpec::slide(period, [0.0, h * low], [0.0, h * high])
                            .easing(rune::Easing::EASE_OUT),
                    ),
            )
    };
    row()
        .key("now-playing-marker")
        .h(h)
        .gap((bar_w * 0.6).round().max(1.5))
        .items_end()
        .label("Playing")
        .child(bar(0, 0.82, 0.62, 0.12))
        .child(bar(1, 1.06, 0.30, 0.0))
        .child(bar(2, 0.94, 0.55, 0.22))
}

/// A compact row for lists: queue, history, songs, stations, search results in list mode.
pub fn media_row(app: &App, m: &Media, key: &str, trailing: Option<El>) -> El {
    let t = &app.theme;
    let square = matches!(
        m.kind,
        MediaKind::Song | MediaKind::Album | MediaKind::Station | MediaKind::Artist
    );
    let (w, h) = if square { (52.0, 52.0) } else { (92.0, 52.0) };
    let size = if square { Size::SQUARE } else { Size::CARD };
    let mut art = el()
        .w(w)
        .h(h)
        .radius(sz::R_SM)
        .clip_rounded(sz::R_SM)
        .fill(t.raised)
        .center();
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
    } else {
        art = art.child(art_fallback(t, m, 18.0));
    }
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    // The art doubles as the play cue, as in YouTube Music's lists: a dimmed play mark on
    // hover, an accent speaker on the one playing.
    art = art.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(Color::BLACK.alpha(0.45))
            .group_opacity(if playing { 1.0 } else { 0.0 }, 1.0)
            .child(if playing {
                equalizer(Color::WHITE, 16.0)
            } else {
                icon(&ic::PLAY, 18.0).color(Color::WHITE)
            }),
    );
    let meta = if m.collection() {
        collection_meta(m)
    } else {
        meta_line(app, m)
    };
    let mut words = col().grow(1.0).shrink().gap(2.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(if playing { t.accent } else { t.text })
            .max_lines(1),
    );
    if !meta.is_empty() {
        words = words.child(text(meta).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    let more_key = format!("{key}-more");
    let menu_items = media_menu(app, m);
    let mut r = row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(14.0)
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
    if let Some(tr) = trailing {
        r = r.child(tr);
    }
    // One trailing layout for every list, as YouTube Music's: the duration right-aligned in a
    // fixed column (so durations line up down the list), then the ⋮ that shows on hover.
    let duration = duration_text(m).filter(|_| !m.collection());
    r.child(
        el().w(DURATION_COL).items_end().child(
            text(duration.unwrap_or_default())
                .font(ty::NUM)
                .color(t.muted),
        ),
    )
    .child(more_button(t, more_key, menu_items))
}

/// The ⋮ at the end of a list row: invisible until the row is hovered (or focused).
fn more_button(t: &Theme, key: String, items: Vec<MenuItem>) -> El {
    el().key(key.clone())
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .group_opacity(0.0, 1.0)
        .hover(t.hover)
        .role("button")
        .label("More actions")
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| open_menu(s, key.clone(), items.clone()))
        .child(icon(&ic::MORE, 16.0).color(t.muted))
}

/// A Quick picks row, as YouTube Music's: square art (the play cue on hover, the equaliser
/// while playing), the title, then "Artist · 3:30" under it, and the hover ⋮. No duration
/// column, so nothing floats far from the words in a narrow grid column.
pub fn pick_row(app: &App, m: &Media, key: &str) -> El {
    let t = &app.theme;
    let size = Size::SQUARE;
    let mut art = el()
        .w(48.0)
        .h(48.0)
        .radius(sz::R_SM)
        .clip_rounded(sz::R_SM)
        .fill(t.raised);
    match app
        .images
        .get(&thumb_url(m, size), size)
        .filter(|_| app.config.thumbnails)
    {
        Some(img) => {
            art = art.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
            )
        }
        None => art = art.child(art_fallback(t, m, 18.0)),
    }
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    art = art.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(Color::BLACK.alpha(0.45))
            .group_opacity(if playing { 1.0 } else { 0.0 }, 1.0)
            .child(if playing {
                equalizer(Color::WHITE, 16.0)
            } else {
                icon(&ic::PLAY, 18.0).color(Color::WHITE)
            }),
    );
    let mut meta: Vec<String> = Vec::new();
    if !m.creator.is_empty() {
        meta.push(m.creator.clone());
    }
    if let Some(d) = duration_text(m).filter(|_| !m.collection()) {
        meta.push(d);
    }
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(if playing { t.accent } else { t.text })
            .max_lines(1),
    );
    if !meta.is_empty() {
        words = words.child(
            text(meta.join(" · "))
                .font(ty::SMALL)
                .color(t.muted)
                .max_lines(1),
        );
    }
    let more_key = format!("{key}-more");
    let menu_items = media_menu(app, m);
    row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w_full()
        .px(8.0)
        .py(6.0)
        .gap(14.0)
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
        .child(words)
        .child(more_button(t, more_key, menu_items))
}

/// Width of the right-aligned duration column every list row ends with.
pub const DURATION_COL: f32 = 44.0;

/// Column geometry for numbered track lists (`track_row` and `track_header`), as YouTube
/// Music's album and playlist tables: Title | Artist | Plays, then the save mark, the
/// duration right-aligned and the hover ⋮. A table never runs wider than [`TRACK_MAX`], so
/// the columns stay close enough to read across on wide windows; within it the flexible
/// columns split what the fixed slots leave in fixed proportions (title 45 %, artist 25 %,
/// plays 20 % of the table, about), so every row's columns start at the same x. A list with
/// no play counts gives the Plays share to Title and Artist instead of leaving a gap. Narrow
/// lists drop Plays first, then Artist (which moves under the title).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackCols {
    /// The whole row's width (the list width, capped at [`TRACK_MAX`]).
    pub row: f32,
    pub title: f32,
    pub artist: Option<f32>,
    pub plays: Option<f32>,
}

/// The widest a track table grows; wider windows leave the space to the right of it. A
/// table without a Plays column stops sooner ([`TRACK_MAX_TIGHT`]), so Title, Artist and the
/// time stay close enough to read across as one row.
pub const TRACK_MAX: f32 = 1000.0;
pub const TRACK_MAX_TIGHT: f32 = 880.0;
const TRACK_GAP: f32 = 14.0;
const TRACK_NUM: f32 = 28.0;
const TRACK_ART: f32 = 44.0;
const TRACK_BTN: f32 = 34.0;

/// [`track_cols_for`] with the Plays column kept when there is room.
pub fn track_cols(width: f32) -> TrackCols {
    track_cols_for(width, true)
}

/// Column geometry for a list `width` wide; `plays` says whether any row has a play count.
pub fn track_cols_for(width: f32, plays: bool) -> TrackCols {
    let width = width.min(if plays { TRACK_MAX } else { TRACK_MAX_TIGHT });
    // Padding, number, art, save, duration, ⋮ and the gaps between those six.
    let fixed =
        20.0 + TRACK_NUM + TRACK_ART + TRACK_BTN + DURATION_COL + TRACK_BTN + TRACK_GAP * 5.0;
    let artist = width >= 760.0;
    let plays = plays && width >= 1000.0;
    let extra = TRACK_GAP * (artist as u8 + plays as u8) as f32;
    let rest = (width - fixed - extra).max(120.0);
    let (title, artist, plays) = match (artist, plays) {
        (true, true) => (rest * 0.5, Some(rest * 0.28), Some(rest * 0.22)),
        (true, false) => (rest * 0.62, Some(rest * 0.38), None),
        _ => (rest, None, None),
    };
    TrackCols {
        row: width,
        title,
        artist,
        plays,
    }
}

/// Whether a list's Plays column has anything to show.
pub fn any_plays(items: &[Media]) -> bool {
    items.iter().any(|m| !plays_text(m).is_empty())
}

/// A track's third column: its play count ("48M plays") or view count, when YouTube gave one.
fn plays_text(m: &Media) -> String {
    let v = m.views_text.trim();
    if !v.is_empty() {
        return v.to_owned();
    }
    m.view_count
        .map(|n| {
            if m.kind == MediaKind::Video {
                format!("{} views", count(n))
            } else {
                format!("{} plays", count(n))
            }
        })
        .unwrap_or_default()
}

/// The column labels above a track list: #, Title, Artist, Plays and a clock over the
/// durations. `items` decides whether the Plays column is labelled (it stays reserved either
/// way, so the header and rows line up).
pub fn track_header_for(app: &App, width: f32, items: &[Media]) -> El {
    let t = &app.theme;
    let cols = track_cols_for(width, any_plays(items));
    let label = |s: &str| text(s).font(ty::SMALL_STRONG).color(t.faint).max_lines(1);
    let mut r = row()
        .key("track-header")
        .w(cols.row)
        .h(36.0)
        .px(10.0)
        .gap(TRACK_GAP)
        .center_y()
        .child(el().w(TRACK_NUM).center().child(label("#")))
        .child(el().w(TRACK_ART))
        .child(el().w(cols.title).child(label("Title")));
    if let Some(w) = cols.artist {
        r = r.child(el().w(w).child(label("Artist")));
    }
    if let Some(w) = cols.plays {
        r = r.child(el().w(w).child(label("Plays")));
    }
    col()
        .w(cols.row)
        .child(
            r.child(el().w(TRACK_BTN))
                .child(
                    el().w(DURATION_COL)
                        .items_end()
                        .child(icon(&ic::CLOCK, 14.0).color(t.faint)),
                )
                .child(el().w(TRACK_BTN)),
        )
        .child(el().mx(10.0).h(1.0).fill(t.hairline))
}

/// A track in a numbered list (albums, playlists, song results) on [`track_cols`]: number (a
/// play mark on hover, the equaliser while playing), art, title, artist, plays, then the save
/// mark, the duration and the hover ⋮. `width` is the list's inner width.
pub fn track_row(app: &App, m: &Media, index: usize, key: &str, width: f32) -> El {
    track_row_in(app, m, index, key, track_cols(width))
}

/// [`track_row`] on columns worked out once for its whole list ([`track_cols_for`]), so a
/// list without play counts drops that column on every row alike.
pub fn track_row_in(app: &App, m: &Media, index: usize, key: &str, cols: TrackCols) -> El {
    let t = &app.theme;
    let playing = app
        .player
        .now
        .as_ref()
        .is_some_and(|n| n.media.url == m.url);
    let square = !matches!(m.kind, MediaKind::Video | MediaKind::Playlist);
    let (aw, ah) = if square {
        (TRACK_ART, TRACK_ART)
    } else {
        (78.0, TRACK_ART)
    };
    let size = if square { Size::SQUARE } else { Size::CARD };
    let mut art = el()
        .w(aw)
        .h(ah)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(t.raised);
    match app
        .images
        .get(&thumb_url(m, size), size)
        .filter(|_| app.config.thumbnails)
    {
        Some(img) => {
            art = art.child(
                el().w_full()
                    .h_full()
                    .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
            )
        }
        None => art = art.child(art_fallback(t, m, 16.0)),
    }
    // The number, swapped for a play mark while the row is hovered (the equaliser while it is
    // the one playing).
    let number = el()
        .w(TRACK_NUM)
        .h(28.0)
        .center()
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .group_opacity(1.0, 0.0)
                .child(if playing {
                    now_playing_marker(t)
                } else {
                    text(format!("{}", index + 1)).font(ty::NUM).color(t.muted)
                }),
        )
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .group_opacity(0.0, 1.0)
                .child(icon(&ic::PLAY, 15.0).color(t.text)),
        );
    // Wide art (a video in a song list) eats into the title column, not the ones after it.
    let title_w = (cols.title - (aw - TRACK_ART)).max(80.0);
    let mut title = col().w(title_w).gap(2.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(if playing { t.accent } else { t.text })
            .max_lines(1),
    );
    let second = if m.creator.is_empty() {
        meta_line(app, m)
    } else {
        m.creator.clone()
    };
    if cols.artist.is_none() && !second.is_empty() {
        title = title.child(text(&second).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    let mut r = row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w(cols.row)
        .h(60.0)
        .px(10.0)
        .gap(TRACK_GAP)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .hover_group()
        .fill(if playing {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        // A hairline under each row, as album tables draw, so the eye can follow a title
        // across to its artist and time; hidden under the hover tint.
        .child(
            el().pin(Some(10.0), None, Some(10.0), Some(0.0))
                .h(1.0)
                .fill(t.hairline)
                .group_opacity(1.0, 0.0)
                .inert(),
        )
        .child(number)
        .child(art)
        .child(title);
    if let Some(w) = cols.artist {
        r = r.child(
            el().w(w)
                .child(text(second).font(ty::BODY).color(t.muted).max_lines(1)),
        );
    }
    if let Some(w) = cols.plays {
        r = r.child(
            el().w(w).child(
                text(plays_text(m))
                    .font(ty::BODY)
                    .color(t.muted)
                    .max_lines(1),
            ),
        );
    }
    let saved = app.saved_urls.contains(&m.url);
    let save_media = m.clone();
    let more_key = format!("{key}-more");
    let menu_items = media_menu(app, m);
    r.child(
        el().key(format!("{key}-save"))
            .size(TRACK_BTN, TRACK_BTN)
            .radius(TRACK_BTN / 2.0)
            .center()
            .group_opacity(if saved { 1.0 } else { 0.0 }, 1.0)
            .hover(t.hover)
            .role("button")
            .label(if saved { "Remove from saved" } else { "Save" })
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App| s.toggle_saved(&save_media))
            .child(
                icon(
                    if saved {
                        &ic::BOOKMARK_FILLED
                    } else {
                        &ic::BOOKMARK
                    },
                    16.0,
                )
                .color(if saved { t.accent } else { t.muted }),
            ),
    )
    .child(
        el().w(DURATION_COL).items_end().child(
            text(
                duration_text(m)
                    .filter(|_| !m.collection())
                    .unwrap_or_default(),
            )
            .font(ty::NUM)
            .color(t.muted),
        ),
    )
    .child(more_button(t, more_key, menu_items).size(TRACK_BTN, TRACK_BTN))
}

/// The open menu, anchored to its trigger; drawn in the root's overlay layer.
pub fn menu_layer(app: &App) -> Option<El> {
    let m = app.menu.as_ref()?;
    let t = &app.theme;
    let mut list = col()
        .key("menu")
        .w(260.0)
        .padding(6.0)
        .gap(1.0)
        .radius(sz::R_CARD)
        .fill(t.overlay.alpha(0.92))
        .backdrop_blur(24.0)
        .border(1.0, t.border)
        .shadow(18.0, 48.0, t.shadow)
        .role("menu")
        .focus_group();
    for (i, item) in m.items.iter().enumerate() {
        let action = item.action.clone();
        let mut r = row()
            .key(format!("menu-{i}"))
            .h(36.0)
            .px(10.0)
            .gap(12.0)
            .center_y()
            .radius(sz::R_SM)
            .hover(t.hover)
            .focus_highlight(t.hover)
            .role("menuitem")
            .cursor(rune::Cursor::Pointer);
        if let Some(g) = item.icon {
            r = r.child(icon(g, 16.0).color(t.muted));
        }
        r = r.child(
            text(&item.label)
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .truncate(),
        );
        if item.checked {
            r = r.child(icon(&ic::CHECK, 15.0).color(t.accent));
        }
        list = list
            .child(r.on_press_tx(move |s: &mut App, tx: &mut Tx| s.run_menu(action.clone(), tx)));
    }
    // Opens from the trigger's bottom-left corner, as menus do everywhere else on the desktop;
    // rune flips the side and the alignment only when the window has no room that way, and
    // `anchored_fit` keeps a long menu inside the window.
    Some(
        list.anchored_fit(m.anchor.clone(), Side::Bottom, Align::Start, 6.0)
            .anchored_round()
            .transition(Transition::scale(0.94).combined(Transition::opacity()))
            .modal(true, |s: &mut App| s.menu = None),
    )
}

thread_local! {
    /// Set when the capsule player drew this frame's toasts above itself, so the window layer
    /// does not draw them a second time. The capsule is built before the window's toast layer.
    pub static TOASTS_HOSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The room a scrolling page leaves after its last row: enough to clear the capsule player
/// while something is playing, a plain margin otherwise.
pub fn dock_inset(app: &App) -> f32 {
    if app.player.now.is_some() {
        sz::DOCK_INSET
    } else {
        32.0
    }
}

/// The gap between grid tiles, across and down the page.
pub const GRID_GAP: f32 = 16.0;

/// A grid tile's shape: video thumbnails (16:9) or square music, album and station art.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aspect {
    Wide,
    Square,
}

impl Aspect {
    /// The narrowest a tile may get before the grid drops a column.
    pub const fn min_width(self) -> f32 {
        match self {
            Aspect::Wide => 260.0,
            Aspect::Square => 176.0,
        }
    }
}

/// The one grid rule every page uses: as many columns as fit tiles at least the aspect's
/// minimum wide, with [`GRID_GAP`] between them; then the tiles stretch so the row fills `w`
/// exactly, so no grid leaves a ragged right edge. Returns the column count and tile width.
pub fn grid_cols(w: f32, aspect: Aspect) -> (usize, f32) {
    grid_fit(w, aspect.min_width())
}

/// [`grid_cols`] with an explicit minimum (the dense-cards setting narrows video tiles).
pub fn grid_fit(w: f32, min: f32) -> (usize, f32) {
    let w = w.max(min);
    let cols = ((w + GRID_GAP) / (min + GRID_GAP)).floor().max(1.0) as usize;
    let tile = (w - GRID_GAP * (cols as f32 - 1.0)) / cols as f32;
    (cols, tile)
}

/// Height of the fade above the solid strip behind the capsule.
pub const SCRIM_FADE: f32 = 24.0;

/// A sideways strip that clips at the content edge: the page gutter stays clear on both sides,
/// as it does for headings, heroes and grids. Every carousel, rail and chip strip uses it, so
/// no row peeks past the gutter while another stops at it. `strip` carries no side padding.
///
/// When the strip overflows, round ‹ › arrows sit over its ends and page it by one viewport;
/// each fades out at its own end, so a strip that fits shows none. They take keyboard focus.
pub fn edge_strip(app: &App, key: impl Into<String>, strip: El) -> El {
    let key = key.into();
    let pager = app.shelf_offsets.pager(&key);
    el().w_full()
        .px(sz::PAGE_PAD)
        .child(
            el().key(key.clone())
                .w_full()
                .scroll_x()
                .on_scroll_offset(pager.track())
                .child(strip),
        )
        .child(
            el().pin(Some(sz::PAGE_PAD - 18.0), Some(0.0), None, Some(0.0))
                .w(36.0)
                .center()
                .child(pager_arrow(app, &key, &pager, -1.0, None, true)),
        )
        .child(
            el().pin(None, Some(0.0), Some(sz::PAGE_PAD - 18.0), Some(0.0))
                .w(36.0)
                .center()
                .child(pager_arrow(app, &key, &pager, 1.0, None, true)),
        )
}

/// [`edge_strip`] without arrows, for loading placeholders: clipped at the same gutter.
pub fn clip_strip(key: impl Into<String>, strip: El) -> El {
    el().w_full()
        .px(sz::PAGE_PAD)
        .child(el().key(key.into()).w_full().scroll_x().child(strip))
}

/// A ‹ (`dir` −1) or › (`dir` 1) arrow that pages the strip `key` by `step` (default: 90% of
/// its viewport). It fades out at its own end of the strip (the pager's live end flags), and
/// takes focus so Enter or Space pages from the keyboard. `floating` draws it raised over
/// artwork; otherwise it is an outlined heading button.
pub fn pager_arrow(
    app: &App,
    key: &str,
    pager: &crate::ui::shelves::Pager,
    dir: f32,
    step: Option<f32>,
    floating: bool,
) -> El {
    let t = &app.theme;
    let (glyph, label, end) = if dir < 0.0 {
        (&ic::BACK, "Scroll back", pager.back.clone())
    } else {
        (&ic::FORWARD, "Scroll on", pager.fwd.clone())
    };
    let (key, p) = (key.to_owned(), pager.clone());
    let mut b = el()
        .key(format!("{key}-{}", if dir < 0.0 { "back" } else { "fwd" }))
        .size(34.0, 34.0)
        .radius(17.0)
        .center()
        .press_scale(0.9)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .live_opacity(end.smooth(rune::Spring::new(0.18, 0.0)))
        .on_press_tx(move |_s: &mut App, tx: &mut Tx| {
            let page = step.unwrap_or_else(|| (p.viewport.get() * 0.9).max(120.0));
            tx.scroll_to(key.clone(), (p.offset.get() + dir * page).max(0.0), 0.0);
        });
    b = if floating {
        b.fill(t.raised.alpha(0.96))
            .border(1.0, t.border)
            .hover(t.hover)
            .shadow(4.0, 14.0, Color::BLACK.alpha(0.35))
    } else {
        b.border(1.0, t.border).hover(t.hover)
    };
    b.child(icon(glyph, 16.0).color(t.text))
}

/// A fade at the foot of a scrolling page while the capsule player floats over it: content
/// dissolves into the page colour before it reaches the capsule, instead of peeking around it.
/// Pin it as the last child of the page's container; it takes no input.
pub fn dock_scrim(app: &App) -> El {
    if app.player.now.is_none() || app.route == crate::app::Route::Watch {
        return el().key("dock-scrim");
    }
    let bg = app.theme.bg;
    // Edge to edge of the content area: a fade that ends at the capsule's top edge, then solid
    // page colour for the capsule's whole height and the gap under it, so nothing reads in
    // the strips either side of the capsule.
    // The fade is short (24 pt) so it never dims a row of captions; pages leave
    // `dock_inset` under their last row, so that row can always rest above the strip.
    let solid = sz::DOCK + sz::DOCK_GAP;
    col()
        .key("dock-scrim")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(solid + SCRIM_FADE)
        .child(el().w_full().grow(1.0).gradient(bg.alpha(0.0), bg))
        .child(el().w_full().h(solid).fill(bg))
}

/// Toasts, bottom-centre, stacked. While the capsule player is up it draws them itself,
/// stacked above it on its own centre line (the content area's), and this returns nothing.
pub fn toasts(app: &App, bottom: f32) -> El {
    if TOASTS_HOSTED.with(|c| c.replace(false)) {
        return el().key("toasts");
    }
    match toast_stack(app) {
        Some(stack) => col()
            .key("toasts")
            .pin(Some(0.0), None, Some(0.0), Some(bottom))
            .items_center()
            .child(stack),
        None => el().key("toasts"),
    }
}

/// The toasts as an unpositioned column, newest last; `None` when there are none.
pub fn toast_stack(app: &App) -> Option<El> {
    if app.toasts.is_empty() {
        return None;
    }
    let t = &app.theme;
    let mut stack = col().key("toast-stack").items_center().gap(8.0);
    for toast in &app.toasts {
        let accent = match toast.kind {
            ToastKind::Info => t.accent,
            ToastKind::Success => t.success,
            ToastKind::Error => t.error,
        };
        let glyph = match toast.kind {
            ToastKind::Info => &ic::INFO,
            ToastKind::Success => &ic::CHECK,
            ToastKind::Error => &ic::WARNING,
        };
        let mut r = row()
            .key(format!("toast-{}", toast.id))
            .min_h(44.0)
            .max_w(560.0)
            .pl(14.0)
            .pr(8.0)
            .py(6.0)
            .gap(12.0)
            .center_y()
            .radius(sz::R_PILL)
            .fill(t.overlay.alpha(0.9))
            .backdrop_blur(20.0)
            .border(1.0, t.border)
            .shadow(10.0, 30.0, t.shadow)
            .role("status")
            .live_region(rune::LiveRegion::Polite)
            .transition(
                Transition::offset(0.0, 24.0)
                    .combined(Transition::scale(0.9))
                    .combined(Transition::opacity()),
            )
            .child(icon(glyph, 16.0).color(accent))
            .child(
                text(&toast.text)
                    .font(ty::BODY)
                    .color(t.text)
                    .shrink()
                    .max_lines(2),
            );
        if let Some((label, _)) = &toast.action {
            let id = toast.id;
            r = r.child(
                row()
                    .h(30.0)
                    .px(12.0)
                    .center()
                    .radius(sz::R_PILL)
                    .fill(t.accent_soft)
                    .hover(t.hover)
                    .press_scale(0.94)
                    .cursor(rune::Cursor::Pointer)
                    .on_press_tx(move |s: &mut App, tx: &mut Tx| s.run_toast(id, tx))
                    .child(text(label).font(ty::SMALL_STRONG).color(t.accent)),
            );
        } else {
            r = r.pr(16.0);
        }
        stack = stack.child(el().child(r));
    }
    Some(stack)
}

/// Kit text field bound to an `App` field.
pub fn field(
    t: &Theme,
    edit: &rune::TextEdit,
    placeholder: &str,
    access: fn(&mut App) -> &mut rune::TextEdit,
) -> El {
    rune::text_input(edit, ty::BODY)
        .single_line()
        .placeholder(placeholder, t.faint)
        .on_edit(access)
        .color(t.text)
        .py(10.0)
        .px(14.0)
        .radius(sz::R_SM)
        .fill(t.raised)
        .border(1.0, t.border)
}

pub fn spacer_el() -> El {
    spacer()
}

/// A labelled value: "Quality · 1080p" rows inside player menus.
pub fn value_row(_t: &Theme, glyph: &'static Icon, label: &str, value: &str) -> El {
    row()
        .h(40.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_SM)
        .hover(Color::WHITE.alpha(0.08))
        .cursor(rune::Cursor::Pointer)
        .child(icon(glyph, 17.0).color(Color::WHITE.alpha(0.85)))
        .child(text(label).font(ty::BODY).color(Color::WHITE).grow(1.0))
        .child(text(value).font(ty::SMALL).color(Color::WHITE.alpha(0.6)))
        .child(icon(&ic::FORWARD, 14.0).color(Color::WHITE.alpha(0.5)))
        .label(label)
        .role("menuitem")
        .focusable(true)
        .key(format!("vr-{label}"))
        .fill(Color::TRANSPARENT)
        .motion(motion::SNAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_fill_the_width_with_tiles_no_narrower_than_their_minimum() {
        for w in [300.0, 640.0, 1000.0, 1176.0, 1376.0, 2000.0] {
            for aspect in [Aspect::Wide, Aspect::Square] {
                let (cols, tile) = grid_cols(w, aspect);
                assert!(cols >= 1);
                assert!(tile >= aspect.min_width() - 0.01, "{w} {aspect:?} {tile}");
                let used = cols as f32 * tile + (cols as f32 - 1.0) * GRID_GAP;
                assert!(
                    (used - w.max(aspect.min_width())).abs() < 0.01,
                    "{w} {used}"
                );
                // One more column would make tiles narrower than the minimum.
                let more = (w - GRID_GAP * cols as f32) / (cols as f32 + 1.0);
                assert!(
                    more < aspect.min_width(),
                    "{w} {aspect:?} could fit {}",
                    cols + 1
                );
            }
        }
        assert_eq!(grid_cols(1176.0, Aspect::Wide).0, 4);
        assert_eq!(grid_cols(1176.0, Aspect::Square).0, 6);
    }

    #[test]
    fn upload_ages_read_like_android_cards() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(age_text(0), "Today");
        assert_eq!(age_text(1), "Yesterday");
        assert_eq!(age_text(3), "3 days ago");
        assert_eq!(age_text(7), "1 week ago");
        assert_eq!(age_text(45), "1 month ago");
        assert_eq!(age_text(800), "2 years ago");
        let m = Media {
            published_text: "1 hour ago".into(),
            upload_date: Some("20200101".into()),
            ..Default::default()
        };
        assert_eq!(upload_age(&m).as_deref(), Some("1 hour ago"));
    }
}
