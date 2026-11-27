//! The window: sidebar, top bar, the routed page, the now-playing dock and the overlay layer.

pub mod account;
pub mod browse;
pub mod dock;
pub mod library;
pub mod library_local;
pub mod lyrics_panel;
pub mod movies;
pub mod music;
pub mod onboarding;
pub mod profile;
pub mod queue_row;
pub mod search_view;
pub mod settings;
pub mod shelves;
pub mod sidebar;
pub mod states;
pub mod sync;
pub mod topbar;
pub mod update;
pub mod watch;
pub mod watch_controls;
pub mod widgets;

use rune::{Cx, El, Transition, el, row};

use crate::app::{App, Route};
use crate::theme::sz;

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    cx.reduced_motion(app.config.reduced_motion || cx.system_reduced_motion());
    crate::themes::observe_system_dark(app, cx.system_dark());
    let t = &app.theme;
    let width = cx.layout_size("window").map(|s| s[0]).unwrap_or(1440.0);
    let fullscreen_watch = app.route == Route::Watch && app.player.fullscreen;
    // Music Now Playing is a full-window layer: no sidebar or top bar.
    let immersive = app.route == Route::Watch
        && app
            .player
            .now
            .as_ref()
            .is_some_and(crate::player::session::Now::is_music);
    // While a video plays the sidebar folds to its icon rail, so the picture gets the room.
    let nav_w = if app.route == Route::Watch {
        width.min(1099.0)
    } else {
        width
    };

    let page = match &app.route {
        Route::Feed(f) => browse::view(app, cx, f),
        Route::Watch => watch::view(app, cx),
        Route::Downloads => crate::downloads::view(app, cx),
        Route::Library(tab) => library::view(app, cx, *tab),
        Route::OfflinePlaylist(id) => library::playlist_view(app, cx, id),
        Route::LocalPlaylist(id) => library_local::playlist_view(app, cx, id),
        Route::Movies | Route::MovieSearch(_) => movies::view(app, cx),
        Route::Settings(section) => settings::view(app, cx, *section),
        Route::Account => account::view(app, cx),
    };
    let route_key = route_key(&app.route);
    let page = el()
        .key(format!("page-{route_key}"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .transition(Transition::blur_replace())
        .child(page);

    let show_dock = app.player.now.is_some() && app.route != Route::Watch;
    let main = el()
        .key("main")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(t.bg)
        .child(page)
        // Every page fades out under the capsule and stays solid beside it, so no title or
        // row reads past its ends; it takes no input, so the fade zone stays clickable.
        .child(if show_dock {
            el().key("dock-scrim-layer")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(sz::DOCK + sz::DOCK_GAP + 72.0)
                .inert()
                .child(widgets::dock_scrim(app))
        } else {
            el().key("dock-scrim-layer")
        })
        .child(topbar::view(app, cx))
        .child(if show_dock {
            dock::view(app, cx)
        } else {
            el().key("dock-none")
        });

    let mut root = el()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.bg)
        .hover_motion_within(rune::tok::motion::SNAP, rune::tok::motion::SETTLE);
    if fullscreen_watch || immersive {
        root = root.child(watch::view(app, cx));
    } else {
        root = root.child(
            row()
                .w_full()
                .h_full()
                .child(sidebar::view(app, cx, nav_w))
                .child(main),
        );
        if let Some(over) = sidebar::overlay(app, nav_w) {
            root = root.child(over);
        }
    }
    let bottom = if show_dock { sz::DOCK_ROOM + 8.0 } else { 28.0 };
    root = root.child(widgets::toasts(app, bottom));
    if let Some(m) = widgets::menu_layer(app) {
        root = root.child(m);
    }
    if let Some(step) = app.onboarding {
        root = root.child(onboarding::view(app, cx, step));
    } else if app.update.prompt {
        root = root.child(update::prompt(app));
    }
    root
}

pub fn route_key(r: &Route) -> String {
    match r {
        Route::Feed(f) => format!("feed-{}", f.key().len() as u64 ^ hash(&f.key())),
        Route::Watch => "watch".into(),
        Route::Downloads => "downloads".into(),
        Route::Library(t) => format!("library-{t:?}"),
        Route::OfflinePlaylist(id) => format!("offline-{id}"),
        Route::LocalPlaylist(id) => format!("playlist-{id}"),
        Route::Movies => "movies".into(),
        Route::MovieSearch(q) => format!("movies-search-{}", hash(q)),
        Route::Settings(_) => "settings".into(),
        Route::Account => "account".into(),
    }
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
