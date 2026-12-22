//! Headless interaction tests: the real view, driven through Rune's `Runtime` with pointer and
//! key input, the app's own `poll` and `on_key`, and an isolated offline engine. No window, no
//! network, no user files.

use std::time::Duration;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::app::{self, App, FeedRoute, LibraryTab, Route, SettingsSection, Tab};
use crate::player::session::PlayerMenu;

const SIZE: (f32, f32) = (1440.0, 900.0);

fn runtime(scene: Option<&str>) -> Runtime<App> {
    let mut a = App::offline_for_tests();
    app::setup(&mut a, std::sync::Arc::new(|| {}));
    if let Some(name) = scene {
        let (_, f) = crate::scenes::SCENES
            .iter()
            .find(|(n, _)| *n == name)
            .expect("scene exists");
        f(&mut a);
    }
    let mut rt = Runtime::new(a, crate::ui::view, SIZE, Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.on_key = Some(crate::keys::on_key);
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

/// Runs frames until engine answers stop landing and springs come to rest.
fn settle(rt: &mut Runtime<App>) {
    for _ in 0..40 {
        rt.frame(1.0 / 30.0);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("no element keyed {key:?}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn click_where(rt: &mut Runtime<App>, what: &str, pick: impl Fn(&rune::ElementInfo) -> bool) {
    let e = rt
        .elements()
        .into_iter()
        .filter(|e| e.opacity > 0.01 && e.rect[2] > 0.0)
        .find(|e| pick(e))
        .unwrap_or_else(|| panic!("no element: {what}"));
    let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn press(rt: &mut Runtime<App>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    settle(rt);
}

fn text_present(rt: &Runtime<App>, s: &str) -> bool {
    rt.elements()
        .iter()
        .any(|e| e.text.as_deref() == Some(s) && e.opacity > 0.01)
}

#[test]
fn home_renders_title_chips_and_a_card_grid_without_a_featured_hero() {
    let rt = runtime(Some("home"));
    assert!(
        rt.find("hero").is_none(),
        "no featured recommendation above the feed"
    );
    assert!(text_present(&rt, "Home"));
    assert!(rt.find("chips").is_some(), "chips");
    let cards = rt
        .elements()
        .iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("card-") && k.matches('-').count() == 2)
        })
        .count();
    assert!(cards >= 3, "visible cards: {cards}");
    assert!(text_present(&rt, "Northern Lights Over Tromsø in 8K"));
}

#[test]
fn sidebar_navigates_and_back_returns() {
    let mut rt = runtime(Some("home"));
    click(&mut rt, "nav-music");
    assert!(matches!(&rt.state.route, Route::Feed(f) if f.tab == Tab::Music));
    click(&mut rt, "nav-library-queue");
    assert_eq!(rt.state.route, Route::Library(LibraryTab::Queue));
    click(&mut rt, "nav-back");
    assert!(
        matches!(&rt.state.route, Route::Feed(f) if f.tab == Tab::Music),
        "{:?}",
        rt.state.route
    );
    click(&mut rt, "nav-forward");
    assert_eq!(rt.state.route, Route::Library(LibraryTab::Queue));
}

#[test]
fn chips_swap_the_feed_in_place() {
    let mut rt = runtime(Some("home"));
    let depth = rt.state.back.len();
    click(&mut rt, "chip-Subscriptions");
    assert!(
        matches!(&rt.state.route, Route::Feed(f) if f.request == vidcue_core::BrowseRequest::Subscriptions)
    );
    assert_eq!(rt.state.back.len(), depth, "chips do not stack history");
}

#[test]
fn typing_a_search_opens_results_and_remembers_it() {
    let mut rt = runtime(Some("home"));
    click(&mut rt, "search");
    for c in "lofi beats".chars() {
        rt.key(KeyEvent {
            key: Key::Text(c.to_string()),
            mods: Mods::default(),
        });
    }
    settle(&mut rt);
    assert_eq!(rt.state.search.text, "lofi beats");
    press(&mut rt, Key::Enter);
    assert!(
        matches!(&rt.state.route, Route::Feed(f) if f.request == vidcue_core::BrowseRequest::Search("lofi beats".into())),
        "{:?}",
        rt.state.route
    );
    assert_eq!(
        rt.state.prefs.recent_media.first().map(String::as_str),
        Some("lofi beats")
    );
}

#[test]
fn a_pasted_watch_link_opens_the_player() {
    let mut rt = runtime(Some("home"));
    rt.update(|s, _| s.search_submit("https://youtu.be/dQw4w9WgXcQ"));
    settle(&mut rt);
    assert_eq!(rt.state.route, Route::Watch);
    let now = rt.state.player.now.as_ref().expect("now playing");
    assert_eq!(now.media.id, "dQw4w9WgXcQ");
    // Offline, the resolve fails and the stage says so instead of spinning.
    assert!(now.error.is_some() && !now.resolving, "{:?}", now.error);
}

#[test]
fn player_settings_menu_walks_into_speed_and_sets_it() {
    let mut rt = runtime(Some("watch"));
    rt.update(|s, _| s.player.snap.paused = true);
    settle(&mut rt);
    click(&mut rt, "ctl-settings");
    assert_eq!(rt.state.player.menu, Some(PlayerMenu::Settings));
    click(&mut rt, "vr-Speed");
    assert_eq!(rt.state.player.menu, Some(PlayerMenu::Speed));
    click_where(&mut rt, "1.5× item", |e| e.text.as_deref() == Some("1.5×"));
    assert_eq!(rt.state.player.speed, 1.5);
    assert_eq!(rt.state.player.menu, None);
    assert_eq!(rt.state.prefs.speed, 1.5);
}

#[test]
fn keyboard_shortcuts_drive_the_player() {
    let mut rt = runtime(Some("watch"));
    press(&mut rt, Key::Text("t".into()));
    assert!(rt.state.player.theater);
    press(&mut rt, Key::Text("c".into()));
    assert_eq!(
        rt.state.player.now.as_ref().unwrap().caption,
        Some(0),
        "captions on"
    );
    press(&mut rt, Key::Text("c".into()));
    assert_eq!(
        rt.state.player.now.as_ref().unwrap().caption,
        None,
        "captions off"
    );
    rt.update(|s, _| s.player.menu = Some(PlayerMenu::Quality));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.player.menu, None, "Escape closes the menu first");
    press(&mut rt, Key::Escape);
    assert_ne!(rt.state.route, Route::Watch, "then leaves the player");
}

#[test]
fn card_menu_saves_and_queues_through_the_engine() {
    let mut rt = runtime(Some("home"));
    let url = rt
        .state
        .feeds
        .get(&FeedRoute::root(Tab::Home))
        .unwrap()
        .items[1]
        .url
        .clone();
    let more = rt
        .elements()
        .into_iter()
        .find_map(|e| {
            e.key
                .filter(|k| k.starts_with("card-1-") && k.ends_with("-more"))
        })
        .expect("card menu button");
    click(&mut rt, &more);
    assert!(rt.state.menu.is_some(), "menu opened");
    click_where(&mut rt, "Save item", |e| {
        e.text.as_deref() == Some("Save") && e.path.contains("menu")
    });
    assert!(rt.state.saved_urls.contains(&url), "saved in the engine");
    assert!(
        rt.state.library.saved.iter().any(|m| m.url == url),
        "library refreshed from the engine"
    );
    click(&mut rt, &more);
    click_where(&mut rt, "Add to queue", |e| {
        e.text.as_deref() == Some("Add to queue") && e.path.contains("menu")
    });
    assert!(
        rt.state.player.queue.iter().any(|m| m.url == url),
        "queued: {:?}",
        rt.state.player.queue.len()
    );
}

#[test]
fn settings_switch_theme_and_persist_through_the_engine() {
    let mut rt = runtime(Some("home"));
    let home = rt.state.route.clone();
    click(&mut rt, "nav-settings");
    // Settings opens on its first page, Accounts.
    assert_eq!(rt.state.route, Route::Account);
    click(&mut rt, "st-nav-Appearance");
    assert_eq!(rt.state.route, Route::Settings(SettingsSection::Appearance));
    click(&mut rt, "st-theme-nord");
    assert_eq!(rt.state.config.theme, "nord");
    assert_eq!(
        rt.state.theme.palette.name,
        vidcue_core::theme::builtin("nord").unwrap().name
    );
    // The engine accepted it (a rejected save would have reverted the theme).
    let saved = rt
        .state
        .be
        .rt
        .block_on(
            rt.state
                .be
                .engine
                .request(serde_json::json!({"op":"settings"})),
        )
        .unwrap();
    assert_eq!(saved["theme"], "nord");
    click(&mut rt, "st-nav-Playback");
    assert_eq!(rt.state.route, Route::Settings(SettingsSection::Playback));
    // Moving between Settings pages adds no history: Back leaves Settings for where it was
    // opened from.
    rt.state.go_back();
    assert_eq!(rt.state.route, home);
}

#[test]
fn the_account_card_names_the_signed_in_identity_and_switching_offers_another_account() {
    let mut rt = runtime(Some("account-signed-in"));
    let identity = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("acct-identity"))
        .expect("identity row shown");
    assert!(
        identity
            .label
            .as_deref()
            .is_some_and(|l| l.contains("Alex Rivera")),
        "{:?}",
        identity.label
    );
    assert!(text_present(&rt, "@alexrivera"));
    // The ten numbered slots are not in the main view.
    assert!(rt.find("acct-slot-3").is_none());
    click(&mut rt, "acct-picker");
    assert!(rt.find("acct-current").is_some() && rt.find("acct-another").is_some());
    // Numbered slots live under Advanced sign-in.
    click(&mut rt, "acct-more");
    assert!(rt.find("acct-slot").is_some());
}

