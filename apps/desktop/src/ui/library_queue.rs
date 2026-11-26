//! The Queue page: what is playing, the manual queue (drag to reorder, a ⋮ menu that works
//! from the keyboard, remove with Undo) and the autoplay tail under its own divider.
//!
//! Every row sits on the same columns, so the now-playing highlight, titles and durations line
//! up: a lead slot (drag handle, playing mark or nothing), art, title and meta, the ⋮ menu, then
//! the duration flush right.

use rune::{Color, Drag, El, Icon, KeyEvent, Phase, Tx, col, el, icon, row, text};
use vidcue_core::{Media, MediaKind};

use super::{move_target, plural, presence, section_title, short_hash};
use crate::app::{App, MenuAction, MenuItem};
use crate::icons as ic;
use crate::images::{Size, thumb_url};
use crate::player::session::{play_next_item, queue_move, queue_remove};
use crate::theme::{Theme, sz, ty};
use crate::ui::widgets;

/// A row's height: 8 pt padding around 52 pt art. Drags count whole rows with it.
const ROW_H: f32 = 68.0;
const LEAD_W: f32 = 24.0;
const DURATION_W: f32 = 64.0;
/// Where a drag is: the row being dragged and how far it has moved, in points.
const DRAG_KEY: &str = "queue-drag";

/// Six dots: the drag handle.
static GRIP: Icon = Icon {
    name: "vc-grip",
    view: 24.0,
    body: r#"<g fill="currentColor"><circle cx="9" cy="6" r="1.6"/><circle cx="15" cy="6" r="1.6"/><circle cx="9" cy="12" r="1.6"/><circle cx="15" cy="12" r="1.6"/><circle cx="9" cy="18" r="1.6"/><circle cx="15" cy="18" r="1.6"/></g>"#,
};

/// Which kind of row: it decides the lead slot, the menu and what a press does.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Now,
    /// A manual queue entry at this index.
    Queued(usize),
    /// An autoplay/context item.
    Autoplay,
}

fn drag(app: &App) -> Option<(usize, f32)> {
    let v = app.scratch.get(DRAG_KEY)?;
    let (i, dy) = v.split_once(' ')?;
    Some((i.parse().ok()?, dy.parse().ok()?))
}

/// Where a row dropped `dy` points from index `i` lands, in a queue of `len`.
fn drop_index(i: usize, dy: f32, len: usize) -> usize {
    let shift = (dy / ROW_H).round() as i64;
    (i as i64 + shift).clamp(0, len.saturating_sub(1) as i64) as usize
}

/// The section names every queue view uses (the player's Up next panel too): what plays now,
/// the manual queue, the rest of the list being played, and autoplay picks.
pub(super) fn context_heading(app: &App) -> String {
    if app.player.context["related"].as_bool().unwrap_or(false) {
        return "Autoplay".into();
    }
    match ["title", "name"]
        .iter()
        .find_map(|k| app.player.context[*k].as_str())
        .filter(|s| !s.trim().is_empty())
    {
        Some(name) => format!("Next from {name}"),
        None => "Next from this list".into(),
    }
}

/// The now-playing row, pinned above the page's scroll so it stays in view.
pub(super) fn now_row(app: &App) -> Option<El> {
    let now = app.player.now.as_ref()?;
    if !app.page_match([now.media.title.as_str(), now.media.creator.as_str()]) {
        return None;
    }
    let t = &app.theme;
    Some(
        col()
            .key("q-now-pinned")
            .w_full()
            .child(section_title(t, "Now playing", None))
            .child(media_row(
                app,
                &now.media,
                Kind::Now,
                "q-now",
                wide_art(app),
            ))
            .child(
                el().w_full()
                    .px(sz::PAGE_PAD)
                    .pt(14.0)
                    .child(el().w_full().h(1.0).fill(t.hairline)),
            ),
    )
}

/// One art width for the whole page, so titles start on one line even in a mixed queue.
fn wide_art(app: &App) -> bool {
    app.player
        .now
        .iter()
        .map(|n| &n.media)
        .chain(app.player.queue.iter())
        .chain(app.player.context_items().iter())
        .any(|m| !square(m))
}

