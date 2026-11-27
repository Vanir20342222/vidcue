//! Vidcue palettes (`vidcue_core::theme`) mapped onto the desktop design tokens.
//!
//! A palette has nine roles plus a light flag. Everything else the interface needs (raised
//! surfaces, hover and press tints, glass, scrims, contrast-safe text on the accent) is derived
//! in OKLab, so every built-in, imported Caelestia/Omarchy or custom palette yields a coherent
//! theme. Colour changes animate: Rune springs colours in OKLab, so switching themes crossfades.

use rune::{Color, TextStyle};
use vidcue_core::theme::Palette;

pub fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    rune::color::hex(&format!("#{r:02x}{g:02x}{b:02x}")).unwrap_or(Color::BLACK)
}

/// Moves a colour's OKLab lightness by `dl` (−1..1), keeping hue and chroma.
pub fn shift(c: Color, dl: f32) -> Color {
    let [l, a, b, alpha] = c.to_oklab();
    Color::from_oklab([(l + dl).clamp(0.0, 1.0), a, b, alpha])
}

fn lightness(c: Color) -> f32 {
    c.to_oklab()[0]
}

/// WCAG contrast ratio between two opaque colours.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (x, y) = (a.luminance() + 0.05, b.luminance() + 0.05);
    x.max(y) / x.min(y)
}

/// Moves `fg` away from every colour in `against` in OKLab lightness until it reaches `min`
/// contrast with all of them (or runs out of range), keeping hue and chroma. Palettes author
/// muted/hint colours by eye; this keeps them readable on the surfaces they actually sit on.
pub fn with_contrast(fg: Color, against: &[Color], min: f32, dark: bool) -> Color {
    let step = if dark { 0.01 } else { -0.01 };
    let mut c = fg;
    for _ in 0..80 {
        if against.iter().all(|b| contrast(c, *b) >= min) {
            return c;
        }
        let next = shift(c, step);
        if (lightness(next) - lightness(c)).abs() < 1e-4 {
            break;
        }
        c = next;
    }
    c
}

