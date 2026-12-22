//! Headless scenes: synthetic, offline states for `--snap` renders and visual checks.
//! Nothing here touches the network or the user's files; artwork is drawn procedurally.
//!
//! ```sh
//! vidcue-desktop --snap home.png --scene home --size 1440x900
//! ```

use vidcue_core::{BrowseRequest, Chapter, Media, MediaKind};

use crate::app::{App, FeedRoute, LibraryTab, Route, SettingsSection, Tab};
use crate::feed::FeedState;
use crate::player::session::{Now, Source};

type Scene = (&'static str, fn(&mut App));

pub const SCENES: &[Scene] = &[
    ("home", home),
    ("home-light", |a| {
        theme(a, "flexoki-light");
        home(a)
    }),
    ("home-nothing", |a| {
        theme(a, "nothing-dark");
        home(a)
    }),
    ("music", music),
    ("music-loading", |a| {
        // Someone who has played music: the page (and so its skeleton) leads with Listen again.
        a.library.history = songs(4, 120, MediaKind::Song);
        let r = FeedRoute::root(Tab::Music);
        a.feeds.pages.insert(
            r.key(),
            FeedState {
                loading: true,
                ..Default::default()
            },
        );
        a.route = Route::Feed(r);
    }),
    ("radio", radio),
    ("collection", collection),
    ("search-videos", search_videos),
    ("search-music", search_music),
    ("search-empty", |a| {
        let r = FeedRoute {
            tab: Tab::Home,
            request: BrowseRequest::Search("qwzx flamingo tuba".into()),
            title: "qwzx flamingo tuba".into(),
        };
        fill(a, r, Vec::new(), "qwzx flamingo tuba");
        if let Route::Feed(f) = a.route.clone()
            && let Some(st) = a.feeds.pages.get_mut(&f.key())
        {
            st.continuation = None;
        }
    }),
    ("channel", channel),
    ("artist", artist),
    ("feed-error", |a| {
        feed_failure(
            a,
            "provider_error",
            "HTTP 500: the browse response had no contents",
        )
    }),
    ("offline", |a| {
        offline_downloads(a);
        feed_failure(
            a,
            "provider_error",
            "error sending request for url (https://www.youtube.com/youtubei/v1/browse): dns error: failed to lookup address information",
        )
    }),
    ("offline-empty", |a| {
        feed_failure(
            a,
            "provider_error",
            "error sending request for url (https://www.youtube.com/youtubei/v1/browse): dns error: failed to lookup address information",
        )
    }),
    ("watch", watch),
    ("watch-menu", |a| {
        watch(a);
        a.player.menu = Some(crate::player::session::PlayerMenu::Settings);
        a.player.snap.paused = true;
    }),
    ("song", |a| song(a, "classic")),
    ("song-vinyl", |a| song(a, "vinyl")),
    ("song-vu", |a| song(a, "vu")),
    ("song-orbit", |a| song(a, "orbit")),
    ("song-panel-hidden", |a| {
        song(a, "classic");
        a.player.side_hidden = true;
    }),
    // The Up next sheet opens on narrow windows (render below 1000 pt wide, e.g. 900x700);
    // wide, this shows the column with a manual queue to edit above the list.
    // Narrow-only: the Up next sheet with its mini player. Render it below 1000 pt wide (at
    // 1440 it matches `song-queue`, the side column).
    ("song-drawer", |a| {
        song_queue(a);
        a.player.side_drawer = true;
    }),
    // Narrow-only: Lyrics in the sheet over the mini player. Render it below 1000 pt wide (at
    // 1440 it matches `song-lyrics`).
    ("song-sheet-lyrics", |a| {
        song(a, "classic");
        a.prefs.show_lyrics = true;
        a.player.side_drawer = true;
    }),
    // Narrow-only: the song failed while the Up next sheet is open; the mini player says so
    // and retries in place. Render it below 1000 pt wide (e.g. 900x700).
    ("song-sheet-error", |a| {
        song(a, "classic");
        a.player.side_drawer = true;
        if let Some(n) = &mut a.player.now {
            n.error = Some("The stream stopped answering.".into());
        }
    }),
    ("song-queue", song_queue),
    // An Up next row's ⋮ menu open: the first queued entry's (Play now, Play next, Move…).
    ("song-queue-menu", |a| {
        song_queue(a);
        let opts = crate::ui::queue_row::Opts {
            on_glass: true,
            ..Default::default()
        };
        let entry = 0;
        let m = a.player.queue[entry].clone();
        let anchor = format!("{}-more", crate::ui::queue_row::row_key(&opts, Some(entry)));
        a.menu = Some(crate::app::MenuState {
            anchor,
            items: crate::ui::queue_row::menu(a, Some(entry), &m),
        });
    }),
    ("watch-panel-hidden", |a| {
        watch(a);
        a.player.side_hidden = true;
    }),
    // Theatre mode: the stage takes the width and most of the height; details follow below.
    ("watch-theater", |a| {
        watch(a);
        a.player.theater = true;
    }),
    // The video failed: the card over it says why and offers Retry and Next; it stays up.
    ("watch-error", |a| {
        watch(a);
        if let Some(n) = &mut a.player.now {
            n.error =
                Some("Video unavailable. This video has been removed by the uploader.".into());
        }
        a.player.snap.paused = true;
    }),
    ("song-lyrics", |a| {
        song(a, "classic");
        a.prefs.show_lyrics = true;
    }),
    ("dock", |a| {
        song_queue(a);
        a.config.music_player_style = "vinyl".into();
        a.route = Route::Feed(FeedRoute::root(Tab::Home));
        home_items(a);
    }),
    // The playing song failed: the capsule says so and offers Try again in place.
    ("dock-error", |a| {
        song_queue(a);
        a.route = Route::Feed(FeedRoute::root(Tab::Home));
        home_items(a);
        if let Some(n) = &mut a.player.now {
            n.error = Some("The stream stopped answering.".into());
        }
        a.player.snap.paused = true;
    }),
    ("dock-queue", |a| {
        song_queue(a);
        a.config.music_player_style = "vinyl".into();
        a.route = Route::Feed(FeedRoute::root(Tab::Home));
        home_items(a);
        a.scratch
            .insert(crate::ui::watch::QUICK_QUEUE.into(), String::new());
    }),
    ("dock-more", |a| {
        song(a, "vinyl");
        a.route = Route::Feed(FeedRoute::root(Tab::Home));
        home_items(a);
        a.scratch.insert("dock-more".into(), String::new());
    }),
    ("dock-toast", |a| {
        song(a, "vinyl");
        a.route = Route::Feed(FeedRoute::root(Tab::Home));
        home_items(a);
        a.toast(crate::app::ToastKind::Success, "Saved “Midnight Drive”");
    }),
    ("downloads", downloads),
    ("library-queue", |a| {
        watch(a);
        a.route = Route::Library(LibraryTab::Queue);
    }),
    ("library-queue-list", |a| {
        song_queue(a);
        a.route = Route::Library(LibraryTab::Queue);
    }),
    ("library-queue-filter", |a| {
        song_queue(a);
        a.route = Route::Library(LibraryTab::Queue);
        a.set_page_filter("o");
    }),
    ("library-saved", |a| {
        a.library.saved = mixed_library(a);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.route = Route::Library(LibraryTab::Saved);
    }),
    ("library-saved-songs", |a| {
        a.library.saved = mixed_library(a);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.library.kind = crate::ui::library::KindFilter::Songs;
        a.route = Route::Library(LibraryTab::Saved);
    }),
    ("library-saved-artists", |a| {
        a.library.saved = mixed_library(a);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.library.kind = crate::ui::library::KindFilter::Artists;
        a.route = Route::Library(LibraryTab::Saved);
    }),
    ("library-saved-videos", |a| {
        a.library.saved = mixed_library(a);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.library.kind = crate::ui::library::KindFilter::Videos;
        a.route = Route::Library(LibraryTab::Saved);
    }),
    ("library-saved-albums", |a| {
        a.library.saved = mixed_library(a);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.library.kind = crate::ui::library::KindFilter::Albums;
        a.route = Route::Library(LibraryTab::Saved);
    }),
    ("library-history", |a| {
        let mut items = mixed_library(a);
        // Played order, not grouped: kinds interleave as they would in real history.
        items.sort_by_key(|m| crate::ui::browse::short_hash(&m.url));
        // When each was played: three today, two yesterday, three earlier this week; the
        // rest predate the record and fall under "Earlier".
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let ago = [0, 0, 0, 1, 1, 3, 3, 4];
        a.prefs.played_at = items
            .iter()
            .zip(ago)
            .map(|(m, d)| (m.url.clone(), now - d * 86_400 - 60))
            .collect();
        a.library.history = items;
        a.route = Route::Library(LibraryTab::History);
    }),
    // Narrow-only: render below 1100 px wide (the rail's toggle opened the panel over Home).
    ("home-rail-open", |a| {
        home(a);
        a.sidebar_open = true;
    }),
    ("search-scope-menu", |a| {
        a.library.saved = videos(8, 40);
        register(a, &a.library.saved.clone(), false);
        a.saved_urls = a.library.saved.iter().map(|m| m.url.clone()).collect();
        a.route = Route::Library(LibraryTab::Saved);
        a.menu = Some(crate::app::MenuState {
            anchor: "search-scope".into(),
            items: [
                crate::app::SearchScope::Catalog(Tab::Home),
                crate::app::SearchScope::Catalog(Tab::Music),
                crate::app::SearchScope::Catalog(Tab::Radio),
            ]
            .into_iter()
            .map(|s| crate::app::MenuItem {
                label: s.label().into(),
                icon: Some(match s {
                    crate::app::SearchScope::Catalog(Tab::Music) => &crate::icons::MUSIC,
                    crate::app::SearchScope::Catalog(Tab::Radio) => &crate::icons::RADIO,
                    _ => &crate::icons::HOME,
                }),
                action: crate::app::MenuAction::SearchScope(s),
                checked: s == crate::app::SearchScope::Catalog(Tab::Home),
            })
            .collect(),
        });
    }),
    ("library-playlists", |a| {
        let covers = songs(4, 500, MediaKind::Song);
        register(a, &covers, true);
        let names = ["Road trip", "Focus", "Sunday morning", "Synth finds"];
        a.library.local.playlists = covers
            .iter()
            .zip(names)
            .enumerate()
            .map(|(i, (m, n))| crate::ui::library_local::Playlist {
                id: format!("00000000-0000-4000-8000-00000000000{i}"),
                title: n.into(),
                count: 3 + i * 4,
                shared: i == 1,
                role: None,
                cover: Some(m.clone()),
            })
            .collect();
        a.library.local.follows = CREATORS
            .iter()
            .take(5)
            .enumerate()
            .map(|(i, c)| crate::ui::library_local::Follow {
                channel_id: format!("UCfixture{i:015}"),
                title: (*c).into(),
                thumbnail: String::new(),
            })
            .collect();
        let offline = songs(6, 520, MediaKind::Song);
        register(a, &offline, true);
        a.library.playlists = vec![
            vidcue_core::offline::OfflinePlaylist {
                id: "00000000-0000-4000-8000-0000000000a1".into(),
                title: "Flight mix".into(),
                items: offline.clone(),
            },
            vidcue_core::offline::OfflinePlaylist {
                id: "00000000-0000-4000-8000-0000000000a2".into(),
                title: "Train commute".into(),
                items: offline[..1].to_vec(),
            },
        ];
        a.route = Route::Library(LibraryTab::Playlists);
    }),
    ("library-following", |a| {
        a.library.local.follows = CREATORS
            .iter()
            .enumerate()
            .map(|(i, c)| crate::ui::library_local::Follow {
                channel_id: format!("UCfixture{i:015}"),
                title: (*c).into(),
                thumbnail: String::new(),
            })
            .collect();
        a.route = Route::Library(LibraryTab::Following);
    }),
    ("settings-feeds", |a| {
        a.library.local.filters = vec![
            crate::ui::library_local::FeedFilter {
                id: "f1".into(),
                kind: "shorts".into(),
                value: None,
            },
            crate::ui::library_local::FeedFilter {
                id: "f2".into(),
                kind: "keyword".into(),
                value: Some("reaction".into()),
            },
        ];
        a.route = Route::Settings(SettingsSection::Feeds)
    }),
    ("settings-sync", |a| {
        a.route = Route::Settings(SettingsSection::Sync)
    }),
    ("settings-sync-signed-in", |a| {
        a.sync.status = serde_json::json!({
            "signed_in": true, "username": "alex", "server": "https://vidcue.example.org",
            "state": "idle", "connected": true, "last_success": 0, "pending": 0,
            "collections": {"history": true, "secrets": false},
        });
        a.sync.devices = vec![
            serde_json::json!({"id": "d1", "name": "Vidcue on desk", "current": true}),
            serde_json::json!({"id": "d2", "name": "Galaxy Tab S9", "online": true,
                "now_playing": {"title": "Midnight Drive"}}),
            serde_json::json!({"id": "d3", "name": "Pixel 9", "last_seen": 0}),
        ];
        a.route = Route::Settings(SettingsSection::Sync)
    }),
    // Settings opens on its first page, Accounts (the gear and Ctrl+, land here).
    ("settings", |a| a.route = Route::Account),
    ("settings-appearance", |a| {
        a.route = Route::Settings(SettingsSection::Appearance)
    }),
    ("settings-search", |a| {
        a.route = Route::Settings(SettingsSection::Appearance);
        a.set_page_filter("folder");
    }),
    ("settings-playback", |a| {
        a.route = Route::Settings(SettingsSection::Playback)
    }),
    ("account", |a| a.route = Route::Account),
    ("account-more", |a| {
        a.account.more = true;
        a.account.profiles_loaded = true;
        a.route = Route::Account
    }),
    ("movies-tmdb-id", |a| {
        movies(a);
        a.movies.id_open = true;
    }),
    ("movies", movies),
    ("movies-search", |a| {
        // No TMDB key: the catalog answers the search, and its results show on the page.
        movies(a);
        let mut results = a.movies.shelf.clone();
        results.rotate_left(3);
        results.truncate(6);
        a.movies.results = results;
        a.movies.searched = Some("night".into());
        a.movies.search.replace_text("night".to_owned());
        // Movie results are their own page, and the top bar's field shows their words.
        a.route = Route::MovieSearch("night".into());
        a.search.replace_text("night");
    }),
    ("account-signed-in", |a| {
        a.account.connected = true;
        a.account.identity = Some(crate::ui::account::Identity {
            name: "Alex Rivera".into(),
            handle: Some("@alexrivera".into()),
            photo: None,
        });
        a.sync.status = serde_json::json!({
            "signed_in": true, "username": "alex", "server": "https://vidcue.example.org",
            "state": "idle", "connected": true, "last_success": 0, "pending": 0,
        });
        a.route = Route::Account
    }),
    ("account-picker", |a| {
        a.account.connected = true;
        a.account.identity = Some(crate::ui::account::Identity {
            name: "Alex Rivera".into(),
            handle: Some("@alexrivera".into()),
            photo: None,
        });
        a.account.picker = true;
        a.route = Route::Account
    }),
    ("account-unnamed", |a| {
        a.account.connected = true;
        a.account.identity_failed = true;
        a.account.more = true;
        a.route = Route::Account
    }),
    ("settings-sync-pair", |a| {
        a.sync.status = serde_json::json!({
            "signed_in": true, "username": "alex", "server": "https://vidcue.example.org",
            "state": "idle", "connected": true, "last_success": 0, "pending": 0,
        });
        a.sync.devices =
            vec![serde_json::json!({"id": "d1", "name": "Vidcue on desk", "current": true})];
        a.sync.pair_ask = true;
        a.route = Route::Settings(SettingsSection::Sync)
    }),
    ("update-offer", |a| {
        home(a);
        a.update.method = crate::updater::Method::WindowsInstaller;
        a.update.state = crate::updater::State::Available(sample_release());
        a.update.prompt = true;
    }),
    ("update-downloading", |a| {
        home(a);
        a.update.method = crate::updater::Method::WindowsInstaller;
        a.update.state = crate::updater::State::Installing(sample_release());
        a.update
            .progress
            .bytes
            .store(23_400_000, std::sync::atomic::Ordering::Relaxed);
        a.update.prompt = true;
    }),
    // The download running in the background with its popover closed: only the shell
    // indicator shows it.
    ("update-downloading-hidden", |a| {
        home(a);
        a.update.method = crate::updater::Method::WindowsInstaller;
        a.update.state = crate::updater::State::Installing(sample_release());
        a.update
            .progress
            .bytes
            .store(23_400_000, std::sync::atomic::Ordering::Relaxed);
    }),
    // A source build finished: the one update step that asks, as a dialog.
    ("update-ready", |a| {
        home(a);
        a.update.method = crate::updater::Method::Source {
            launcher: "/home/user/.local/bin/vidcue".into(),
        };
        a.update.state = crate::updater::State::Installed(sample_release());
        a.update.prompt = true;
    }),
    ("settings-update-building", |a| {
        a.update.method = crate::updater::Method::Source {
            launcher: "/home/user/.local/bin/vidcue".into(),
        };
        a.update.state = crate::updater::State::Installing(sample_release());
        *a.update.progress.line.lock().unwrap() = "Compiling vidcue-desktop v0.2.1".into();
        a.route = Route::Settings(SettingsSection::About);
    }),
    ("onboarding", |a| a.onboarding = Some(0)),
    ("onboarding-theme", |a| a.onboarding = Some(1)),
    ("toast", |a| {
        home(a);
        a.toast(
            crate::app::ToastKind::Success,
            "Saved “Northern Lights Over Tromsø”",
        );
    }),
];

/// Movies with offline posters, years and a featured backdrop, as the Wikimedia shelf looks.
fn movies(a: &mut App) {
    a.prefs.alpha_movies = true;
    a.prefs.alpha_notice_accepted = true;
    // Real years for the first curated titles; the rest stay yearless, as an unenriched entry.
    const YEARS: [&str; 12] = [
        "1999", "2010", "1999", "2014", "2019", "2019", "2021", "2024", "2023", "2023", "2021",
        "1972",
    ];
    for (i, t) in a.movies.shelf.iter_mut().enumerate() {
        let seed = 700 + i as u32;
        let url = format!("https://fixture.invalid/poster/{seed}");
        a.images.fixture(&url, 240, 360, picture(seed, 240, 360));
        t.poster = url;
        if let Some(y) = YEARS.get(i) {
            t.year = (*y).into();
        }
    }
    if let Some(f) = a.movies.shelf.first_mut() {
        let url = "https://fixture.invalid/backdrop/700".to_owned();
        a.images.fixture(&url, 640, 360, picture(700, 640, 360));
        f.backdrop = url;
        f.genres = vec!["Drama".into(), "Thriller".into()];
        f.runtime = Some(139);
        f.rating = Some(8.4);
        f.overview = "An insomniac office worker and a soap salesman build an underground fight club that grows into something far darker.".into();
    }
    a.route = Route::Movies;
}

fn sample_release() -> vidcue_services::update::Release {
    vidcue_services::update::Release {
        tag: "desktop-0.2.1".into(),
        version: "0.2.1".into(),
        name: "Vidcue 0.2.1".into(),
        url: "https://example.invalid/releases/desktop-0.2.1".into(),
        notes: vec![
            "Update from inside the app on Windows and Linux".into(),
            "Faster search".into(),
        ],
        assets: vec![vidcue_services::update::Asset {
            name: "VidcueSetup-0.2.1.exe".into(),
            url: "https://example.invalid/VidcueSetup-0.2.1.exe".into(),
            size: 60_611_529,
            sha256: None,
        }],
    }
}

fn theme(a: &mut App, name: &str) {
    a.config.theme = name.into();
    if let Ok(p) = vidcue_core::theme::builtin(name) {
        a.theme = crate::theme::Theme::from_palette(&p);
    }
}

const TITLES: [&str; 16] = [
    "Northern Lights Over Tromsø in 8K",
    "How GPUs Draw Text, Explained",
    "A Week Living in a Tiny Cabin",
    "The Fastest Way to Learn Rust in 2026",
    "Street Food Tour of Osaka",
    "Building a Modular Synth From Scratch",
    "Why Trains Are Coming Back",
    "Deep Sea Creatures You've Never Seen",
    "Lo-fi Beats to Code To",
    "Restoring a 1972 Porsche 911",
    "The Physics of a Perfect Espresso",
    "Climbing the Dolomites Solo",
    "Inside the World's Largest Library",
    "Mars Rover: One Year Later",
    "Minimalist Desk Setup Tour",
    "Jazz at the Blue Note, Live",
];
const CREATORS: [&str; 8] = [
    "Aurora Lab",
    "Byte Sized",
    "Field Notes",
    "Kitchen Atlas",
    "Wavelength",
    "Rail Stories",
    "Ocean Deep",
    "Studio North",
];

/// A procedural picture: sky gradient, a sun, hills, all from `seed`.
fn picture(seed: u32, w: u32, h: u32) -> Vec<u8> {
    let hue = (seed as f32 * 47.0) % 360.0;
    let c = |l: f32, ch: f32, hh: f32| {
        let col = rune::oklch(l, ch, hh);
        let enc = |v: f32| {
            (if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
            .clamp(0.0, 1.0)
                * 255.0) as u8
        };
        [enc(col.r), enc(col.g), enc(col.b)]
    };
    let top = c(0.32, 0.12, hue);
    let bottom = c(0.72, 0.14, (hue + 40.0) % 360.0);
    let sun = c(0.93, 0.08, (hue + 70.0) % 360.0);
    let hill = c(0.22, 0.06, (hue + 200.0) % 360.0);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    let sx = 0.25 + (seed % 5) as f32 * 0.12;
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut rgb = [0f32; 3];
            for i in 0..3 {
                rgb[i] = top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * v;
            }
            let d = ((u - sx).powi(2) + ((v - 0.4) * h as f32 / w as f32).powi(2)).sqrt();
            let glow = (1.0 - d / 0.12).clamp(0.0, 1.0).powf(0.5);
            for i in 0..3 {
                rgb[i] += (sun[i] as f32 - rgb[i]) * glow;
            }
            let ridge = 0.68
                + 0.08 * (u * 7.0 + seed as f32).sin()
                + 0.04 * (u * 19.0 + seed as f32 * 0.3).sin();
            let land = ((v - ridge) * h as f32 + 0.5).clamp(0.0, 1.0);
            for i in 0..3 {
                rgb[i] += (hill[i] as f32 - rgb[i]) * land;
            }
            px.extend(rgb.iter().map(|v| v.clamp(0.0, 255.0) as u8));
            px.push(255);
        }
    }
    px
}