#[test]
fn onboarding_walks_every_step_and_finishes() {
    let mut rt = runtime(Some("onboarding"));
    for step in 1..crate::ui::onboarding::STEPS.len() {
        click(&mut rt, "ob-next");
        assert_eq!(rt.state.onboarding, Some(step));
    }
    click(&mut rt, "ob-finish");
    assert_eq!(rt.state.onboarding, None);
    assert_eq!(rt.state.prefs.onboarding_version, app::ONBOARDING_VERSION);
}

#[test]
fn downloads_pause_and_resume_jobs() {
    let mut rt = runtime(Some("downloads"));
    let first = rt.state.downloads.queue.jobs[0].id;
    click_where(&mut rt, "first Pause", |e| {
        e.label.as_deref() == Some("Pause")
    });
    assert_eq!(
        rt.state.downloads.queue.jobs[0].state,
        vidcue_core::JobState::Paused
    );
    let resume = rt
        .elements()
        .into_iter()
        .filter(|e| e.label.as_deref() == Some("Resume"))
        .count();
    assert!(resume >= 2, "paused jobs offer Resume");
    rt.update(|s, _| crate::downloads::resume_job(s, first));
    settle(&mut rt);
    assert_eq!(
        rt.state
            .downloads
            .queue
            .jobs
            .iter()
            .find(|j| j.id == first)
            .unwrap()
            .state,
        vidcue_core::JobState::Queued
    );
}

#[test]
fn music_styles_switch_from_the_stage() {
    let mut rt = runtime(Some("song"));
    for (label, style) in [
        ("Vinyl", "vinyl"),
        ("VU", "vu"),
        ("Orbit", "orbit"),
        ("Classic", "classic"),
    ] {
        // The styles live in the palette menu at Now Playing's top right.
        click(&mut rt, "np-style");
        let item = format!("{label} player");
        click_where(&mut rt, &item, |e| e.text.as_deref() == Some(item.as_str()));
        assert_eq!(rt.state.config.music_player_style, style);
        assert!(
            !text_present(&rt, &item),
            "the style menu closes after a pick"
        );
    }
}

#[test]
fn every_scene_renders_without_panicking_and_icon_buttons_are_named() {
    let mut unnamed: Vec<String> = Vec::new();
    for (name, _) in crate::scenes::SCENES {
        let rt = runtime(Some(name));
        unnamed.extend(
            rt.elements()
                .into_iter()
                .filter(|e| {
                    e.role == "button"
                        && e.label.as_deref().is_none_or(str::is_empty)
                        && e.text.as_deref().is_none_or(str::is_empty)
                        && e.opacity > 0.01
                })
                .map(|e| format!("{name}: {}", e.path)),
        );
    }
    unnamed.sort();
    unnamed.dedup();
    assert!(
        unnamed.is_empty(),
        "unnamed buttons:\n{}",
        unnamed.join("\n")
    );
}

#[test]
fn resolving_a_stream_shows_only_the_spinner() {
    for scene in ["watch", "song"] {
        let mut rt = runtime(Some(scene));
        rt.update(|s, _| s.player.now.as_mut().expect("scene plays").resolving = true);
        settle(&mut rt);
        assert!(
            rt.state.player.now.as_ref().is_some_and(|n| n.resolving),
            "{scene}"
        );
        assert!(
            !text_present(&rt, "Finding the best stream…"),
            "{scene}: no status text while resolving"
        );
    }
}

