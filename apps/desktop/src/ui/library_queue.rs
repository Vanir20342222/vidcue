//! The Queue page: what is playing, the manual queue (drag to reorder, a ⋮ menu that works
//! from the keyboard, remove with Undo) and the autoplay tail under its own divider.
//!
//! Every row is the shared queue row (`ui::queue_row`), the same one Now Playing's Up next and
//! the capsule's quick Up next draw: handle, art, title and artist, duration, ⋮. Rows know their
//! queue entry, so a song queued twice is two rows and only the playing entry looks playing.

use rune::{El, KeyEvent, Tx, col, el, text};
use vidcue_core::Media;

use super::{move_target, plural, presence, section_title};
use crate::app::{App, ToastAction, ToastKind};
use crate::icons as ic;
use crate::player::session::{queue_move, queue_remove};
use crate::theme::{sz, ty};
use crate::ui::queue_row::{self, Opts, queue_row};
use crate::ui::widgets;

/// The section names every queue view uses (the player's Up next panel too): what plays now,
/// the manual queue, the rest of the list being played ("Next from Night Drive"), and autoplay
/// picks. The player names the list; this reads the same heading so both views agree.
pub(super) fn context_heading(app: &App) -> String {
    app.player.context_heading()
}

/// The page's rows: a column the table's width, at the page gutter.
fn rows_box(inner: f32) -> El {
    col()
        .w(super::list_width(inner))
        .mx(sz::PAGE_PAD - 10.0)
        .gap(0.0)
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
                    .w(super::column_box(super::list_width(inner))),
            )
            .child(rows_box(inner).child(queue_row(
                app,
                None,
                &now.media,
                Opts {
                    prefix: "qp-now-",
                    playing: true,
                    ..Opts::default()
                },
            )))
            .child(
                el().w_full().px(sz::PAGE_PAD).pt(14.0).child(
                    el().w(super::list_width(inner) - 20.0)
                        .h(1.0)
                        .fill(t.hairline),
                ),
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
    let mut rows = rows_box(inner);
    for (i, m) in queued {
        rows = rows.child(presence(entry_row(app, i, m)));
    }
    page = page.child(rows);
    if !context.is_empty() {
        // The rest of the list, or autoplay picks: apart, under a divider.
        page = page
            .child(
                el().w_full().px(sz::PAGE_PAD).pt(22.0).child(
                    el().w(super::list_width(inner) - 20.0)
                        .h(1.0)
                        .fill(t.hairline),
                ),
            )
            .child(
                section_title(
                    t,
                    &context_heading(app),
                    Some(plural(context.len(), "item")),
                )
                .w(super::column_box(super::list_width(inner))),
            );
        let mut rows = rows_box(inner);
        for (n, m) in context.into_iter().enumerate() {
            rows = rows.child(presence(queue_row(
                app,
                None,
                m,
                Opts {
                    prefix: "qp-",
                    n,
                    ..Opts::default()
                },
            )));
        }
        page = page.child(rows);
    }
    page
}

/// A manual queue entry: the shared row, plus the page's keyboard moves (Alt+↑/↓ reorder,
/// Delete removes), the same actions as the handle and the ⋮ menu.
fn entry_row(app: &App, i: usize, m: &Media) -> El {
    let len = app.player.queue.len();
    let url = m.url.clone();
    queue_row(
        app,
        Some(i),
        m,
        Opts {
            prefix: "qp-",
            ..Opts::default()
        },
    )
    .focusable(true)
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
    })
}

/// "Next in queue" with its count, and Clear on the section it empties. Clear takes the whole
/// manual queue, also what a filter hides; its tooltip says so while a filter is on.
fn next_heading(app: &App, shown: usize, inner: f32) -> El {
    let t = &app.theme;
    let total = app.player.queue.len();
    // The heading spans the table, so Clear sits over the rows it empties.
    let mut heading = section_title(
        t,
        "Next in queue",
        (shown > 0).then(|| plural(shown, "item")),
    )
    .w(super::column_box(super::list_width(inner)));
    if total > 0 {
        // One label in every state; with a filter on, the tooltip says it takes everything.
        let label = queue_row::clear_label(total);
        heading = heading.child(el().grow(1.0)).child(
            widgets::button(t, &label, Some(&ic::TRASH), widgets::Kind::Ghost)
                .key("queue-clear")
                .help(if app.page_filter.is_empty() {
                    "Remove everything you queued (Now playing and the list keep going)"
                } else {
                    "Remove everything you queued, including items the filter hides"
                })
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
