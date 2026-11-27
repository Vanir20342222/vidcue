//! The sidebar: a floating rounded panel, as on the Android tablet. Destinations at the top, a
//! Library group, and the account and settings at its foot. Narrow windows get an icon rail of
//! the same panel. The selected row is a quiet neutral pill with a filled glyph: pink is for
//! state, never for navigation.

use rune::tok::motion;
use rune::{Color, Cx, El, Icon, col, el, icon, row, text};

use crate::app::{App, FeedRoute, LibraryTab, Route, Tab};
use crate::icons as ic;
use crate::theme::{sz, ty};

struct Item {
    id: &'static str,
    label: &'static str,
    glyph: &'static Icon,
    /// The filled form for the selected row, where one exists.
    selected_glyph: Option<&'static Icon>,
    route: Route,
}

fn items(app: &App) -> (Vec<Item>, Vec<Item>) {
    let mut main = vec![
        Item {
            id: "home",
            label: "Home",
            glyph: &ic::HOME,
            selected_glyph: Some(&ic::HOME_FILLED),
            route: Route::Feed(FeedRoute::root(Tab::Home)),
        },
        Item {
            id: "music",
            label: "Music",
            glyph: &ic::MUSIC,
            selected_glyph: Some(&ic::MUSIC_FILLED),
            route: Route::Feed(FeedRoute::root(Tab::Music)),
        },
        Item {
            id: "radio",
            label: "Radio",
            glyph: &ic::RADIO,
            selected_glyph: Some(&ic::RADIO_FILLED),
            route: Route::Feed(FeedRoute::root(Tab::Radio)),
        },
    ];
    if app.prefs.alpha_movies {
        main.push(Item {
            id: "movies",
            label: "Movies",
            glyph: &ic::FILM,
            selected_glyph: Some(&ic::FILM_FILLED),
            route: Route::Movies,
        });
    }
    let library = vec![
        Item {
            id: "library-queue",
            label: "Queue",
            glyph: &ic::QUEUE,
            selected_glyph: None,
            route: Route::Library(LibraryTab::Queue),
        },
        Item {
            id: "library-history",
            label: "Recently played",
            glyph: &ic::HISTORY,
            selected_glyph: None,
            route: Route::Library(LibraryTab::History),
        },
        Item {
            id: "library-saved",
            label: "Saved",
            glyph: &ic::BOOKMARK,
            selected_glyph: Some(&ic::BOOKMARK_FILLED),
            route: Route::Library(LibraryTab::Saved),
        },
        Item {
            id: "library-playlists",
            label: "Playlists",
            glyph: &ic::LIBRARY,
            selected_glyph: None,
            route: Route::Library(LibraryTab::Playlists),
        },
        Item {
            id: "library-following",
            label: "Following",
            glyph: &ic::FOLLOWING,
            selected_glyph: None,
            route: Route::Library(LibraryTab::Following),
        },
        Item {
            id: "downloads",
            label: "Downloads",
            glyph: &ic::DOWNLOAD,
            selected_glyph: None,
            route: Route::Downloads,
        },
    ];
    (main, library)
}

fn selected_id(app: &App) -> String {
    match &app.route {
        Route::Library(t) => format!("library-{}", format!("{t:?}").to_lowercase()),
        Route::OfflinePlaylist(_) | Route::LocalPlaylist(_) => "library-playlists".into(),
        // Searches, collections and the chips keep their catalog highlighted.
        Route::Feed(f) => match f.tab {
            Tab::Home => "home",
            Tab::Music => "music",
            Tab::Radio => "radio",
        }
        .into(),
        r => r.section().into(),
    }
}

/// The panel's width, without its outer inset.
pub fn panel_width(app: &App, window_w: f32) -> f32 {
    if settings_open(app) {
        sz::SIDEBAR
    } else if compact(app, window_w) {
        sz::SIDEBAR_COMPACT
    } else {
        sz::SIDEBAR
    }
}

/// Settings and Accounts put Settings' own list in the panel (with Back at its top) instead
/// of the app's destinations, so one column of navigation shows, never two.
fn settings_open(app: &App) -> bool {
    matches!(app.route, Route::Settings(_) | Route::Account)
}