pub(super) fn body(app: &App) -> El {
    let t = &app.theme;
    let queue = &app.player.queue;
    let now_url = app.player.now.as_ref().map(|n| n.media.url.as_str());
    // An item shows once: the playing one is not "next", and queued items leave the list.
    let context: Vec<Media> = app
        .player
        .context_items()
        .into_iter()
        .filter(|m| Some(m.url.as_str()) != now_url && !queue.iter().any(|q| q.url == m.url))
        .collect();
    let mut page = col().w_full();
    if app.player.now.is_none() && queue.is_empty() && context.is_empty() {
        return page.child(widgets::empty_state(
            t,
            &ic::QUEUE,
            "The queue is empty",
            "Add videos and songs from their ⋮ menu, or just start playing something.",
        ));
    }
    let filtering = !app.page_filter.is_empty();
    let shown = |m: &Media| app.page_match([m.title.as_str(), m.creator.as_str()]);
    let wide_art = wide_art(app);
    let queued: Vec<(usize, &Media)> = queue
        .iter()
        .enumerate()
        .filter(|(_, m)| Some(m.url.as_str()) != now_url && shown(m))
        .collect();
    let context: Vec<&Media> = context.iter().filter(|m| shown(m)).collect();
    if filtering && queued.is_empty() && context.is_empty() {
        return page.child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing in the queue matches that search.",
        ));
    }
    if !filtering || !queued.is_empty() {
        page = page.child(section_title(
            t,
            "Next in queue",
            (!queued.is_empty()).then(|| plural(queued.len(), "item")),
        ));
    }
    if queue.is_empty() {
        page = page.child(
            el().px(sz::PAGE_PAD).py(6.0).child(
                text("Nothing queued. Use “Add to queue” or “Play next” on any item.")
                    .font(ty::BODY)
                    .color(t.muted),
            ),
        );
    }
    let mut seen: Vec<&str> = Vec::new();
    // Dragging works on the whole queue; while the list is filtered the menu still reorders.
    let dragging = if filtering { None } else { drag(app) };
    for (i, m) in queued {
        let n = seen.iter().filter(|u| **u == m.url).count();
        seen.push(&m.url);
        let key = format!("q-{}-{n}", short_hash(&m.url));
        // While a row is dragged it follows the pointer; the rows it passes step aside.
        let offset = match dragging {
            Some((from, dy)) if from == i => dy,
            Some((from, dy)) => {
                let to = drop_index(from, dy, queue.len());
                if from < i && i <= to {
                    -ROW_H
                } else if to <= i && i < from {
                    ROW_H
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        page = page.child(
            presence(media_row(app, m, Kind::Queued(i), &key, wide_art)).offset(0.0, offset),
        );
    }
    if !context.is_empty() {
        // The rest of the list, or autoplay picks: apart, under a divider, in quieter rows.
        page = page
            .child(
                el().w_full()
                    .px(sz::PAGE_PAD)
                    .pt(22.0)
                    .child(el().w_full().h(1.0).fill(t.hairline)),
            )
            .child(section_title(
                t,
                &context_heading(app),
                Some(plural(context.len(), "item")),
            ));
        for (i, m) in context.into_iter().enumerate() {
            let key = format!("ctx-{i}-{}", short_hash(&m.url));
            page = page.child(presence(media_row(app, m, Kind::Autoplay, &key, wide_art)));
        }
    }
    page
}

fn square(m: &Media) -> bool {
    matches!(
        m.kind,
        MediaKind::Song | MediaKind::Album | MediaKind::Station | MediaKind::Artist
    )
}

fn art(app: &App, m: &Media, wide_slot: bool) -> El {
    let t = &app.theme;
    let sq = square(m);
    let (w, h) = if sq { (52.0, 52.0) } else { (92.0, 52.0) };
    let size = if sq { Size::SQUARE } else { Size::CARD };
    let mut a = el()
        .w(w)
        .h(h)
        .radius(sz::R_SM)
        .clip_rounded(sz::R_SM)
        .fill(t.raised)
        .center();
    a = match app
        .images
        .get(&thumb_url(m, size), size)
        .filter(|_| app.config.thumbnails)
    {
        Some(img) => a.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
        ),
        None => a.child(widgets::art_fallback(t, m, 18.0)),
    };
    // A square cover in a page of video thumbnails keeps the wide slot, centred in it.
    if wide_slot && sq {
        el().w(92.0).h(52.0).center().child(a)
    } else {
        a
    }
}

/// One row on the page's columns.
fn media_row(app: &App, m: &Media, kind: Kind, key: &str, wide_art: bool) -> El {
    let t = &app.theme;
    let len = app.player.queue.len();
    let lead: El = match kind {
        Kind::Queued(i) => handle(t, i, key),
        Kind::Now => el()
            .w(LEAD_W)
            .center()
            .child(icon(&ic::SPEAKER, 16.0).color(t.accent)),
        Kind::Autoplay => el().w(LEAD_W),
    };
    let meta = widgets::meta_line(app, m);
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
        text(&m.title)
            .font(ty::BODY_STRONG)
            .color(match kind {
                Kind::Now => t.accent,
                Kind::Autoplay => t.text.mix(t.muted, 0.35),
                Kind::Queued(_) => t.text,
            })
            .max_lines(1),
    );
    if !meta.is_empty() {
        words = words.child(text(meta).font(ty::SMALL).color(t.muted).max_lines(1));
    }
    let more_key = format!("{key}-more");
    let items = menu(app, m, kind);
    let more = el()
        .key(more_key.clone())
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .hover(t.hover)
        .role("button")
        .label("More actions")
        .help("More actions")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| widgets::open_menu(s, more_key.clone(), items.clone()))
        .child(icon(&ic::MORE, 16.0).color(t.muted));
    let duration = el().w(DURATION_W).child(
        row().w_full().justify_end().child(
            text(widgets::duration_text(m).unwrap_or_default())
                .font(ty::NUM)
                .color(t.muted),
        ),
    );
    let media = m.clone();
    let url = m.url.clone();
    let mut r = row()
        .key(key.to_owned())
        .label(m.title.as_str())
        .w_full()
        .h(ROW_H)
        .pl(6.0)
        .pr(12.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .hover_group()
        .fill(if kind == Kind::Now {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .child(lead)
        .child(art(app, m, wide_art))
        .child(words)
        .child(more)
        .child(duration);
    match kind {
        Kind::Now => {}
        Kind::Queued(i) => {
            r = r
                .on_press(move |s: &mut App| play_next_item(s, media.clone(), true))
                // Alt+↑/↓ reorder, Delete removes: the same actions as the handle and menu.
                .on_key(move |s: &mut App, e: &KeyEvent, _tx: &mut Tx| {
                    if s.player.queue.get(i).is_none_or(|q| q.url != url) {
                        return false;
                    }
                    match e.key {
                        rune::Key::Up if e.mods.alt => {
                            if let Some(to) = move_target(i, len, -1) {
                                queue_move(s, i, to);
                            }
                            true
                        }
                        rune::Key::Down if e.mods.alt => {
                            if let Some(to) = move_target(i, len, 1) {
                                queue_move(s, i, to);
                            }
                            true
                        }
                        rune::Key::Delete | rune::Key::Backspace => {
                            queue_remove(s, i);
                            true
                        }
                        _ => false,
                    }
                });
        }
        Kind::Autoplay => {
            r = r.on_press(move |s: &mut App| play_next_item(s, media.clone(), false));
        }
    }
    // The same inset for every row, the now-playing one included.
    el().key(format!("{key}-wrap"))
        .w_full()
        .px(sz::PAGE_PAD - 6.0)
        .child(r)
}

/// The drag handle: always visible, it moves the row by whole rows on release.
fn handle(t: &Theme, i: usize, key: &str) -> El {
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
                    queue_move(s, i, to);
                }
            } else {
                s.scratch.insert(DRAG_KEY.into(), format!("{i} {}", d.dy));
            }
        })
        .child(icon(&GRIP, 16.0).color(t.faint))
}