fn art(a: &mut App, seed: u32, square: bool) -> String {
    let url = format!(
        "fixture://art/{seed}/{}",
        if square { "sq" } else { "wide" }
    );
    let (w, h) = if square { (360, 360) } else { (480, 270) };
    a.images.fixture(&url, w, h, picture(seed, w, h));
    url
}

fn videos(n: usize, seed: u32) -> Vec<Media> {
    (0..n)
        .map(|i| {
            let s = seed + i as u32;
            Media {
                id: format!("fixture{s:05}"),
                title: TITLES[i % TITLES.len()].into(),
                creator: CREATORS[i % CREATORS.len()].into(),
                url: format!("https://www.youtube.com/watch?v=fixture{s:04}"),
                thumbnail: format!("fixture://art/{s}/wide"),
                duration: Some(180 + (s as u64 * 137) % 3000),
                view_count: Some(1_200 + (s as u64 * 977_331) % 9_000_000),
                published_text: format!("{} days ago", 1 + s % 28),
                channel_id: format!("UCfixture{s}"),
                live: i == 5,
                kind: MediaKind::Video,
                ..Default::default()
            }
        })
        .collect()
}

fn register(a: &mut App, items: &[Media], square: bool) {
    for m in items {
        if let Some(seed) = m.thumbnail.split('/').nth(3).and_then(|s| s.parse().ok()) {
            art(a, seed, square);
        }
    }
}