fn offered_release() -> vidcue_services::update::Release {
    vidcue_services::update::Release {
        tag: "desktop-9.0.0".into(),
        version: "9.0.0".into(),
        name: "Vidcue 9.0.0".into(),
        url: "https://example.invalid/r".into(),
        notes: vec!["Faster search".into()],
        assets: Vec::new(),
    }
}

#[test]
fn the_startup_offer_skips_closes_and_shows_install_progress() {
    use crate::updater::{Method, State};
    let mut rt = runtime(Some("home"));
    rt.update(|a, _| {
        a.update.state = State::Available(offered_release());
        a.update.prompt = true;
    });
    settle(&mut rt);
    assert!(text_present(&rt, "Vidcue 9.0.0"));
    // The offer is a popover beside the page, not a modal over it: no scrim, no dialog layer.
    assert!(rt.find("update-popover").is_some());
    assert!(rt.find("update-prompt").is_none());
    // This test build cannot replace itself, so the popover offers the release page.
    assert!(rt.find("update-now").is_none());
    assert!(text_present(&rt, "Open release page"));
    click(&mut rt, "update-skip");
    assert!(!rt.state.update.prompt);
    assert!(rt.find("update-card").is_none());
    assert_eq!(
        rt.state.prefs.skipped_update.as_deref(),
        Some("desktop-9.0.0")
    );

    // An installable copy offers "Update now"; "Later" closes without skipping.
    rt.update(|a, _| {
        a.update.method = Method::WindowsInstaller;
        a.update.prompt = true;
    });
    settle(&mut rt);
    assert!(rt.find("update-now").is_some());
    click(&mut rt, "update-later");
    assert!(!rt.state.update.prompt);

    // Progress and the finished state render in the dialog and in Settings → About.
    rt.update(|a, _| {
        a.update.method = Method::Source {
            launcher: "/nonexistent/vidcue".into(),
        };
        a.update.state = State::Installing(offered_release());
        a.update.prompt = true;
    });
    settle(&mut rt);
    assert!(rt.find("update-hide").is_some());
    assert!(
        rt.find("update-prompt").is_none(),
        "a running download never dims the page"
    );
    // Restarting into the installed build is the one decision, so it is a dialog.
    rt.update(|a, _| {
        a.update.state = State::Installed(offered_release());
        a.update.prompt = true;
    });
    settle(&mut rt);
    assert!(rt.find("update-prompt").is_some());
    assert!(rt.find("update-restart").is_some());
    click(&mut rt, "update-later");
    assert!(!rt.state.update.prompt);
    rt.update(|a, _| a.go_root(Route::Settings(SettingsSection::About)));
    settle(&mut rt);
    assert!(rt.find("update-restart").is_some());
}

#[test]
fn now_playing_panel_collapses_and_the_chevron_closes_the_player() {
    let mut rt = runtime(Some("song"));
    assert!(
        rt.find("np-panel").is_some(),
        "Up next shows beside the song"
    );
    // One control shows and hides the panel: the labelled "Up next" by the transport.
    assert!(
        rt.find("np-side-toggle").is_none(),
        "no second panel toggle"
    );
    let toggle = rt.find("np-up-next").expect("the panel toggle");
    click(&mut rt, "np-up-next");
    assert!(rt.state.player.side_hidden);
    assert!(rt.find("np-panel").is_none(), "the panel folds away");
    let moved = rt.find("np-up-next").expect("the toggle stays");
    assert_eq!(
        moved.1, toggle.1,
        "the toggle keeps its height when the panel hides"
    );
    click(&mut rt, "np-up-next");
    assert!(
        !rt.state.player.side_hidden,
        "the same toggle brings it back"
    );
    click(&mut rt, "np-close");
    assert_ne!(rt.state.route, crate::app::Route::Watch);
}

#[test]
fn video_up_next_column_collapses_to_give_the_video_the_width() {
    let mut rt = runtime(Some("watch"));
    let narrow_stage = rect_of(&rt, "stage");
    // The column is on screen, so the actions row doesn't repeat it with an Up next control.
    assert!(rt.find("watch-up-next").is_none());
    click(&mut rt, "np-hide");
    assert!(rt.state.player.side_hidden);
    assert!(rt.find("np-panel").is_none());
    // No lone icon left in an empty column: the video recentres across the whole width and
    // the labelled "Up next" control stays in the actions row.
    assert!(rt.find("watch-side").is_none());
    let wide_stage = rect_of(&rt, "stage");
    assert!(
        wide_stage[2] > narrow_stage[2],
        "the video takes the freed width"
    );
    let page = rect_of(&rt, "watch-page");
    let mid = wide_stage[0] + wide_stage[2] / 2.0;
    assert!(
        (mid - (page[0] + page[2] / 2.0)).abs() < 2.0,
        "the video recentres across the page"
    );
    // With the column hidden, the labelled control joins the actions row and brings it back.
    click(&mut rt, "watch-up-next");
    assert!(
        !rt.state.player.side_hidden,
        "the same control brings it back"
    );
    assert!(rt.find("np-panel").is_some());
}

#[test]
fn theatre_mode_keeps_the_title_in_view_and_opens_up_next_as_a_sheet() {
    let mut rt = runtime(Some("watch"));
    rt.update(|s, _| s.player.theater = true);
    settle(&mut rt);
    // Theatre is its own layout: a black band across the whole page holds the video.
    let band = rect_of(&rt, "watch-band");
    let page = rect_of(&rt, "watch-page");
    assert_eq!(band[2], page[2], "the band spans the content width");
    for key in ["watch-follow", "watch-up-next"] {
        let r = rect_of(&rt, key);
        assert!(r[1] + r[3] <= SIZE.1, "{key} stays in the first view");
    }
    click(&mut rt, "watch-up-next");
    assert!(rt.state.player.side_drawer, "it opens the sheet");
    assert!(rt.find("watch-sheet").is_some());
    click(&mut rt, "np-sheet-close");
    assert!(!rt.state.player.side_drawer);
    assert!(rt.find("watch-sheet").is_none());
}

#[test]
fn queue_shows_a_deliberate_repeat_of_the_playing_item() {
    let mut rt = runtime(Some("song-queue"));
    let now = rt.state.player.now.clone().unwrap();
    // While the playing item has not committed, its own queue entry stays hidden.
    rt.update(|s, _| {
        if let Some(n) = &mut s.player.now {
            n.committed = false;
        }
        s.player.queue.insert(0, now.media.clone());
    });
    settle(&mut rt);
    assert!(
        !rt.state
            .player
            .visible_queue()
            .iter()
            .any(|(_, m)| m.url == now.media.url),
        "the pending entry is the playing item itself"
    );
    // Once it plays, adding it again is a deliberate repeat and is listed.
    rt.update(|s, _| {
        s.player.queue.remove(0);
        if let Some(n) = &mut s.player.now {
            n.committed = true;
        }
        s.player.queue.push(now.media.clone());
    });
    settle(&mut rt);
    let shown = rt.state.player.visible_queue();
    assert_eq!(
        shown.last().map(|(_, m)| m.url.as_str()),
        Some(now.media.url.as_str())
    );
    let (index, _) = shown.last().copied().unwrap();
    assert!(rt.find(&format!("q-{index}")).is_some(), "Up next lists it");
}