/// The ⋮ menu: queue moves and remove for manual entries, then the item's own actions.
fn menu(app: &App, m: &Media, kind: Kind) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if let Kind::Queued(i) = kind {
        let len = app.player.queue.len();
        let item = |label: &str, glyph: &'static Icon, action: MenuAction| MenuItem {
            label: label.into(),
            icon: Some(glyph),
            action,
            checked: false,
        };
        if i > 0 {
            items.push(item(
                "Move to top",
                &ic::UP,
                MenuAction::QueueMove(i, 0, m.url.clone()),
            ));
        }
        if let Some(to) = move_target(i, len, -1) {
            items.push(item(
                "Move up",
                &ic::UP,
                MenuAction::QueueMove(i, to, m.url.clone()),
            ));
        }
        if let Some(to) = move_target(i, len, 1) {
            items.push(item(
                "Move down",
                &ic::DOWN,
                MenuAction::QueueMove(i, to, m.url.clone()),
            ));
        }
        items.push(item(
            "Remove from queue",
            &ic::CLOSE,
            MenuAction::QueueRemove(i, m.url.clone()),
        ));
    }
    items.extend(
        widgets::media_menu(app, m)
            .into_iter()
            .filter(|it| !matches!(it.action, MenuAction::Enqueue(_))),
    );
    items
}

/// Empties the manual queue, last item first, one engine call at a time so each index and
/// URL check still holds when it runs.
pub(super) fn clear(app: &mut App) {
    let pending: Vec<(usize, String)> = app
        .player
        .queue
        .iter()
        .enumerate()
        .map(|(i, m)| (i, m.url.clone()))
        .collect();
    app.player.queue.clear();
    clear_step(app, pending);
}

fn clear_step(app: &mut App, mut pending: Vec<(usize, String)>) {
    use crate::app::ToastKind;
    use crate::backend::op;
    use serde_json::json;
    let Some((index, url)) = pending.pop() else {
        app.toast(ToastKind::Success, "Queue cleared");
        app.player.refresh_up_next(&app.be);
        return;
    };
    app.be.call(
        op("queue_remove", json!({ "index": index, "url": url })),
        move |app, r, _| match r {
            Ok(_) => clear_step(app, pending),
            Err(e) => {
                app.toast(ToastKind::Error, e.to_string());
                app.player.refresh_up_next(&app.be);
            }
        },
    );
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
}
