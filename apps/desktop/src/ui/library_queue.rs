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

/// What plays after the current item, as the engine will pick it: the first queued entry; else,
/// once the queue is empty, the rest of the list (autoplay picks only while Autoplay is on).
enum Next {
    /// A queue entry: its index in `player.queue` and the item.
    Entry(usize, Media),
    /// The first item of the list being played, after the queue.
    Context(Media),
}

fn plays_next(app: &App) -> Option<Next> {
    if let Some((i, m)) = app.player.visible_queue().first() {
        return Some(Next::Entry(*i, (*m).clone()));
    }
    let related = app.player.context["related"].as_bool().unwrap_or(false);
    if related && !app.config.autoplay_related {
        return None;
    }
    context_list(app).into_iter().next().map(Next::Context)
}

/// The list being played, after the queue: the playing item and queued items leave it, so an
/// item shows once.
fn context_list(app: &App) -> Vec<Media> {
    let queue = &app.player.queue;
    let now_url = app.player.now.as_ref().map(|n| n.media.url.as_str());
    app.player
        .context_items()
        .into_iter()
        .filter(|m| Some(m.url.as_str()) != now_url && !queue.iter().any(|q| q.url == m.url))
        .collect()
}

/// The width of the position column ("1", "12") in front of every queue row.
const POS_W: f32 = 28.0;

/// A queue row behind its place in the playback order, so a filter's gaps show (#2, #5…).
fn numbered(app: &App, pos: Option<usize>, row: El) -> El {
    let t = &app.theme;
    rune::row()
        .w_full()
        .center_y()
        .child(
            el().w(POS_W).items_end().pr(6.0).child(
                text(pos.map(|p| p.to_string()).unwrap_or_default())
                    .font(ty::NUM)
                    .color(t.faint),
            ),
        )
        .child(el().grow(1.0).min_w(0.0).child(row))
}