#[test]
fn a_repeated_queue_entry_is_its_own_row_not_the_playing_one() {
    let mut rt = runtime(Some("song-queue"));
    let now = rt.state.player.now.clone().unwrap();
    // Put the scene's queue into the engine, then queue the playing song twice more: once it
    // plays, each copy is a separate entry.
    rt.update(|s, _| {
        if let Some(n) = &mut s.player.now {
            n.committed = true;
        }
    });
    let items = std::mem::take(&mut rt.state.player.queue);
    for m in items.iter().chain([&now.media, &now.media]) {
        rt.state.enqueue(m);
        settle(&mut rt);
    }
    let len = rt.state.player.queue.len();
    let (a, b) = (len - 2, len - 1);
    for i in [a, b] {
        assert!(
            rt.find(&format!("q-{i}")).is_some(),
            "entry {i} has its own row"
        );
        assert!(
            rt.find(&format!("q-{i}-grip")).is_some(),
            "and its own handle"
        );
    }
    // Neither copy is styled as playing just because it shares the playing song's link.
    let accent = rt.state.theme.accent;
    let playing_titles = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.text.as_deref() == Some(now.media.title.as_str()) && e.text_color == Some(accent)
        })
        .count();
    assert_eq!(
        playing_titles, 0,
        "repeats aren't marked as the playing entry"
    );
    // Each copy's menu addresses that entry: removing the last leaves the other.
    click(&mut rt, &format!("q-{b}-more"));
    click_where(&mut rt, "Remove from queue", |e| {
        e.text.as_deref() == Some("Remove from queue")
    });
    assert_eq!(rt.state.player.queue.len(), len - 1);
    assert_eq!(
        rt.state.player.queue[a].url, now.media.url,
        "the other copy stays"
    );
}

#[test]
fn a_failed_song_offers_try_again_in_the_capsule_and_the_compact_player() {
    // The offline test engine can't resolve, so a retry fails again with its own message:
    // that new message is the evidence the retry ran, in place, without leaving the page.
    let failed = |rt: &Runtime<App>| rt.state.player.now.as_ref().and_then(|n| n.error.clone());
    let mut rt = runtime(Some("dock-error"));
    let route = rt.state.route.clone();
    assert!(
        rt.find("dock-error").is_some(),
        "the capsule says it failed"
    );
    let before = failed(&rt);
    click(&mut rt, "dock-retry");
    assert_ne!(failed(&rt), before, "Try again retried the song");
    assert_eq!(
        rt.state.route, route,
        "and left the page being browsed alone"
    );

    let mut a = App::offline_for_tests();
    app::setup(&mut a, std::sync::Arc::new(|| {}));
    let (_, f) = crate::scenes::SCENES
        .iter()
        .find(|(n, _)| *n == "song-sheet-error")
        .expect("scene exists");
    f(&mut a);
    let mut rt = Runtime::new(a, crate::ui::view, (900.0, 700.0), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.frame(0.0);
    settle(&mut rt);
    assert!(rt.find("np-sheet").is_some(), "the Up next sheet is open");
    assert!(
        rt.find("mini-error").is_some(),
        "the compact player says it failed"
    );
    let before = failed(&rt);
    click(&mut rt, "mini-retry");
    assert_ne!(failed(&rt), before, "Try again retried the song");
    assert!(rt.find("np-sheet").is_some(), "the sheet stays open");
}

/// The rect of the visible element keyed `key`.
fn rect_of(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("no element keyed {key:?}"))
        .rect
}

#[test]
fn now_playing_controls_stay_put_across_styles_and_the_panel() {
    let mut rt = runtime(Some("song"));
    let anchors = ["music-play", "music-seek", "music-info", "watch-save"];
    let first: Vec<[f32; 4]> = anchors.iter().map(|k| rect_of(&rt, k)).collect();
    for style in ["vinyl", "vu", "orbit", "classic"] {
        rt.state.config.music_player_style = style.into();
        settle(&mut rt);
        for (k, r) in anchors.iter().zip(&first) {
            assert_eq!(&rect_of(&rt, k), r, "{k} moved in the {style} style");
        }
    }
    // One fixed split: Lyrics use the same panel as Up next, so switching tabs moves nothing.
    let panel = rect_of(&rt, "np-panel");
    click(&mut rt, "np-tab-Lyrics");
    assert!(rt.state.prefs.show_lyrics);
    for (k, r) in anchors.iter().zip(&first) {
        assert_eq!(&rect_of(&rt, k), r, "{k} moved when Lyrics opened");
    }
    assert_eq!(
        rect_of(&rt, "np-panel"),
        panel,
        "Lyrics share Up next's panel"
    );
    // Hiding the panel recentres the block sideways but never resizes or lifts it.
    click(&mut rt, "np-up-next");
    let play = rect_of(&rt, "music-play");
    assert_eq!(play[1], first[0][1], "the transport keeps its height");
    assert_eq!(play[2], first[0][2]);
}

#[test]
fn up_next_queue_rows_reorder_and_remove_with_undo() {
    let mut rt = runtime(Some("song-queue"));
    let urls = |rt: &Runtime<App>| -> Vec<String> {
        rt.state
            .player
            .queue
            .iter()
            .map(|m| m.url.clone())
            .collect()
    };
    // Put the scene's queue into the engine so its refreshes keep it.
    let items = std::mem::take(&mut rt.state.player.queue);
    for m in &items {
        rt.state.enqueue(m);
        settle(&mut rt);
    }
    let before = urls(&rt);
    assert_eq!(before.len(), 3, "the engine holds the queue");
    assert!(
        rt.find("q-1-up").is_none(),
        "no ▲▼ chevrons: drag or the menu"
    );
    assert!(
        rt.find("q-1-grip").is_some(),
        "queued rows have a drag handle"
    );
    click(&mut rt, "q-1-more");
    click_where(&mut rt, "Move up", |e| e.text.as_deref() == Some("Move up"));
    assert_eq!(
        urls(&rt),
        vec![before[1].clone(), before[0].clone(), before[2].clone()],
        "the row's menu reorders the queue"
    );
    click(&mut rt, "q-2-more");
    click_where(&mut rt, "Remove from queue", |e| {
        e.text.as_deref() == Some("Remove from queue")
    });
    assert_eq!(rt.state.player.queue.len(), 2, "Remove drops the row");
    assert!(text_present(&rt, "Undo"), "removal offers Undo");
    click_where(&mut rt, "Undo", |e| e.text.as_deref() == Some("Undo"));
    assert_eq!(rt.state.player.queue.len(), 3, "Undo puts it back");
    assert_eq!(rt.state.player.queue[2].url, before[2]);
}