/// Narrow windows and Watch (the caller passes a narrow width) keep the icon rail; its
/// toggle opens the full panel over the page, so the page never shifts.
fn forced_rail(window_w: f32) -> bool {
    window_w < 1100.0
}

fn compact(app: &App, window_w: f32) -> bool {
    forced_rail(window_w) || app.prefs.sidebar_compact
}

/// A panel with its left column marked: the expand/collapse control.
static PANEL_LEFT: Icon = Icon {
    name: "vc-sidebar-toggle",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/></g>"#,
};

/// Expands the rail to the full panel, or folds the panel back to the rail. Where the rail is
/// forced (narrow window, Watch) this opens the full panel over the page, or closes it;
/// elsewhere it is the saved "compact sidebar" preference, which every page honours.
fn toggle(app: &App, pre: &str, compact: bool, forced: bool) -> El {
    let t = &app.theme;
    let label = if compact {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };
    let size = if compact { 44.0 } else { 32.0 };
    let b = el()
        .key(format!("{pre}nav-toggle"))
        .size(size, size)
        .center()
        .radius(sz::R_MD)
        .hover(t.hover)
        .press_scale(0.94)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| {
            if forced {
                s.sidebar_open = compact;
            } else {
                s.edit_prefs(|p| p.sidebar_compact = !compact);
            }
        })
        .child(icon(&PANEL_LEFT, 18.0).color(t.muted));
    if compact { b.w_full() } else { b }
}

fn nav_row(
    app: &App,
    pre: &str,
    item: &Item,
    selected: bool,
    compact: bool,
    badge: Option<String>,
) -> El {
    let t = &app.theme;
    let route = item.route.clone();
    let fg = if selected { t.text } else { t.muted };
    let glyph = if selected {
        item.selected_glyph.unwrap_or(item.glyph)
    } else {
        item.glyph
    };
    let mut r = row()
        .key(format!("{pre}nav-{}", item.id))
        .h(if compact { 44.0 } else { 40.0 })
        .w_full()
        .px(if compact { 0.0 } else { 12.0 })
        .gap(16.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(if selected {
            t.hover.mix(t.text, 0.04)
        } else {
            Color::TRANSPARENT
        })
        .hover(t.hover)
        .press_scale(0.97)
        .role("tab")
        .label(item.label)
        .checked(selected)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.go_root(route.clone()));
    if compact {
        r = r.justify_center().help(item.label);
    }
    let mut glyph_box = el()
        .size(22.0, 22.0)
        .center()
        .child(icon(glyph, 20.0).color(fg));
    if compact && let Some(b) = &badge {
        glyph_box = glyph_box.child(
            el().pin(None, Some(-4.0), Some(-6.0), None)
                .h(16.0)
                .min_w(16.0)
                .px(4.0)
                .center()
                .radius(8.0)
                .fill(t.accent)
                .child(text(b).font(ty::BADGE).color(t.on_accent)),
        );
    }
    r = r.child(glyph_box);
    if !compact {
        r = r.child(
            text(item.label)
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(fg)
                .grow(1.0)
                .truncate(),
        );
        if let Some(b) = badge {
            r = r.child(
                row()
                    .h(20.0)
                    .min_w(20.0)
                    .px(6.0)
                    .center()
                    .radius(10.0)
                    .fill(t.accent)
                    .child(text(b).font(ty::BADGE).color(t.on_accent)),
            );
        }
        if item.id == "movies" {
            r = r.child(alpha_badge_for(t));
        }
    }
    r
}

/// A small "Alpha" tag in the warning colour.
pub fn alpha_badge_for(t: &crate::theme::Theme) -> El {
    crate::ui::widgets::badge("Alpha", t.warning.alpha(0.16), t.warning)
}

/// The app mark, as on Android: an amber-to-pink arc around a play triangle.
pub fn logo(size: f32) -> El {
    icon(&ic::LOGO, size)
}

pub fn view(app: &App, _cx: &mut Cx<App>, window_w: f32) -> El {
    let panel = if settings_open(app) {
        settings_panel(app)
    } else {
        destinations(
            app,
            "sidebar",
            compact(app, window_w),
            forced_rail(window_w),
            panel_width(app, window_w),
        )
    };
    room("sidebar-room", panel)
}