/// Card details as the desktop switches them on at its first start (`app::start`), which
/// headless scenes never reach.
fn card_details(a: &mut App) {
    a.config.card_info.views = true;
    a.config.card_info.upload_date = true;
}

fn fill(a: &mut App, route: FeedRoute, items: Vec<Media>, title: &str) {
    card_details(a);
    a.feeds.pages.insert(
        route.key(),
        FeedState {
            title: title.into(),
            items,
            fetched_at: Some(0.0),
            continuation: Some("more".into()),
            ..Default::default()
        },
    );
    // A results page shows its words in the top bar's field, as after a real search.
    if let Some(q) = crate::ui::search_view::query_of(&route) {
        a.search.replace_text(&q);
    }
    a.route = Route::Feed(route);
}

fn home_items(a: &mut App) {
    card_details(a);
    let items = videos(16, 1);
    register(a, &items, false);
    let r = FeedRoute::root(Tab::Home);
    a.feeds.pages.insert(
        r.key(),
        FeedState {
            title: "Home".into(),
            items,
            fetched_at: Some(0.0),
            continuation: Some("more".into()),
            ..Default::default()
        },
    );
}

fn home(a: &mut App) {
    let items = videos(16, 1);
    register(a, &items, false);
    // Recently watched videos, some stopped part-way: Home leads with those under
    // "Continue watching" (with how far each got), and its feed skips them.
    let watched: Vec<Media> = items[9..15].to_vec();
    for (i, m) in watched.iter().enumerate() {
        let total = m.duration.unwrap_or(600) * 1000;
        // The fourth was finished, so it isn't offered again.
        let ms = if i == 3 {
            total
        } else {
            total * (2 + i as u64 * 3) / 20
        };
        a.scratch
            .insert(format!("resume:{}", m.url), ms.to_string());
    }
    a.scratch
        .insert("resume-head".into(), watched[0].url.clone());
    a.library.history = watched;
    // The hero uses a larger picture.
    a.images
        .fixture(&items[0].thumbnail, 480, 270, picture(1, 480, 270));
    fill(a, FeedRoute::root(Tab::Home), items, "Home");
}