#[test]
fn settings_owns_the_sidebar_a_narrow_rail_opens_over_the_page_and_saved_filters_itself() {
    // Settings puts its own list in the sidebar, with Back at the top: one column of
    // navigation, never the app's rail beside a second list, and no catalog search field.
    let rt = runtime(Some("settings"));
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    assert!(keys.iter().any(|k| k == "st-nav"), "Settings' list");
    assert!(keys.iter().any(|k| k == "st-back"), "Back at its top");
    assert!(
        !keys.iter().any(|k| k == "nav-home"),
        "no app destinations beside it"
    );
    assert!(
        !keys.iter().any(|k| k == "search-field"),
        "no catalog search"
    );

    // A narrow window keeps the icon rail; its toggle opens the full panel over the page,
    // which stays exactly where it was, and the scrim closes it.
    let mut a = App::offline_for_tests();
    app::setup(&mut a, std::sync::Arc::new(|| {}));
    let (_, f) = crate::scenes::SCENES
        .iter()
        .find(|(n, _)| *n == "home")
        .expect("scene exists");
    f(&mut a);
    let mut rt = Runtime::new(a, crate::ui::view, (1000.0, 760.0), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.frame(0.0);
    settle(&mut rt);
    let main = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("main"))
            .expect("main")
            .rect
    };
    let before = main(&rt);
    click(&mut rt, "nav-toggle");
    assert!(rt.state.sidebar_open, "the rail's toggle opens the panel");
    assert!(rt.find("sidebar-overlay").is_some(), "over the page");
    assert!(rt.find("over-nav-home").is_some(), "with labelled rows");
    assert_eq!(main(&rt), before, "the page never shifts");
    click(&mut rt, "sidebar-scrim");
    assert!(!rt.state.sidebar_open, "the scrim closes it");
    assert!(rt.find("sidebar-overlay").is_none());

    // Saved keeps the top bar a catalog search and filters itself with its own field, beside
    // the heading: two jobs, two fields, never one field changing behaviour by page.
    let mut rt = runtime(Some("library-saved"));
    assert!(matches!(
        rt.state.search_scope(),
        crate::app::SearchScope::Catalog(_)
    ));
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    assert!(keys.iter().any(|k| k == "search-field"), "catalog search");
    assert!(keys.iter().any(|k| k == "search-scope"));
    assert!(keys.iter().any(|k| k == "page-filter-field"), "page filter");
    assert!(!keys.iter().any(|k| k == "search-page"), "no page scope");
    let shown = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.key)
            .filter(|k| k.starts_with("saved-"))
            .count()
    };
    let all = shown(&rt);
    rt.update(|s, _| s.set_page_filter("midnight"));
    settle(&mut rt);
    assert!(shown(&rt) < all, "the filter narrows the page");
    assert!(
        rt.state.search.text.is_empty(),
        "filtering never touches the catalog search"
    );
}

#[test]
fn back_and_forward_restore_each_search_query_and_pages_filter_themselves() {
    let mut rt = runtime(Some("home"));
    rt.state.search_submit("lofi beats");
    settle(&mut rt);
    rt.state.search_submit("modular synth");
    settle(&mut rt);
    assert_eq!(rt.state.search.text, "modular synth");

    click(&mut rt, "nav-back");
    assert_eq!(
        rt.state.search.text, "lofi beats",
        "Back shows the query of the results it returns to"
    );
    click(&mut rt, "nav-forward");
    assert_eq!(rt.state.search.text, "modular synth");
    // The field's scope chip reruns the words on screen in the picked catalog.
    rt.update(|s, tx| {
        s.run_menu(
            crate::app::MenuAction::SearchScope(crate::app::SearchScope::Catalog(Tab::Music)),
            tx,
        )
    });
    settle(&mut rt);
    match &rt.state.route {
        Route::Feed(f) => {
            assert_eq!(f.tab, Tab::Music, "the results move to Music");
            assert_eq!(
                crate::ui::search_view::query_of(f).as_deref(),
                Some("modular synth"),
                "with the same words"
            );
        }
        r => panic!("not a results page: {r:?}"),
    }
    assert_eq!(rt.state.search.text, "modular synth", "still in the field");
    // Edited words win: the chip reruns what the field shows now, not the first query.
    rt.update(|s, _| s.search.replace_text("synth pads"));
    rt.update(|s, tx| {
        s.run_menu(
            crate::app::MenuAction::SearchScope(crate::app::SearchScope::Catalog(Tab::Radio)),
            tx,
        )
    });
    settle(&mut rt);
    match &rt.state.route {
        Route::Feed(f) => {
            assert_eq!(f.tab, Tab::Radio, "the results move to Radio");
            assert_eq!(
                crate::ui::search_view::query_of(f).as_deref(),
                Some("synth pads"),
                "with the edited words, not the submitted ones"
            );
        }
        r => panic!("not a results page: {r:?}"),
    }
    // Back restores the words and the scope chip together.
    click(&mut rt, "nav-back");
    assert_eq!(rt.state.search.text, "modular synth");
    assert_eq!(
        rt.state.search_scope(),
        crate::app::SearchScope::Catalog(Tab::Music),
        "the chip comes back with the query"
    );
    click(&mut rt, "nav-back");
    assert_eq!(
        rt.state.search_scope(),
        crate::app::SearchScope::Catalog(Tab::Home)
    );
    click(&mut rt, "nav-back");
    click(&mut rt, "nav-back");
    assert_eq!(rt.state.search.text, "", "Home itself has no query");

    // Movies follows the same model: its results are a page, the field shows their words,
    // and Back brings both the words and the Movies scope back.
    let mut rt = runtime(Some("movies"));
    assert_eq!(rt.state.search_scope(), crate::app::SearchScope::Movies);
    rt.state.search_submit("night");
    settle(&mut rt);
    assert_eq!(rt.state.route, Route::MovieSearch("night".into()));
    assert_eq!(
        rt.state.search.text, "night",
        "the field shows the movie query"
    );
    rt.update(|s, _| s.search.replace_text("heat"));
    rt.update(|s, tx| {
        s.run_menu(
            crate::app::MenuAction::SearchScope(crate::app::SearchScope::Catalog(Tab::Home)),
            tx,
        )
    });
    settle(&mut rt);
    assert!(
        matches!(&rt.state.route, Route::Feed(f)
            if crate::ui::search_view::query_of(f).as_deref() == Some("heat")),
        "the edited words move to Videos"
    );
    click(&mut rt, "nav-back");
    assert_eq!(rt.state.route, Route::MovieSearch("night".into()));
    assert_eq!(rt.state.search.text, "night");
    assert_eq!(rt.state.search_scope(), crate::app::SearchScope::Movies);
    click(&mut rt, "nav-back");
    assert_eq!(rt.state.route, Route::Movies);
    assert_eq!(rt.state.search.text, "", "browsing Movies has no query");
    assert!(
        !crate::movies::search_active(&rt.state),
        "nor stale results"
    );
    let rt = runtime(Some("movies-search"));
    assert_eq!(
        rt.state.search.text, "night",
        "the movies-search scene fills the field"
    );

    // Library pages filter with their own field; the top bar stays a catalog search, and a
    // filter stays with its page.
    let mut rt = runtime(Some("library-queue-list"));
    assert_eq!(rt.state.route, Route::Library(LibraryTab::Queue));
    assert!(matches!(
        rt.state.search_scope(),
        crate::app::SearchScope::Catalog(_)
    ));
    assert!(rt.find("page-filter-field").is_some());
    assert!(rt.find("search-field").is_some());
    rt.state.set_page_filter("Northern");
    assert!(rt.state.page_match(["Northern Lights"]));
    assert!(!rt.state.page_match(["Paper Planes"]));
    rt.state.go_root(Route::Downloads);
    settle(&mut rt);
    assert_eq!(rt.state.page_filter, "", "a new page starts unfiltered");

    // Accounts is the first Settings page: its filter finds settings, like the rest.
    rt.state.go_root(Route::Account);
    settle(&mut rt);
    assert!(matches!(
        rt.state.search_scope(),
        crate::app::SearchScope::Catalog(_)
    ));
    assert!(
        rt.find("st-nav-accounts").is_some(),
        "the settings list is beside it"
    );
    rt.update(|s, _| s.set_page_filter("google"));
    settle(&mut rt);
    assert!(
        rt.find("st-hit-accounts").is_some(),
        "a search finds Accounts"
    );
}