/// The full panel over a narrow window, with a scrim over the page: opened from the rail's
/// toggle, closed by the scrim, the toggle or picking a page. The rail stays where it was, so
/// nothing under it moves. Attach at the window root, after the page, so it draws on top.
pub fn overlay(app: &App, window_w: f32) -> Option<El> {
    if !app.sidebar_open || !forced_rail(window_w) || settings_open(app) {
        return None;
    }
    let panel = destinations(app, "sidebar-over", false, true, sz::SIDEBAR);
    Some(
        el().key("sidebar-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(
                el().key("sidebar-scrim")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(Color::BLACK.alpha(0.42))
                    .label("Close sidebar")
                    .on_press(|s: &mut App| s.sidebar_open = false)
                    .transition(rune::Transition::opacity()),
            )
            .child(
                el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .child(room("sidebar-over-room", panel))
                    .transition(
                        rune::Transition::offset(-16.0, 0.0).combined(rune::Transition::opacity()),
                    ),
            ),
    )
}

/// The gap around the panel; the page keeps its own padding on the other side.
fn room(key: &str, panel: El) -> El {
    el().key(key)
        .h_full()
        .pl(sz::PANEL_INSET)
        .py(sz::PANEL_INSET)
        .motion(motion::GLIDE)
        .child(panel)
}

/// Settings' panel: Back to where Settings was opened from, then Settings' own list.
fn settings_panel(app: &App) -> El {
    let t = &app.theme;
    let back = row()
        .key("st-back")
        .h(56.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .window_drag()
        .child(
            row()
                .h(36.0)
                .pl(8.0)
                .pr(14.0)
                .gap(8.0)
                .center_y()
                .radius(sz::R_PILL)
                .hover(t.hover)
                .press_scale(0.96)
                .role("button")
                .label("Back")
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App| {
                    if s.back.is_empty() {
                        s.go_root(Route::Feed(FeedRoute::root(Tab::Home)));
                    } else {
                        s.go_back();
                    }
                })
                .child(icon(&ic::BACK, 18.0).color(t.text))
                .child(text("Back").font(ty::BODY_STRONG).color(t.text)),
        );
    col()
        .key("sidebar")
        .w(sz::SIDEBAR)
        .h_full()
        .px(10.0)
        .pb(10.0)
        .radius(sz::R_SIDEBAR)
        .fill(t.panel)
        .border(1.0, t.hairline)
        .motion(motion::GLIDE)
        .child(back)
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(16.0)
                .child(crate::ui::settings::sidebar_nav(app)),
        )
}

/// The app's destinations: Home, Music, Radio (Movies), the Library group, and the account
/// and settings at the foot, as a full panel or an icon rail.
fn destinations(app: &App, key: &str, compact: bool, forced: bool, width: f32) -> El {
    let t = &app.theme;
    // The panel over a narrow window repeats the rail's rows under its own keys.
    let pre = if key == "sidebar" { "" } else { "over-" };
    let selected = selected_id(app);
    let (main, library) = items(app);
    let active = app.downloads.active_count();

    let mut logo = row()
        .h(56.0)
        .px(if compact { 0.0 } else { 12.0 })
        .gap(10.0)
        .center_y()
        .window_drag()
        .child(logo(30.0));
    if compact {
        logo = logo.justify_center();
    } else {
        logo = logo
            .child(text("vidcue").font(ty::BRAND).color(t.text).grow(1.0))
            .child(toggle(app, pre, compact, forced));
    }

    let mut nav = col().gap(2.0).role("tablist").focus_group();
    if compact {
        nav = nav
            .child(toggle(app, pre, compact, forced))
            .child(el().h(1.0).mx(12.0).my(6.0).fill(t.hairline));
    }
    for item in &main {
        nav = nav.child(nav_row(app, pre, item, selected == item.id, compact, None));
    }
    let mut lib = col().gap(2.0).pt(if compact { 10.0 } else { 18.0 });
    if compact {
        lib = lib.child(el().h(1.0).mx(12.0).mb(10.0).fill(t.hairline));
    } else {
        lib = lib.child(
            text("Library")
                .font(ty::LABEL)
                .color(t.faint)
                .px(12.0)
                .pb(6.0),
        );
    }
    for item in &library {
        let badge = match item.id {
            "library-queue" if !app.player.queue.is_empty() => {
                Some(app.player.queue.len().to_string())
            }
            "downloads" if active > 0 => Some(active.to_string()),
            _ => None,
        };
        lib = lib.child(nav_row(app, pre, item, selected == item.id, compact, badge));
    }

    let foot = foot(app, pre, &selected, compact);

    col()
        .key(key)
        .w(width)
        .h_full()
        .px(10.0)
        .pb(10.0)
        .radius(sz::R_SIDEBAR)
        .fill(t.panel)
        .border(1.0, t.hairline)
        .motion(motion::GLIDE)
        .hover_group()
        .child(logo)
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(16.0)
                .child(col().w_full().pt(4.0).child(nav).child(lib)),
        )
        .child(foot)
}