fn songs(n: usize, seed: u32, kind: MediaKind) -> Vec<Media> {
    let names = [
        "Midnight Drive",
        "Paper Planes",
        "Glass Garden",
        "Low Tide",
        "Neon Rain",
        "Afterglow",
        "Copper Sky",
        "Static Hearts",
        "Slow Bloom",
        "Echo Park",
    ];
    (0..n)
        .map(|i| {
            let s = seed + i as u32;
            Media {
                id: format!("song{s:05}"),
                title: names[i % names.len()].into(),
                creator: CREATORS[(i + 3) % CREATORS.len()].into(),
                url: format!("https://music.youtube.com/watch?v=song{s:05}xx"),
                thumbnail: format!("fixture://art/{s}/sq"),
                duration: Some(150 + (s as u64 * 31) % 160),
                kind,
                browse_id: (kind == MediaKind::Album).then(|| format!("MPREfixture{s}")),
                ..Default::default()
            }
        })
        .collect()
}

fn music(a: &mut App) {
    // YouTube Music's home: a Quick picks grid of songs, then shelves of albums.
    let section = |mut list: Vec<Media>, name: &str| {
        for m in &mut list {
            m.section = name.into();
        }
        list
    };
    let mut items = section(songs(12, 100, MediaKind::Song), "Quick picks");
    items.extend(section(songs(9, 120, MediaKind::Album), "Listen again"));
    items.extend(section(songs(9, 140, MediaKind::Album), "Mixed for you"));
    register(a, &items, true);
    fill(a, FeedRoute::root(Tab::Music), items, "Music");
}