#[test]
fn following_is_its_own_library_page_and_history_groups_by_day() {
    let rt = runtime(Some("library-playlists"));
    assert!(
        rt.find("nav-library-following").is_some(),
        "Following has its own sidebar entry"
    );
    assert!(
        rt.find("following-grid").is_none(),
        "Playlists no longer holds the channels"
    );
    let rt = runtime(Some("library-following"));
    assert_eq!(rt.state.route, Route::Library(LibraryTab::Following));
    assert!(
        rt.find("following-grid").is_some(),
        "Following lists the channels"
    );

    let rt = runtime(Some("library-history"));
    for day in ["Today", "Yesterday", "This week", "Earlier"] {
        assert!(text_present(&rt, day), "history groups under {day}");
    }
}

#[test]
fn home_continue_watching_shows_progress_skips_finished_and_dedupes_the_feed() {
    let mut rt = runtime(Some("home"));
    assert!(rt.find("continue-watching").is_some(), "resume row");
    assert!(text_present(&rt, "Continue watching"));
    assert!(
        text_present(&rt, "Recommended"),
        "the feed has its own heading"
    );
    let resume_cards = |rt: &Runtime<App>| {
        rt.elements()
            .iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("resume-") && k.matches('-').count() == 2)
            })
            .count()
    };
    // Six watched, one finished: five unfinished.
    assert_eq!(resume_cards(&rt), 5);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.ends_with("min left"))),
        "time left under each card"
    );
    // The feed doesn't offer the same videos again.
    let feed_titles: Vec<String> = rt
        .elements()
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("card-")))
        .filter_map(|e| e.label.clone())
        .collect();
    assert!(
        !feed_titles
            .iter()
            .any(|t| t == "Restoring a 1972 Porsche 911"),
        "{feed_titles:?}"
    );
    // × drops a video from the row.
    let remove = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("resume-0-") && k.ends_with("-remove"))
        })
        .expect("remove button");
    let (x, y) = (
        remove.rect[0] + remove.rect[2] / 2.0,
        remove.rect[1] + remove.rect[3] / 2.0,
    );
    rt.pointer_move(x, y);
    settle(&mut rt);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(resume_cards(&rt), 4);
}

#[test]
fn the_capsule_queue_button_opens_up_next_and_up_next_shows_each_item_once() {
    // The capsule carries prev/play/next only (shuffle and repeat live in Now Playing) and a
    // queue button that opens a quick Up next popover over the page, not Now Playing.
    let mut rt = runtime(Some("dock"));
    assert!(rt.find("dock-shuffle").is_none() && rt.find("dock-repeat").is_none());
    let route = rt.state.route.clone();
    click(&mut rt, "dock-queue");
    assert_eq!(rt.state.route, route, "browsing stays where it was");
    assert!(rt.find("quick-queue").is_some(), "the popover opens");
    assert!(
        rt.find("np-now-row").is_some(),
        "the playing item is pinned on top"
    );
    assert!(
        rt.find("q-0-grip").is_some(),
        "queued rows reorder in place"
    );
    assert!(rt.find("qq-full").is_some(), "one way on to the full queue");
    // The overflow no longer repeats the queue page.
    press(&mut rt, Key::Escape);
    assert!(rt.find("quick-queue").is_none(), "Escape closes it");
    click(&mut rt, "dock-more");
    assert!(rt.find("dock-more-queue").is_none());
    press(&mut rt, Key::Escape);
    click(&mut rt, "dock-queue");
    click(&mut rt, "qq-full");
    assert_eq!(
        rt.state.route,
        crate::app::Route::Library(crate::app::LibraryTab::Queue)
    );
    assert!(rt.find("quick-queue").is_none());

    // Queued songs taken from later in the list show under "Next in queue" only.
    let rt = runtime(Some("song-queue"));
    let queued: Vec<String> = rt
        .state
        .player
        .queue
        .iter()
        .map(|m| m.title.clone())
        .collect();
    assert_eq!(queued.len(), 3);
    let now = rt.state.player.now.as_ref().unwrap().media.title.clone();
    let count = |s: &str| {
        rt.elements()
            .iter()
            .filter(|e| e.text.as_deref() == Some(s) && e.opacity > 0.01)
            .count()
    };
    for title in &queued {
        assert_eq!(count(title), 1, "{title} shows once");
    }
    assert_eq!(
        count(&now),
        1,
        "the playing song shows once, under the cover: not in Up next's list, and no pinned \
         row repeats the hero beside it"
    );
    assert!(rt.find("np-now-row").is_none());
    assert!(text_present(&rt, "Next from Night Drive"));
}