/// The account and settings, at the foot of the panel.
fn foot(app: &App, pre: &str, selected: &str, compact: bool) -> El {
    let t = &app.theme;
    let account_on = selected == "account";
    let settings_on = selected == "settings";
    // One place for both identities: the Vidcue Sync account and the YouTube session.
    let sync_name = app
        .sync
        .signed_in()
        .then(|| {
            app.sync.status["username"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_owned()
        })
        .filter(|n| !n.is_empty());
    let youtube = app.account.connected;
    let signed_in = sync_name.is_some() || youtube;
    let label = match &sync_name {
        Some(n) => n.clone(),
        None if youtube => "YouTube".to_owned(),
        None => "Sign in".to_owned(),
    };
    let detail = match (sync_name.is_some(), youtube) {
        (true, true) => Some("Sync · YouTube"),
        (true, false) => Some("Vidcue Sync"),
        (false, true) => Some("Connected"),
        (false, false) => None,
    };
    let initial = sync_name
        .as_deref()
        .and_then(|n| n.chars().next())
        .map(|c| c.to_uppercase().to_string());
    let mut avatar = el()
        .size(28.0, 28.0)
        .radius(14.0)
        .center()
        .fill(if signed_in { t.accent } else { t.raised });
    avatar = match &initial {
        Some(c) => avatar.child(text(c.as_str()).font(ty::BODY_STRONG).color(t.on_accent)),
        None => {
            avatar.child(icon(&ic::USER, 15.0).color(if signed_in { t.on_accent } else { t.muted }))
        }
    };
    let label = label.as_str();
    let mut account = row()
        .key(format!("{pre}nav-account"))
        .h(44.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(if account_on {
            t.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(t.hover)
        .press_scale(0.97)
        .role("tab")
        .label(label)
        .checked(account_on)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App| s.go_root(Route::Account))
        .child(avatar);
    let settings = el()
        .key(format!("{pre}nav-settings"))
        .size(44.0, 44.0)
        .center()
        .radius(sz::R_MD)
        .fill(if settings_on {
            t.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(t.hover)
        .press_scale(0.94)
        .role("tab")
        .label("Settings")
        .help("Settings")
        .checked(settings_on)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App| s.go_root(Route::Account))
        .child(icon(&ic::SETTINGS, 20.0).color(if settings_on { t.text } else { t.muted }));
    if compact {
        account = account.w_full().justify_center().help(label);
        col().gap(2.0).items_center().child(account).child(settings)
    } else {
        let mut words = col().grow(1.0).shrink().gap(1.0).child(
            text(label)
                .font(if signed_in { ty::BODY_STRONG } else { ty::BODY })
                .color(if account_on || signed_in {
                    t.text
                } else {
                    t.muted
                })
                .truncate(),
        );
        if let Some(d) = detail {
            words = words.child(text(d).font(ty::SMALL).color(t.muted).truncate());
        }
        account = account
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .px(8.0)
            .h(if detail.is_some() { 48.0 } else { 44.0 })
            .child(words);
        row()
            .w_full()
            .gap(4.0)
            .center_y()
            .child(account)
            .child(settings)
    }
}
