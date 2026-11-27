//! One row for every view of the queue: Now Playing's Up next panel, the capsule's quick Up
//! next and the Library's Queue page. A manual queue entry carries a drag handle and a ⋮ menu
//! (Play now, Play next, Move up, Move down, Remove); list and suggestion rows carry the item's
//! usual menu. Rows know their queue ENTRY (its index), never "the item with this URL", so a
//! song queued twice is two rows that select, move and remove on their own, and the playing
//! styling follows the entry the caller marks, not every row that shares its link.

use rune::{Color, Drag, El, Icon, Phase, Transition, Tx, col, el, icon, row, text};
use vidcue_core::{Media, MediaKind};

use crate::app::{App, MenuAction, MenuItem};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::session;
use crate::theme::{sz, ty};
use crate::ui::widgets;

/// Every queue row is this tall, so a drag moves by whole rows.
pub const ROW_H: f32 = 68.0;

/// Scratch key: the row being dragged, as `prefix|index|dy`.
const DRAG_KEY: &str = "qrow-drag";

/// Six dots: the drag handle.
pub static GRIP: Icon = Icon {
    name: "vc-qrow-grip",
    view: 24.0,
    body: r#"<g fill="currentColor"><circle cx="9" cy="6" r="1.6"/><circle cx="15" cy="6" r="1.6"/><circle cx="9" cy="12" r="1.6"/><circle cx="15" cy="12" r="1.6"/><circle cx="9" cy="18" r="1.6"/><circle cx="15" cy="18" r="1.6"/></g>"#,
};

/// How a row is drawn. `prefix` keys the row (`{prefix}{entry}` for a queue entry,
/// `{prefix}c{n}` for a list row) so two views of the queue never share keys.
#[derive(Clone, Copy)]
pub struct Opts<'a> {
    pub prefix: &'a str,
    /// For list and suggestion rows (no queue entry): their position, for the key.
    pub n: usize,
    /// This row is the entry playing now: accent title and an equaliser over its art.
    pub playing: bool,
    /// Faded (suggestions while Autoplay is off).
    pub dim: bool,
    /// Over Now Playing's artwork wash rather than a page or popover.
    pub on_glass: bool,
}

impl Default for Opts<'_> {
    fn default() -> Self {
        Opts {
            prefix: "q-",
            n: 0,
            playing: false,
            dim: false,
            on_glass: false,
        }
    }
}

/// The key a row gets, for tests and anchors.
pub fn row_key(opts: &Opts, entry: Option<usize>) -> String {
    match entry {
        Some(i) => format!("{}{i}", opts.prefix),
        None => format!("{}c{}", opts.prefix, opts.n),
    }
}

/// A queue row. `entry` is the manual queue index (`app.player.queue[entry]`, as
/// `Player::visible_queue` lists them) or `None` for a list or suggestion item. A press plays
/// that entry (or item); the handle drags it to another place in the queue.
pub fn queue_row(app: &App, entry: Option<usize>, m: &Media, opts: Opts) -> El {
    let t = &app.theme;
    let key = row_key(&opts, entry);
    let square = matches!(
        m.kind,
        MediaKind::Song | MediaKind::Album | MediaKind::Station | MediaKind::Artist
    );
    let (aw, ah) = if square { (52.0, 52.0) } else { (92.0, 52.0) };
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
    if opts.playing {
        art = art.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .fill(Color::BLACK.alpha(0.45))
                .child(crate::ui::music::eq_bars(app, Color::WHITE)),
        );
    }
    let duration = widgets::duration_text(m);
    if !square
        && !opts.playing
        && let Some(d) = &duration
    {
        art = art.child(
            el().pin(None, None, Some(4.0), Some(4.0))
                .px(4.0)
                .py(1.0)
                .radius(4.0)
                .fill(Color::BLACK.alpha(0.78))
                .child(text(d).font(ty::BADGE).color(Color::WHITE)),
        );
    }
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(
        text(&m.title)
            .font(ty::TITLE)
            .color(if opts.playing { t.accent } else { t.text })
            .wrap()
            .max_lines(2),
    );
    if !m.creator.is_empty() {
        words = words.child(text(&m.creator).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    // The lead slot: the drag handle for queue entries, the same width empty otherwise, so
    // every row's art lines up.
    let lead = match entry {
        Some(i) => handle(app, opts.prefix, i, &key),
        None => el().w(LEAD_W),
    };
    let mut r = row()
        .key(key.clone())
        .label(m.title.as_str())
        .w_full()
        .h(ROW_H)
        .pr(4.0)
        .gap(10.0)
        .center_y()
        .radius(sz::R_MD)
        .hover(if opts.on_glass {
            Color::WHITE.alpha(0.08)
        } else {
            t.hover
        })
        .hover_group()
        .fill(if opts.playing {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .child(lead)
        .child(art)
        .child(words);
    if square && let Some(d) = duration {
        r = r.child(text(d).font(ty::NUM).color(t.muted));
    }
    let more_key = format!("{key}-more");
    let items = menu(app, entry, m);
    let anchor = more_key.clone();
    r = r.child(
        el().key(more_key)
            .size(32.0, 32.0)
            .radius(16.0)
            .center()
            .hover(t.hover)
            .role("button")
            .label("More actions")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App| widgets::open_menu(s, anchor.clone(), items.clone()))
            .child(icon(&ic::MORE, 16.0).color(t.muted)),
    );
    let media = m.clone();
    r = r
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| match entry {
            Some(i) => session::play_queue_entry(s, i),
            None => session::play_next_item(s, media.clone(), false),
        });
    if opts.dim {
        r = r.opacity(0.5);
    }
    // While an entry is dragged it follows the pointer and the rows it passes step aside.
    let offset = entry.map_or(0.0, |i| drag_offset(app, opts.prefix, i));
    r.offset(0.0, offset)
        .transition(Transition::offset(12.0, 0.0).combined(Transition::opacity()))
}

/// The lead slot's width (the handle).
pub const LEAD_W: f32 = 24.0;

/// The drag handle: always visible on queue entries; it moves the entry by whole rows.
fn handle(app: &App, prefix: &str, i: usize, key: &str) -> El {
    let t = &app.theme;
    let prefix = prefix.to_owned();
    el().key(format!("{key}-grip"))
        .w(LEAD_W)
        .h(40.0)
        .center()
        .radius(sz::R_SM)
        .hover(t.hover)
        .role("button")
        .label("Drag to reorder")
        .help("Drag to reorder")
        .cursor(rune::Cursor::Grab)
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            if d.phase == Phase::Up {
                s.scratch.remove(DRAG_KEY);
                let to = drop_index(i, d.dy, s.player.queue.len());
                if to != i {
                    session::queue_move(s, i, to);
                }
            } else {
                s.scratch
                    .insert(DRAG_KEY.into(), format!("{prefix}|{i}|{}", d.dy));
            }
        })
        .child(icon(&GRIP, 16.0).color(t.faint))
}