#[test]
fn artist_jump_chips_bring_their_section_up() {
    let mut rt = runtime(Some("artist"));
    for k in [
        "artist-portrait",
        "artist-jump-songs",
        "artist-jump-albums",
        "artist-jump-singles",
    ] {
        assert!(rt.find(k).is_some(), "{k} shows in the artist header");
    }
    let hero = rect_of(&rt, "artist-hero");
    assert!(hero[3] <= 320.0, "the artist header stays short: {hero:?}");
    click(&mut rt, "artist-jump-singles");
    let head = rect_of(&rt, "shelf-head-Singles");
    assert!(
        head[1] >= 0.0 && head[1] + head[3] <= SIZE.1,
        "Singles heading is on screen after its chip: {head:?}"
    );
}

#[test]
fn the_sung_line_rests_at_forty_percent_of_the_lyrics_viewport() {
    let rt = runtime(Some("song-lyrics"));
    let a = rt
        .state
        .player
        .lyrics
        .active
        .expect("the scene has a sung line");
    let vp = rect_of(&rt, "lyrics-scroll");
    let line = rect_of(&rt, &format!("lyric-{a}"));
    let at = (line[1] + line[3] / 2.0 - vp[1]) / vp[3];
    assert!(
        (at - crate::ui::lyrics_panel::ACTIVE_AT).abs() < 0.06,
        "sung line at {at:.2} of the viewport {vp:?}, line {line:?}"
    );
}

#[test]
fn a_feed_footer_shows_exactly_one_paging_state_through_every_change() {
    use crate::feed::Footer;
    let mut rt = runtime(Some("radio"));
    // Footer states drawn this frame (not still fading out from the last one).
    let shown = |rt: &Runtime<App>| -> Vec<String> {
        rt.elements()
            .iter()
            .filter(|e| e.opacity > 0.01)
            .filter_map(|e| e.key.clone())
            .filter(|k| k.starts_with("feed-footer-") && k != "feed-footer-slot")
            .collect()
    };
    // A fixed catalog (the station list) simply ends: no "caught up" line under it.
    assert_eq!(
        shown(&rt),
        vec!["feed-footer-Hidden".to_owned()],
        "a fixed catalog ends quietly"
    );
    // The same stations as a genre feed, which pages: its end says so.
    let tag = FeedRoute {
        tab: Tab::Radio,
        request: vidcue_core::BrowseRequest::RadioTag("jazz".into()),
        title: "Jazz".into(),
    };
    let key = tag.key();
    rt.update(|s, _| {
        let page = s
            .feeds
            .pages
            .remove(&FeedRoute::root(Tab::Radio).key())
            .expect("radio page");
        s.feeds.pages.insert(tag.key(), page);
        s.route = Route::Feed(tag.clone());
    });
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(shown(&rt), vec!["feed-footer-CaughtUp".to_owned()]);
    let steps: [(&str, fn(&mut crate::feed::FeedState)); 4] = [
        ("LoadingMore", |p| p.loading_more = true),
        ("Failed", |p| {
            p.loading_more = false;
            p.continuation = Some("next".into());
            p.more_error = Some("offline".into());
        }),
        ("More", |p| p.more_error = None),
        ("CaughtUp", |p| {
            p.continuation = None;
            p.loading_more = false;
        }),
    ];
    for (want, change) in steps {
        rt.update(|s, _| change(s.feeds.pages.get_mut(&key).expect("radio page")));
        // Check every frame of the change, not only after it settles: the outgoing state
        // must never be drawn on top of the incoming one.
        for _ in 0..8 {
            rt.frame(1.0 / 60.0);
            let now = shown(&rt);
            assert_eq!(now.len(), 1, "one footer state at a time, got {now:?}");
        }
        // "More" pages on its own as soon as it is in view, so it moves on by itself.
        if want != "More" {
            assert_eq!(shown(&rt), vec![format!("feed-footer-{want}")]);
            let expect = match want {
                "LoadingMore" => Footer::LoadingMore,
                "Failed" => Footer::Failed,
                _ => Footer::CaughtUp,
            };
            assert_eq!(rt.state.feeds.pages[&key].footer(), expect);
        }
    }
}

#[test]
fn movies_follow_the_catalog_template_and_tmdb_id_lives_in_the_overflow() {
    // Browsing opens on the backdrop hero, with no page title or inline TMDB form.
    let mut rt = runtime(Some("movies"));
    assert!(rt.find("movies-hero").is_some(), "the hero leads the page");
    assert!(
        rt.find("mv-id-toggle").is_none() && rt.find("mv-id-panel").is_none(),
        "no TMDB ID control in the main flow"
    );
    assert!(
        rt.find("movies-hero-poster").is_none(),
        "the hero doesn't repeat the poster"
    );
    // "…" offers "Open by TMDB ID…", which opens a dialog that closes again.
    click(&mut rt, "mv-more");
    assert!(rt.state.menu.is_some(), "the overflow menu opens");
    click(&mut rt, "menu-0");
    assert!(rt.state.movies.id_open, "the TMDB ID dialog opens");
    assert!(rt.find("mv-id-panel").is_some());
    click(&mut rt, "mv-id-close");
    assert!(!rt.state.movies.id_open, "and closes");

    // Results: the query is the page title, type chips filter in place, and there is no
    // page-level "back to browsing" (Back and the sidebar leave).
    let mut rt = runtime(Some("movies-search"));
    assert!(text_present(&rt, "night"), "the query titles the page");
    assert!(rt.find("mv-search-clear").is_none());
    assert!(rt.find("mv-search-filters").is_some());
    let all = rt.state.movies.results.len();
    let films = rt.state.movies.results.iter().filter(|t| !t.tv).count();
    click(&mut rt, "mv-filter-Films");
    assert_eq!(rt.state.movies.kind, 1);
    let cards = rt
        .elements()
        .iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("mv-results-") && !k.ends_with("-art"))
                && e.opacity > 0.01
                && !e.exiting
        })
        .count();
    assert_eq!(cards, films, "Films shows only films ({films} of {all})");
    click(&mut rt, "mv-filter-Series");
    if films == all {
        assert!(
            text_present(&rt, "No series found for “night”."),
            "an empty filter says so"
        );
    }
}