fn collection(a: &mut App) {
    let items = songs(12, 200, MediaKind::Song);
    register(a, &items, true);
    let r = FeedRoute {
        tab: Tab::Music,
        request: BrowseRequest::Collection("MPREfixture".into()),
        title: "Glass Garden".into(),
    };
    fill(a, r, items, "Glass Garden");
}

fn radio(a: &mut App) {
    let names = [
        "Groove Salad",
        "Radio Paradise",
        "KEXP Seattle",
        "FIP Paris",
        "Jazz24",
        "NTS 1",
        "BBC 6 Music",
        "Lush",
        "Drone Zone",
        "Swiss Jazz",
        "WFMU",
        "Indie Pop Rocks",
    ];
    let items: Vec<Media> = (0..12)
        .map(|i| Media {
            id: format!("station{i}"),
            title: names[i].into(),
            // cliamp names a station's genre where a video names its channel.
            creator: ["Ambient", "Eclectic", "Indie", "Jazz"][i % 4].into(),
            url: format!("https://radio.example/{i}.mp3"),
            thumbnail: format!("fixture://art/{}/sq", 300 + i),
            kind: MediaKind::Station,
            live: true,
            ..Default::default()
        })
        .collect();
    register(a, &items, true);
    // Saved stations lead the page.
    let saved = FeedRoute {
        tab: Tab::Radio,
        request: BrowseRequest::Favorites,
        title: "Saved stations".into(),
    };
    let favs = vec![items[1].clone(), items[4].clone(), items[2].clone()];
    fill(a, saved, favs, "Saved stations");
    let root = FeedRoute::root(Tab::Radio);
    fill(a, root.clone(), items, "Radio");
    // The fixture is the whole directory: the page ends with "You're all caught up".
    if let Some(p) = a.feeds.pages.get_mut(&root.key()) {
        p.continuation = None;
    }
}