/// The entry being dragged in the view keyed `prefix`, and how far it has moved.
fn dragging(app: &App, prefix: &str) -> Option<(usize, f32)> {
    let v = app.scratch.get(DRAG_KEY)?;
    let mut it = v.split('|');
    if it.next()? != prefix {
        return None;
    }
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// Where entry `i` is drawn while another is dragged: the dragged one follows the pointer, the
/// ones between its place and the drop step aside by a row.
fn drag_offset(app: &App, prefix: &str, i: usize) -> f32 {
    let Some((from, dy)) = dragging(app, prefix) else {
        return 0.0;
    };
    if i == from {
        return dy;
    }
    let to = drop_index(from, dy, app.player.queue.len());
    if from < to && i > from && i <= to {
        -ROW_H
    } else if to < from && i >= to && i < from {
        ROW_H
    } else {
        0.0
    }
}

/// Where an entry dropped `dy` points from index `i` lands, in a queue of `len`.
pub fn drop_index(i: usize, dy: f32, len: usize) -> usize {
    let shift = (dy / ROW_H).round() as i64;
    (i as i64 + shift).clamp(0, len.saturating_sub(1) as i64) as usize
}

/// A row's ⋮ menu. A queue entry: Play now, Play next, Move up, Move down, Remove, all
/// addressed to that entry. A list or suggestion row: the item's usual actions.
pub fn menu(app: &App, entry: Option<usize>, m: &Media) -> Vec<MenuItem> {
    let Some(i) = entry else {
        return widgets::media_menu(app, m);
    };
    let len = app.player.queue.len();
    let url = m.url.clone();
    let item = |label: &str, glyph: &'static Icon, action: MenuAction| MenuItem {
        label: label.into(),
        icon: Some(glyph),
        action,
        checked: false,
    };
    let mut items = vec![item(
        "Play now",
        &ic::PLAY,
        MenuAction::QueuePlay(i, url.clone()),
    )];
    if i > 0 {
        items.push(item(
            "Play next",
            &ic::NEXT,
            MenuAction::QueueMove(i, 0, url.clone()),
        ));
        items.push(item(
            "Move up",
            &ic::UP,
            MenuAction::QueueMove(i, i - 1, url.clone()),
        ));
    }
    if i + 1 < len {
        items.push(item(
            "Move down",
            &ic::DOWN,
            MenuAction::QueueMove(i, i + 1, url.clone()),
        ));
    }
    items.push(item(
        "Remove from queue",
        &ic::CLOSE,
        MenuAction::QueueRemove(i, url),
    ));
    items
}

/// The one label for emptying the manual queue, everywhere: "Clear queue (3)".
pub fn clear_label(n: usize) -> String {
    format!("Clear queue ({n})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_lands_on_whole_rows_inside_the_queue() {
        assert_eq!(drop_index(2, 0.0, 5), 2);
        assert_eq!(drop_index(2, ROW_H * 0.6, 5), 3);
        assert_eq!(drop_index(2, -ROW_H * 1.4, 5), 1);
        assert_eq!(drop_index(0, -500.0, 5), 0);
        assert_eq!(drop_index(1, 9999.0, 5), 4);
    }

    #[test]
    fn rows_are_keyed_by_entry_not_by_link() {
        let o = Opts::default();
        assert_eq!(row_key(&o, Some(3)), "q-3");
        assert_eq!(row_key(&Opts { n: 2, ..o }, None), "q-c2");
        assert_eq!(clear_label(3), "Clear queue (3)");
    }
}