/// What is playing and what plays next, pinned above the page's scroll. Both stay in view
/// whatever the filter matches, so the page always shows the real order. `inner` is the
/// list's width inside the page padding.
pub(super) fn now_row(app: &App, inner: f32) -> Option<El> {
    let now = app.player.now.as_ref();
    let next = plays_next(app);
    if now.is_none() && next.is_none() {
        return None;
    }
    let t = &app.theme;
    let head = |title: &str| {
        section_title(t, title, None)
            .pt(8.0)
            .w(super::column_box(super::list_width(inner)))
    };
    let mut c = col().key("q-now-pinned").w_full();
    if let Some(now) = now {
        c = c.child(head("Now playing")).child(rows_box(inner).child(numbered(
            app,
            None,
            queue_row(
                app,
                None,
                &now.media,
                Opts {
                    prefix: "qp-now-",
                    playing: true,
                    ..Opts::default()
                },
            ),
        )));
    }
    if let Some(next) = next {
        let row = match &next {
            Next::Entry(i, m) => numbered(app, Some(1), entry_row(app, *i, m)),
            Next::Context(m) => numbered(
                app,
                Some(1),
                queue_row(
                    app,
                    None,
                    m,
                    Opts {
                        prefix: "qp-next-",
                        ..Opts::default()
                    },
                ),
            ),
        };
        c = c
            .child(
                head("Plays next").child(
                    rune::row()
                        .key("queue-plays-next")
                        .h(22.0)
                        .px(9.0)
                        .gap(5.0)
                        .center_y()
                        .radius(sz::R_PILL)
                        .fill(t.accent_soft)
                        .child(rune::icon(&ic::PLAY, 10.0).color(t.accent))
                        .child(
                            text(match next {
                                Next::Entry(..) => "From your queue".to_owned(),
                                Next::Context(_) => context_heading(app),
                            })
                            .font(ty::LABEL)
                            .color(t.accent),
                        ),
                ),
            )
            .child(rows_box(inner).child(row));
    }
    Some(
        c.child(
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
    let context = context_list(app);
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
    // Positions in the real playback order: the queue (as the player's Up next lists it, so a
    // deliberate repeat stays listed), then the list. The next item is pinned above, so the
    // sections start after it; a filter keeps each row's number, and its gaps show.
    let next = plays_next(app);
    let visible = app.player.visible_queue();
    let skip_entry = match &next {
        Some(Next::Entry(i, _)) => Some(*i),
        _ => None,
    };
    let queued: Vec<(usize, usize, &Media)> = visible
        .iter()
        .enumerate()
        .filter(|(_, (i, m))| Some(*i) != skip_entry && shown(m))
        .map(|(pos, (i, m))| (pos + 1, *i, *m))
        .collect();
    let skip_context = matches!(next, Some(Next::Context(_)));
    let base = visible.len();
    let context: Vec<(usize, &Media)> = context
        .iter()
        .enumerate()
        .filter(|(n, m)| !(skip_context && *n == 0) && shown(m))
        .map(|(n, m)| (base + n + 1, m))
        .collect();
    let rest_queued = visible.len() - usize::from(skip_entry.is_some());
    if filtering && queued.is_empty() && context.is_empty() {
        return page.child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "Nothing else in the queue matches that filter.",
        ));
    }
    if !filtering || !queued.is_empty() {
        page = page.child(next_heading(app, queued.len(), inner));
        if app.scratch.contains_key(CONFIRM_KEY) && !app.player.queue.is_empty() {
            page = page.child(confirm_clear(app, queued.len(), inner));
        }
    }
    if rest_queued == 0 && !filtering {
        let words = if queue.is_empty() {
            "Nothing queued. Use “Add to queue” or “Play next” on any item."
        } else {
            "Nothing else queued after the next item."
        };
        page = page.child(
            el().px(sz::PAGE_PAD)
                .py(6.0)
                .child(text(words).font(ty::BODY).color(t.muted)),
        );
    }
    let mut rows = rows_box(inner);
    for (pos, i, m) in queued {
        rows = rows.child(presence(numbered(app, Some(pos), entry_row(app, i, m))));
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
        for (n, (pos, m)) in context.into_iter().enumerate() {
            rows = rows.child(presence(numbered(
                app,
                Some(pos),
                queue_row(
                    app,
                    None,
                    m,
                    Opts {
                        prefix: "qp-",
                        n,
                        ..Opts::default()
                    },
                ),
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

/// While Clear's confirmation shows (in `App::scratch`, so leaving the page drops it).
const CONFIRM_KEY: &str = "queue-clear-confirm";

/// The page's own Autoplay switch: the same setting as the player's Up next footer and the
/// capsule's quick queue, so the full page shows what decides the tail.
pub(super) fn autoplay_switch(app: &App) -> El {
    let t = &app.theme;
    let on = app.config.autoplay_related;
    rune::row()
        .key("queue-autoplay")
        .gap(8.0)
        .center_y()
        .help("Play suggested items when the queue and the list run out")
        .child(
            text("Autoplay")
                .font(ty::SMALL_STRONG)
                .color(if on { t.text } else { t.muted }),
        )
        .child(
            widgets::switch(t, "queue-autoplay-switch", on)
                .on_press(move |s: &mut App| s.edit_config(|c| c.autoplay_related = !on)),
        )
}

/// "Next in queue" with its count, and Clear on the section it empties. Clear asks first,
/// saying how many it takes (and how many of those a filter hides), then offers Undo.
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
        let label = queue_row::clear_label(total);
        heading = heading.child(el().grow(1.0)).child(
            widgets::button(t, &label, Some(&ic::TRASH), widgets::Kind::Ghost)
                .key("queue-clear")
                .on_press(|s: &mut App| {
                    if s.scratch.remove(CONFIRM_KEY).is_none() {
                        s.scratch.insert(CONFIRM_KEY.into(), String::new());
                    }
                }),
        );
    }
    heading
}

/// Clear's confirmation, under the heading: the scope in words before anything goes.
fn confirm_clear(app: &App, shown: usize, inner: f32) -> El {
    let t = &app.theme;
    let total = app.player.queue.len();
    let hidden = total.saturating_sub(shown);
    let mut words = format!("Clear all {}?", plural(total, "queued item"));
    if !app.page_filter.is_empty() && hidden > 0 {
        words = format!(
            "Clear all {}, including {} hidden by the filter?",
            plural(total, "queued item"),
            hidden
        );
    }
    el().w_full().px(sz::PAGE_PAD).pb(8.0).child(
        rune::row()
            .key("queue-clear-confirm")
            .w(super::list_width(inner) - 20.0)
            .px(14.0)
            .py(10.0)
            .gap(10.0)
            .center_y()
            .radius(sz::R_MD)
            .fill(t.raised)
            .border(1.0, t.border)
            .child(rune::icon(&ic::TRASH, 16.0).color(t.error))
            .child(
                text(words)
                    .font(ty::BODY_STRONG)
                    .color(t.text)
                    .grow(1.0)
                    .shrink(),
            )
            .child(
                widgets::button(t, "Cancel", None, widgets::Kind::Ghost)
                    .key("queue-clear-cancel")
                    .on_press(|s: &mut App| {
                        s.scratch.remove(CONFIRM_KEY);
                    }),
            )
            .child(
                widgets::button(t, "Clear", Some(&ic::TRASH), widgets::Kind::Danger)
                    .key("queue-clear-go")
                    .on_press(|s: &mut App| {
                        s.scratch.remove(CONFIRM_KEY);
                        clear(s);
                    }),
            ),
    )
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