fn now(a: &mut App, media: Media, audio: bool, source: Source) {
    let mut n = Now::new(media, audio, source, "1080".into(), 1);
    n.resolving = false;
    n.qualities = vec![2160, 1440, 1080, 720, 480];
    n.captions = vec![
        ("English".into(), "fixture://c/en".into()),
        ("Deutsch".into(), "fixture://c/de".into()),
    ];
    n.details = serde_json::json!({ "published_text": "3 days ago", "like_count": 48211, "subscribers_text": "1.2M subscribers" });
    a.player.now = Some(n);
    a.player.snap.loaded = true;
    a.player.snap.duration = Some(1342.0);
    a.player.snap.time = 412.0;
    a.player.snap.paused = false;
    a.player.lives.set_progress(412.0 / 1342.0);
    a.player.lives.time.set("6:52");
    a.player.lives.time_of.set("6:52 / 22:22");
}

fn watch(a: &mut App) {
    let items = videos(12, 1);
    register(a, &items, false);
    let mut m = items[0].clone();
    m.description = "Filmed over three nights above the Arctic circle. Gear list and settings in the pinned comment.\n\n0:00 Intro\n2:15 First night\n9:40 The big display\n17:05 Timelapse\n\nMusic: https://example.com/soundtrack".into();
    m.chapters = vec![
        Chapter {
            title: "Intro".into(),
            start: 0.0,
            end: Some(135.0),
        },
        Chapter {
            title: "First night".into(),
            start: 135.0,
            end: Some(580.0),
        },
        Chapter {
            title: "The big display".into(),
            start: 580.0,
            end: Some(1025.0),
        },
        Chapter {
            title: "Timelapse".into(),
            start: 1025.0,
            end: Some(1342.0),
        },
    ];
    now(a, m, false, Source::Stream);
    a.player.queue = items[1..4].to_vec();
    a.player.context = serde_json::json!({ "related": true, "items": items[4..10] });
    a.player.sponsor = vec![vidcue_providers::sponsorblock::Segment {
        start: 300.0,
        end: 360.0,
        category: "sponsor".into(),
    }];
    a.route = Route::Watch;
}

/// A song with three manually queued songs ahead of the list. They come from later in that
/// list, so Up next shows each once (in the queue, not again under "Next from …").
/// A library of every kind: videos, songs, albums, a YouTube playlist, artists and a channel,
/// and stations, with their artwork registered.
fn mixed_library(a: &mut App) -> Vec<Media> {
    let vids = videos(4, 40);
    register(a, &vids, false);
    let tracks = songs(4, 300, MediaKind::Song);
    let albums = songs(3, 320, MediaKind::Album);
    let mut lists = videos(1, 60);
    lists[0].kind = MediaKind::Playlist;
    lists[0].title = "Late night coding".into();
    lists[0].url = "https://www.youtube.com/playlist?list=PLfixture0001".into();
    lists[0].duration = None;
    register(a, &lists, false);
    let mut people = songs(3, 340, MediaKind::Artist);
    for (i, p) in people.iter_mut().enumerate() {
        p.title = CREATORS[i + 3].into();
        p.duration = None;
    }
    let mut channel = videos(1, 70);
    channel[0].kind = MediaKind::Channel;
    channel[0].title = CREATORS[0].into();
    channel[0].url = "https://www.youtube.com/channel/UCfixture000000000000".into();
    channel[0].duration = None;
    let stations = songs(2, 360, MediaKind::Station);
    let square: Vec<Media> = tracks
        .iter()
        .chain(&albums)
        .chain(&people)
        .chain(&stations)
        .cloned()
        .collect();
    register(a, &square, true);
    vids.into_iter()
        .chain(tracks)
        .chain(albums)
        .chain(lists)
        .chain(people)
        .chain(channel)
        .chain(stations)
        .collect()
}