/// Black or white, whichever reads better on `c`.
pub fn ink_on(c: Color) -> Color {
    let dark = Color::from_oklab([0.16, 0.0, 0.0, 1.0]);
    if contrast(c, dark) >= contrast(c, Color::WHITE) {
        dark
    } else {
        Color::WHITE
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub dark: bool,
    /// Nothing palettes draw dot-matrix numerals and meters.
    pub dot_matrix: bool,
    pub bg: Color,
    /// The sidebar and other chrome a step below the page.
    pub chrome: Color,
    /// Floating panels (the sidebar, the Now Playing side panel): a step above the page.
    pub panel: Color,
    pub surface: Color,
    pub raised: Color,
    pub overlay: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub error: Color,
    pub warning: Color,
    pub success: Color,
    pub border: Color,
    pub hairline: Color,
    pub hover: Color,
    pub scrim: Color,
    pub shadow: Color,
    /// The palette as authored, for effects that take raw colours.
    pub palette: Palette,
}

impl Theme {
    pub fn from_palette(p: &Palette) -> Self {
        let dark = !p.light;
        let bg = rgb(p.background);
        let surface = rgb(p.surface);
        let text = rgb(p.text);
        let muted = rgb(p.muted);
        let accent = rgb(p.accent);
        let lift = if dark { 1.0 } else { -1.0 };
        // Surfaces step away from the page in lightness; dark themes lift, light themes sink.
        let surface = if (lightness(surface) - lightness(bg)).abs() < 0.015 {
            shift(bg, 0.04 * lift)
        } else {
            surface
        };
        let raised = shift(surface, 0.035 * lift);
        let overlay = shift(surface, 0.06 * lift);
        let chrome = if dark {
            shift(bg, -0.015)
        } else {
            shift(bg, -0.02)
        };
        let panel = shift(bg, if dark { 0.03 } else { -0.025 });
        // Secondary text must read on every surface it is drawn on (the page, chrome, floating
        // panels and raised fields): 4.5:1 for muted text, 3:1 for hints and group labels.
        let grounds = [bg, chrome, panel, surface, raised];
        let muted = with_contrast(muted, &grounds, 4.5, dark);
        let faint = with_contrast(muted.mix(bg, 0.35), &grounds, 3.0, dark);
        Self {
            dark,
            dot_matrix: p.dot_matrix(),
            bg,
            chrome,
            panel,
            surface,
            raised,
            overlay,
            text,
            muted,
            faint,
            accent,
            accent_soft: accent.alpha(if dark { 0.18 } else { 0.14 }),
            on_accent: ink_on(accent),
            error: rgb(p.error),
            warning: rgb(p.warning),
            success: rgb(p.success),
            border: text.alpha(if dark { 0.12 } else { 0.14 }),
            hairline: text.alpha(if dark { 0.07 } else { 0.09 }),
            hover: text.alpha(if dark { 0.07 } else { 0.06 }),
            scrim: Color::BLACK.alpha(if dark { 0.55 } else { 0.35 }),
            shadow: Color::BLACK.alpha(if dark { 0.45 } else { 0.18 }),
            palette: p.clone(),
        }
    }

    pub fn fallback() -> Self {
        Self::from_palette(
            &vidcue_core::theme::builtin("vidcue-dark").expect("vidcue-dark is built in"),
        )
    }

    /// The rune-kit token set for kit controls (text fields, switches, menus).
    pub fn kit(&self) -> rune_kit::Kit {
        let mut k = rune_kit::Kit::from_palette(rune_kit::PaletteSeed {
            bg: self.bg,
            fg: self.text,
            accent: self.accent,
        });
        k.radius.sm = 8.0;
        k
    }

    /// Colours an effect layer draws in, as packed sRGB.
    pub fn fx_colors(&self) -> [u32; 6] {
        let pack = |(r, g, b): (u8, u8, u8)| (r as u32) << 16 | (g as u32) << 8 | b as u32;
        let p = &self.palette;
        [
            pack(p.accent),
            pack(p.selection),
            pack(p.success),
            pack(p.warning),
            pack(p.error),
            pack(p.surface),
        ]
    }
}

/// Type scale: Inter throughout, tabular figures where numbers change.
///
/// Five levels carry every screen, each a clear step in size *and* weight so a page scans
/// top-down without reading:
///
/// | level        | token            | size / weight |
/// |--------------|------------------|---------------|
/// | page title   | `H1`             | 28 / 720      |
/// | section      | `H2` (`SHELF`)   | 20 / 740 (22 / 760 for browse shelves) |
/// | item title   | `TITLE`, `BODY_STRONG` | 15 / 620, 14 / 600 |
/// | body         | `BODY`           | 14 / 420      |
/// | meta         | `SMALL`, `NUM`   | 12.5 / 450    |
///
/// `LABEL` is the small group label over a card of settings, never a section heading;
/// `H3` titles a card or dialog. Screens never make one-off sizes (a test enforces it).
pub mod ty {
    use super::TextStyle;
    pub const DISPLAY: TextStyle = TextStyle::new(40.0, 760.0).lh(46.0).tracking(-0.6);
    /// An artist's name over their hero picture: the one size above DISPLAY.
    pub const HERO: TextStyle = TextStyle::new(60.0, 780.0).lh(66.0).tracking(-1.2);
    pub const H1: TextStyle = TextStyle::new(28.0, 720.0).lh(34.0).tracking(-0.3);
    pub const H2: TextStyle = TextStyle::new(20.0, 740.0).lh(26.0).tracking(-0.2);
    /// A shelf's heading on Home, Music and Radio: the one level between the page and its
    /// cards, heavier than H2 so a page scans by its shelves.
    pub const SHELF: TextStyle = TextStyle::new(22.0, 760.0).lh(28.0).tracking(-0.3);
    pub const H3: TextStyle = TextStyle::new(16.0, 640.0).lh(21.0);
    pub const TITLE: TextStyle = TextStyle::new(15.0, 620.0).lh(20.0);
    pub const BODY: TextStyle = TextStyle::new(14.0, 420.0).lh(20.0);
    pub const BODY_STRONG: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    pub const SMALL: TextStyle = TextStyle::new(12.5, 450.0).lh(17.0);
    pub const SMALL_STRONG: TextStyle = TextStyle::new(12.5, 600.0).lh(17.0);
    /// Section and group labels: sentence case, never tracked-out capitals.
    pub const LABEL: TextStyle = TextStyle::new(13.0, 620.0).lh(17.0);
    /// Short tags (Live, Alpha, New, Video): one size everywhere, tabular for counts.
    pub const BADGE: TextStyle = TextStyle::new(11.0, 660.0).lh(14.0).features("'tnum' 1");
    /// The wordmark beside the logo.
    pub const BRAND: TextStyle = TextStyle::new(19.0, 760.0).lh(24.0).tracking(-0.4);
    pub const NUM: TextStyle = TextStyle::new(12.5, 520.0).lh(16.0).features("'tnum' 1");
    pub const NUM_BIG: TextStyle = TextStyle::new(30.0, 700.0).lh(34.0).features("'tnum' 1");
    pub const BUTTON: TextStyle = TextStyle::new(13.5, 600.0).lh(18.0);
}

/// Corner radii and spacing used across screens.
///
/// Radii follow the size of the thing they round, so nesting reads correctly: a 4 px tag sits
/// in an 8 px menu item inside a 14 px popover; rows round at 12, panels at 18. Hairline
/// tracks (progress, seek) and round controls use half their height and are off the scale.
pub mod sz {
    /// Tags, badges, keycaps.
    pub const R_XS: f32 = 4.0;
    /// Small artwork, text fields, items inside menus and popovers, icon tiles.
    pub const R_SM: f32 = 8.0;
    /// List rows, navigation rows and other full-width hover targets.
    pub const R_MD: f32 = 12.0;
    /// Cards, card artwork, and popover menus.
    pub const R_CARD: f32 = 14.0;
    /// Panels, dialogs, heroes and the player.
    pub const R_PANEL: f32 = 18.0;
    pub const R_PILL: f32 = 999.0;
    /// The floating sidebar panel, as the Android tablet's.
    pub const R_SIDEBAR: f32 = 24.0;
    pub const SIDEBAR: f32 = 224.0;
    pub const SIDEBAR_COMPACT: f32 = 68.0;
    /// The gap between a floating panel and the window edge.
    pub const PANEL_INSET: f32 = 12.0;
    pub const TOPBAR: f32 = 64.0;
    /// The floating capsule player, and the room pages keep free under it.
    pub const DOCK: f32 = 64.0;
    /// The gap between the capsule and the window's lower edge.
    pub const DOCK_GAP: f32 = 16.0;
    pub const DOCK_ROOM: f32 = DOCK + 28.0;
    /// Space a scrolling page leaves after its last row while the capsule is up, so the last
    /// row and its badges clear the capsule with a gap to spare.
    pub const DOCK_INSET: f32 = DOCK + DOCK_GAP + 32.0;
    pub const PAGE_PAD: f32 = 32.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_palette_derives_readable_accent_ink() {
        for name in vidcue_core::theme::THEMES
            .iter()
            .filter(|n| **n != "system" && **n != "terminal")
        {
            let t = Theme::from_palette(&vidcue_core::theme::builtin(name).unwrap());
            let (a, b) = (t.accent.luminance() + 0.05, t.on_accent.luminance() + 0.05);
            let contrast = a.max(b) / a.min(b);
            assert!(contrast >= 3.0, "{name}: accent ink contrast {contrast}");
            assert_eq!(t.dark, !t.palette.light);
        }
    }

    #[test]
    fn surfaces_step_away_from_the_page() {
        let t = Theme::from_palette(&vidcue_core::theme::builtin("nothing-dark").unwrap());
        assert!(lightness(t.raised) > lightness(t.bg));
        let l = Theme::from_palette(&vidcue_core::theme::builtin("flexoki-light").unwrap());
        assert!(lightness(l.raised) < lightness(l.surface) + 0.001);
    }

    /// Screens take type from `ty` and never set their own size, weight or tracking, and
    /// they don't capitalise labels in code. Live-sized captions over video are the only
    /// exception, because their size follows the picture.
    #[test]
    fn screens_use_the_type_scale() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut offenders = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let src = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            for (i, line) in src.lines().enumerate() {
                let adhoc = line.contains("TextStyle::new(") && !line.contains("h / 26.0");
                let tracked = line.contains(".tracking(");
                let shouted =
                    line.contains("label.to_uppercase()") || line.contains("title.to_uppercase()");
                if adhoc || tracked || shouted {
                    offenders.push(format!("{name}:{}: {}", i + 1, line.trim()));
                }
            }
        }
        assert!(offenders.is_empty(), "{offenders:#?}");
    }
}
