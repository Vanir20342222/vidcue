//! The Queue page: what is playing, the manual queue (drag to reorder, a ⋮ menu that works
//! from the keyboard, remove with Undo) and the autoplay tail under its own divider.
//!
//! Every row sits on the Library list columns (`list_row`), so the now-playing highlight,
//! titles, artists and durations line up: a lead slot (drag handle, playing mark or nothing),
//! art, title, artist, album or plays, the duration at the column edge, then the ⋮.

use rune::{Drag, El, Icon, KeyEvent, Phase, Tx, col, el, icon, text};
use vidcue_core::Media;

use super::{
    Layout, ROW_H, RowOpts, Tone, list_header, list_row, move_target, plural, presence,
    section_title, short_hash, third_label,
};
use crate::app::{App, MenuAction, MenuItem, ToastAction, ToastKind};
use crate::icons as ic;
use crate::player::session::{play_next_item, queue_move, queue_remove};
use crate::theme::{Theme, sz, ty};
use crate::ui::widgets;

const LEAD_W: f32 = 24.0;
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
/// the manual queue, the rest of the list being played ("Next from Night Drive"), and autoplay
/// picks. The player names the list; this reads the same heading so both views agree.
pub(super) fn context_heading(app: &App) -> String {
    app.player.context_heading()
}

/// The now-playing row, pinned above the page's scroll so it stays in view. `inner` is the
/// list's width inside the page padding.
pub(super) fn now_row(app: &App, inner: f32) -> Option<El> {
    let now = app.player.now.as_ref()?;
    if !app.page_match([now.media.title.as_str(), now.media.creator.as_str()]) {
        return None;
    }
    let t = &app.theme;
    Some(
        col()
            .key("q-now-pinned")
            .w_full()
            .child(
                section_title(t, "Now playing", None)
                    .w(super::list_width(inner) + sz::PAGE_PAD * 2.0),
            )
            .child(media_row(app, &now.media, Kind::Now, "q-now", inner))
            .child(
                el().w_full()
                    .px(sz::PAGE_PAD)
                    .pt(14.0)
                    .child(el().w(super::list_width(inner)).h(1.0).fill(t.hairline)),
            ),
    )
}

pub(super) fn body(app: &App, inner: f32) -> El {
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
    // Same rule as the player's Up next: only the playing item's own pending entry is hidden,
    // so a deliberate repeat stays listed.
    let queued: Vec<(usize, &Media)> = app
        .player
        .visible_queue()
        .into_iter()
        .filter(|(_, m)| shown(m))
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
        page = page.child(next_heading(app, queued.len(), inner));
        if !queued.is_empty() {
            page = page.child(list_header(app, inner, true, queue_third(app)));
        }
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
        page = page
            .child(presence(media_row(app, m, Kind::Queued(i), &key, inner)).offset(0.0, offset));
    }
    if !context.is_empty() {
        // The rest of the list, or autoplay picks: apart, under a divider, in quieter rows.
        page = page
            .child(
                el().w_full()
                    .px(sz::PAGE_PAD)
                    .pt(22.0)
                    .child(el().w(super::list_width(inner)).h(1.0).fill(t.hairline)),
            )
            .child(
                section_title(
                    t,
                    &context_heading(app),
                    Some(plural(context.len(), "item")),
                )
                .w(super::list_width(inner) + sz::PAGE_PAD * 2.0),
            );
        for (i, m) in context.into_iter().enumerate() {
            let key = format!("ctx-{i}-{}", short_hash(&m.url));
            page = page.child(presence(media_row(app, m, Kind::Autoplay, &key, inner)));
        }
    }
    page
}