fn song_queue(a: &mut App) {
    song(a, "classic");
    let items = songs(8, 200, MediaKind::Song);
    a.player.queue = items[4..7].to_vec();
}

fn song(a: &mut App, style: &str) {
    let items = songs(10, 200, MediaKind::Song);
    register(a, &items, true);
    a.config.music_player_style = style.into();
    now(a, items[0].clone(), true, Source::Stream);
    a.player.snap.duration = Some(214.0);
    a.player.snap.time = 63.0;
    a.player.lives.set_progress(63.0 / 214.0);
    a.player.lives.time.set(crate::player::mpv::clock(63.0));
    a.player.lives.set_levels(0.78, 0.7, 0.86);
    a.player.context = serde_json::json!({ "items": items[1..] });
    a.player.context_name = Some("Night Drive".into());
    let lines = vidcue_providers::lyrics::parse(concat!(
        "[00:12.00]Engine low and the windows down\n",
        "[00:18.00]Last light leaving the edge of town\n",
        "[00:24.00]Every sign a shade of blue\n",
        "[00:30.00]Every turn still leads to you\n",
        "[00:37.00]\n",
        "[00:45.00]Headlights paint the empty road\n",
        "[00:52.00]Radio hums a song I know\n",
        "[00:59.00]Every mile a little slower\n",
        "[01:05.00]Midnight drive, I'm going home\n",
        "[01:12.00]City fading in the mirror\n",
        "[01:19.00]Stars are getting closer, clearer\n",
        "[01:26.00]Hold the wheel and hold the tune\n",
        "[01:33.00]Chasing down a paper moon\n",
        "[01:40.00]\n",
        "[01:48.00]Midnight drive, I'm going home\n",
        "[01:55.00]Midnight drive, I'm going home",
    ))
    .unwrap_or_default();
    let l = &mut a.player.lyrics;
    l.url = a
        .player
        .now
        .as_ref()
        .map(|n| n.media.url.clone())
        .unwrap_or_default();
    l.tracks = vec![vidcue_providers::lyrics::Track {
        title: "Midnight Drive".into(),
        artist: "Wavelength".into(),
        album: String::new(),
        duration: 214.0,
        instrumental: false,
        lines,
    }];
    l.active = Some(8);
    a.route = Route::Watch;
}