#[test]
fn queue_clear_says_its_scope_first_and_the_page_shows_autoplay_and_what_plays_next() {
    let mut rt = runtime(Some("library-queue-list"));
    assert!(
        rt.find("queue-autoplay").is_some(),
        "the Queue page has its Autoplay switch"
    );
    assert!(
        rt.find("queue-plays-next").is_some(),
        "a section is marked as playing next"
    );
    let n = rt.state.player.queue.len();
    assert!(n > 0);
    click(&mut rt, "queue-clear");
    assert!(rt.find("queue-clear-confirm").is_some(), "Clear asks first");
    assert!(
        text_present(&rt, &format!("Clear all {n} queued items?")),
        "the confirmation names how many go"
    );
    assert_eq!(
        rt.state.player.queue.len(),
        n,
        "nothing cleared before confirming"
    );
    click(&mut rt, "queue-clear-cancel");
    assert!(rt.find("queue-clear-confirm").is_none());
    click(&mut rt, "queue-clear");
    click(&mut rt, "queue-clear-go");
    assert!(
        rt.state.player.queue.is_empty(),
        "confirming clears the queue"
    );
}

#[cfg(unix)]
#[test]
fn desktop_autoplay_advances_after_video_and_song_end() {
    use crate::backend::op;
    use crate::player::{mpv::Mpv, session};
    use serde_json::json;
    use vidcue_core::{Media, MediaKind};

    let fixtures = tempfile::tempdir().unwrap();
    let video_path = fixtures.path().join("video.mkv");
    let song_path = fixtures.path().join("song.wav");
    let next_path = fixtures.path().join("next.wav");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64:rate=10:duration=0.8"
            ])
            .args(["-c:v", "mpeg4"])
            .arg(&video_path)
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.8"])
            .arg(&song_path)
            .status()
            .unwrap()
            .success()
    );
    std::fs::copy(&song_path, &next_path).unwrap();
    let media = |path: &std::path::Path, title: &str, kind| Media {
        url: path.to_str().unwrap().into(),
        title: title.into(),
        kind,
        ..Default::default()
    };
    let video = media(&video_path, "Video", MediaKind::Video);
    let song = media(&song_path, "Queued song", MediaKind::Song);
    let next = media(&next_path, "Next from the list", MediaKind::Song);
    let mut rt = runtime(None);
    assert!(rt.state.config.autoplay_related);
    let mpv = Mpv::new(rt.state.player.surface.clone()).unwrap();
    assert!(mpv.set("ao", "null"));
    rt.state.player.mpv = Some(mpv);
    let be = &rt.state.be;
    be.rt
        .block_on(be.engine.request(op("enqueue", json!({ "media": song }))))
        .unwrap();
    session::play(
        &mut rt.state,
        video.clone(),
        session::PlayOptions {
            context: session::Context::List(vec![video.clone(), next.clone()]),
            background: true,
            ..Default::default()
        },
    );
    for expected in [&video, &song, &next] {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            rt.frame(1.0 / 60.0);
            let now = rt.state.player.now.as_ref().unwrap();
            if now.media.url == expected.url && now.committed {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "expected {} to start, still on {}: {:?}",
                expected.title,
                now.media.title,
                rt.state.player.snap,
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn downloads_split_attention_from_progress_and_offer_a_missing_file_its_own_actions() {
    let mut rt = runtime(Some("downloads"));
    for key in ["dl-attention", "dl-active", "dl-done"] {
        assert!(rt.find(key).is_some(), "section {key} shows");
    }
    assert!(text_present(&rt, "File missing"));
    let lost = rt
        .state
        .downloads
        .queue
        .jobs
        .iter()
        .find(|j| j.state == vidcue_core::JobState::Done && !j.outputs.iter().any(|p| p.is_file()))
        .expect("the fixture has a finished job whose file is gone")
        .id;
    assert!(
        rt.find(&format!("dl-play-{lost}")).is_none(),
        "no Play for a missing file"
    );
    click(&mut rt, &format!("dl-redownload-{lost}"));
    let j = rt
        .state
        .downloads
        .queue
        .jobs
        .iter()
        .find(|j| j.id == lost)
        .unwrap();
    assert_eq!(
        j.state,
        vidcue_core::JobState::Queued,
        "Redownload queues it again"
    );
    assert!(j.outputs.is_empty());
}

/// A scene's runtime at a chosen window size.
fn runtime_sized(scene: &str, w: f32, h: f32) -> Runtime<App> {
    let mut a = App::offline_for_tests();
    app::setup(&mut a, std::sync::Arc::new(|| {}));
    let (_, f) = crate::scenes::SCENES
        .iter()
        .find(|(n, _)| *n == scene)
        .expect("scene exists");
    f(&mut a);
    let mut rt = Runtime::new(a, crate::ui::view, (w, h), Env::new(true, 1.0));
    rt.poll = Some(app::poll);
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

#[test]
fn compact_now_playing_folds_secondary_actions_and_keeps_the_heart() {
    // At 1000 pt the hero keeps the room its title and transport need: the heart stays, the
    // rest folds into "…", and the panel still shows beside it.
    let rt = runtime_sized("song", 1000.0, 760.0);
    assert!(rt.find("watch-save").is_some(), "the heart stays visible");
    assert!(
        rt.find("np-actions-more").is_some(),
        "secondary actions fold into …"
    );
    assert!(rt.find("np-panel").is_some(), "the panel stays a column");
    let hero = rect_of(&rt, "music-info");
    let panel = rect_of(&rt, "np-panel");
    assert!(hero[2] >= 540.0, "the hero keeps its minimum width");
    assert!(panel[2] >= 340.0, "the panel keeps its minimum width");
    // At 1440 the full row of icons is back.
    let rt = runtime_sized("song", 1440.0, 900.0);
    assert!(rt.find("np-actions-more").is_none());
}

#[test]
fn a_blocked_video_offers_one_labelled_retry_and_next_over_the_picture() {
    let mut rt = runtime_sized("watch-error", 1440.0, 900.0);
    assert!(
        rt.find("watch-error").is_some(),
        "the card says it can't play"
    );
    assert!(rt.find("watch-retry").is_some(), "with a labelled Retry");
    assert!(
        rt.find("watch-recover-next").is_some(),
        "and Next, since more is queued"
    );
    assert!(
        rt.find("ctl-retry").is_none(),
        "and no second retry in the controls"
    );
    let before = rt.state.player.now.as_ref().and_then(|n| n.error.clone());
    click(&mut rt, "watch-retry");
    let after = rt.state.player.now.as_ref().and_then(|n| n.error.clone());
    assert_ne!(before, after, "Retry ran");
}