/// One row on the page's columns.
fn media_row(app: &App, m: &Media, kind: Kind, key: &str, inner: f32) -> El {
    let t = &app.theme;
    let len = app.player.queue.len();
    let lead: El = match kind {
        Kind::Queued(i) => handle(t, i, key),
        Kind::Now => widgets::now_playing_marker(t),
        Kind::Autoplay => el().w(LEAD_W),
    };
    let media = m.clone();
    let url = m.url.clone();
    let mut r = list_row(
        app,
        m,
        key,
        inner,
        RowOpts {
            lead: Some(lead),
            menu: Some(menu(app, m, kind)),
            // The queue's ⋮ carries its moves, so it stays in view for every row.
            more_always: true,
            layout: Layout::Table,
            third: queue_third(app).is_some(),
            tone: match kind {
                Kind::Now => Tone::Now,
                Kind::Queued(_) => Tone::Normal,
                Kind::Autoplay => Tone::Quiet,
            },
        },
    )
    .focusable(true);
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
        .px(sz::PAGE_PAD - 10.0)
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

/// The queue table's third column, over everything it lists (now, queued and the list), so
/// every row shares one set of columns.
fn queue_third(app: &App) -> Option<&'static str> {
    let mut all: Vec<Media> = app.player.queue.clone();
    all.extend(app.player.context_items());
    if let Some(n) = &app.player.now {
        all.push(n.media.clone());
    }
    third_label(&all)
}

/// "Next in queue" with its count, and Clear on the section it empties. Clear takes the whole
/// manual queue, also what a filter hides, so with a filter on it says "Clear all".
fn next_heading(app: &App, shown: usize, inner: f32) -> El {
    let t = &app.theme;
    let total = app.player.queue.len();
    // The heading spans the table, so Clear sits over the rows it empties.
    let mut heading = section_title(
        t,
        "Next in queue",
        (shown > 0).then(|| plural(shown, "item")),
    )
    .w(super::list_width(inner) + sz::PAGE_PAD * 2.0);
    if total > 0 {
        let label = if app.page_filter.is_empty() {
            format!("Clear {total}")
        } else {
            format!("Clear all {total}")
        };
        heading = heading.child(el().grow(1.0)).child(
            widgets::button(t, &label, Some(&ic::TRASH), widgets::Kind::Ghost)
                .key("queue-clear")
                .help("Remove everything you queued (Now playing and the list keep going)")
                .on_press(clear),
        );
    }
    heading
}

/// Empties the manual queue, last item first, one engine call at a time so each index and
/// URL check still holds when it runs; then offers Undo with what it took.
pub(super) fn clear(app: &mut App) {
    let taken = app.player.queue.clone();
    let pending: Vec<(usize, String)> = taken
        .iter()
        .enumerate()
        .map(|(i, m)| (i, m.url.clone()))
        .collect();
    app.player.queue.clear();
    clear_step(app, pending, taken);
}

fn clear_step(app: &mut App, mut pending: Vec<(usize, String)>, taken: Vec<Media>) {
    use crate::backend::op;
    use serde_json::json;
    let Some((index, url)) = pending.pop() else {
        let n = taken.len();
        app.toast_with(
            ToastKind::Info,
            format!("Cleared {}", plural(n, "item")),
            Some(("Undo".into(), ToastAction::UndoQueueClear(taken))),
        );
        app.player.refresh_up_next(&app.be);
        return;
    };
    app.be.call(
        op("queue_remove", json!({ "index": index, "url": url })),
        move |app, r, _| match r {
            Ok(_) => clear_step(app, pending, taken),
            Err(e) => {
                app.toast(ToastKind::Error, e.to_string());
                app.player.refresh_up_next(&app.be);
            }
        },
    );
}

/// Undo for Clear: queues the cleared items again, in their order and ahead of anything queued
/// since, one engine call at a time.
pub fn restore(app: &mut App, items: Vec<Media>) {
    restore_step(app, items, 0);
}

fn restore_step(app: &mut App, items: Vec<Media>, at: usize) {
    use crate::backend::op;
    use serde_json::json;
    let Some(media) = items.get(at).cloned() else {
        app.player.refresh_up_next(&app.be);
        return;
    };
    let url = media.url.clone();
    app.be.call(
        op("enqueue", json!({ "media": media })),
        move |app, r, _| match r {
            Ok(v) => {
                let count = v["count"].as_u64().unwrap_or(0) as usize;
                if count > 0 && count - 1 > at {
                    app.be.call(
                        op(
                            "queue_move",
                            json!({ "from": count - 1, "to": at, "url": url }),
                        ),
                        move |app, _, _| restore_step(app, items, at + 1),
                    );
                } else {
                    restore_step(app, items, at + 1);
                }
            }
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