fn downloads(a: &mut App) {
    use vidcue_core::{Job, JobState, Progress};
    let items = videos(9, 20);
    register(a, &items, false);
    // Every state the page shows: two moving downloads (one audio), waiting and merging (In
    // progress); a failure and a paused one (Needs attention); then three finished ones, the last
    // with its file gone.
    let states = [
        JobState::Downloading,
        JobState::Downloading,
        JobState::Queued,
        JobState::Merging,
        JobState::Error,
        JobState::Paused,
        JobState::Done,
        JobState::Done,
        JobState::Done,
    ];
    for (i, m) in items.into_iter().enumerate() {
        let mut j = Job::new(
            m,
            vidcue_core::DownloadOptions {
                audio: i == 1 || i == 7,
                ..Default::default()
            },
        );
        j.state = states[i];
        j.progress = Progress {
            downloaded: 40_000_000 + i as u64 * 9_000_000,
            total: Some(120_000_000),
            speed: Some(3_400_000.0),
            eta: Some(42.0),
        };
        if j.state == JobState::Error {
            j.error = Some("HTTP 403: the stream URL expired; retry renews it".into());
        }
        if j.state == JobState::Done {
            // Finished downloads point at scene-only files in a temp folder (sparse, so they
            // report a real size without using the disk); the last one's file is gone, so the
            // table shows "File missing" with Redownload and Locate….
            let dir = std::env::temp_dir().join("vidcue-scene-downloads");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!(
                "{i}.{}",
                if j.options.audio { "m4a" } else { "mp4" }
            ));
            if i < states.len() - 1 {
                if let Ok(f) = std::fs::File::create(&path) {
                    let _ = f.set_len(24_000_000 + i as u64 * 31_000_000);
                }
            } else {
                let _ = std::fs::remove_file(&path);
            }
            j.outputs = vec![path];
        }
        a.downloads.queue.jobs.push(j);
    }
    a.route = Route::Downloads;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_full_rgba_and_differ_by_seed() {
        let a = picture(1, 32, 18);
        let b = picture(2, 32, 18);
        assert_eq!(a.len(), 32 * 18 * 4);
        assert_ne!(a, b);
        assert!(a.chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn fixture_media_are_well_formed() {
        for m in videos(16, 1) {
            assert!(vidcue_core::http_url(&m.url).is_ok());
            assert!(m.thumbnail.starts_with("fixture://"));
        }
    }
}

/// A channel id for fixtures: "UC" and 22 URL-safe characters.
fn channel_id(n: u32) -> String {
    format!("UCfixturechannel{n:08}")
}

fn search_videos(a: &mut App) {
    let mut items = Vec::new();
    let face = art(a, 31, true);
    items.push(Media {
        id: channel_id(1),
        title: "Aurora Lab".into(),
        url: format!("https://www.youtube.com/channel/{}", channel_id(1)),
        thumbnail: face.clone(),
        channel_thumbnail: String::new(),
        channel_follower_count: Some(1_240_000),
        description: "Timelapses and night skies from the far north, filmed in 8K.".into(),
        browse_id: Some(channel_id(1)),
        kind: MediaKind::Channel,
        ..Default::default()
    });
    let mut vids = videos(8, 1);
    let blurbs = [
        "Filmed over three nights above the Arctic circle. Gear list in the pinned comment.",
        "Glyph atlases, signed distance fields and why subpixel text is hard.",
        "No electricity, no internet, a wood stove and a lot of snow.",
        "Ownership, borrowing and the shortest path to writing useful Rust.",
    ];
    for (i, v) in vids.iter_mut().enumerate() {
        v.description = blurbs[i % blurbs.len()].into();
        v.live = false;
    }
    register(a, &vids, false);
    items.extend(vids.drain(..4));
    let mut list = videos(1, 40);
    register(a, &list, false);
    list[0].title = "Night Sky Timelapses — full series".into();
    list[0].kind = MediaKind::Playlist;
    list[0].duration = None;
    list[0].browse_id = Some("PLfixture".into());
    items.extend(list);
    items.extend(vids);
    let r = FeedRoute {
        tab: Tab::Home,
        request: BrowseRequest::Search("northern lights".into()),
        title: "northern lights".into(),
    };
    fill(a, r, items, "northern lights");
}

fn search_music(a: &mut App) {
    let mut top = songs(1, 300, MediaKind::Artist);
    top[0].title = "Kitchen Atlas".into();
    top[0].creator = String::new();
    top[0].browse_id = Some(channel_id(2));
    let tracks = songs(8, 310, MediaKind::Song);
    let albums = songs(6, 330, MediaKind::Album);
    let mut artists = songs(5, 340, MediaKind::Artist);
    for (i, m) in artists.iter_mut().enumerate() {
        m.title = CREATORS[(i + 4) % CREATORS.len()].into();
        m.creator = String::new();
        m.browse_id = Some(channel_id(10 + i as u32));
    }
    let lists = songs(5, 350, MediaKind::Playlist);
    let mut items = top;
    items.extend(tracks);
    items.extend(albums);
    items.extend(artists);
    items.extend(lists);
    register(a, &items, true);
    let r = FeedRoute {
        tab: Tab::Music,
        request: BrowseRequest::Search("kitchen atlas".into()),
        title: "kitchen atlas".into(),
    };
    fill(a, r, items, "kitchen atlas");
}

fn channel(a: &mut App) {
    let mut items = videos(12, 60);
    for m in &mut items {
        m.creator = "Aurora Lab".into();
        m.channel_id = channel_id(1);
        m.channel_follower_count = Some(1_240_000);
        m.live = false;
    }
    register(a, &items, false);
    let r = FeedRoute {
        tab: Tab::Home,
        request: BrowseRequest::Collection(channel_id(1)),
        title: "Aurora Lab".into(),
    };
    fill(a, r, items, "Aurora Lab · Videos");
}

fn artist(a: &mut App) {
    let section = |mut list: Vec<Media>, name: &str| {
        for m in &mut list {
            m.section = name.into();
            m.creator = "Kitchen Atlas".into();
        }
        list
    };
    let mut items = section(songs(8, 400, MediaKind::Song), "Songs");
    for (i, m) in items.iter_mut().enumerate() {
        m.view_count = Some(48_000_000 / (i as u64 + 1) + 310_000 * i as u64);
        m.channel_follower_count = Some(2_400_000);
    }
    items.extend(section(songs(6, 420, MediaKind::Album), "Albums"));
    items.extend(section(songs(6, 440, MediaKind::Album), "Singles"));
    let mut similar = section(songs(6, 460, MediaKind::Artist), "Fans might also like");
    for (i, m) in similar.iter_mut().enumerate() {
        m.title = CREATORS[(i + 1) % CREATORS.len()].into();
        m.creator = String::new();
        m.browse_id = Some(channel_id(20 + i as u32));
    }
    items.extend(similar);
    register(a, &items, true);
    let r = FeedRoute {
        tab: Tab::Music,
        request: BrowseRequest::Collection(channel_id(2)),
        title: "Kitchen Atlas".into(),
    };
    fill(a, r, items, "Kitchen Atlas");
}

/// Finished downloads with files on disk (scene-only, sparse), for offline Home.
fn offline_downloads(a: &mut App) {
    use vidcue_core::{Job, JobState};
    let items = videos(6, 60);
    register(a, &items, false);
    let dir = std::env::temp_dir().join("vidcue-scene-offline");
    let _ = std::fs::create_dir_all(&dir);
    for (i, m) in items.into_iter().enumerate() {
        let mut j = Job::new(m, vidcue_core::DownloadOptions::default());
        j.state = JobState::Done;
        let path = dir.join(format!("{i}.mp4"));
        if let Ok(f) = std::fs::File::create(&path) {
            let _ = f.set_len(30_000_000 + i as u64 * 7_000_000);
        }
        j.outputs = vec![path];
        a.downloads.queue.jobs.push(j);
    }
}

fn feed_failure(a: &mut App, code: &'static str, message: &str) {
    let r = FeedRoute::root(Tab::Home);
    a.feeds.pages.insert(
        r.key(),
        FeedState {
            error: Some(crate::backend::ApiError {
                code,
                message: message.into(),
                retry_after_ms: None,
            }),
            fetched_at: Some(0.0),
            ..Default::default()
        },
    );
    a.route = Route::Feed(r);
}
