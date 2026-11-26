//! Account: the optional YouTube/Google sign-in. Four ways to bring a session in (a browser's
//! cookies, a cookies.txt file, a pasted Cookie header, the terminal app's stored session), a
//! reload and a confirmed disconnect. Every cookie import is an explicit button press; nothing
//! here reads a browser, a file or the keyring on its own. Cookie values are never logged or
//! shown, and the paste field is cleared as soon as it is used.

use std::path::PathBuf;

use rune::tok::motion;
use rune::{Cx, El, ScrollSpec, Stagger, TextEdit, Transition, Tx, col, el, icon, row, text};
use serde_json::{Value, json};
use vidcue_services::auth::BrowserProfile;

use crate::app::{App, ToastKind};
use crate::backend::{ApiError, op};
use crate::icons as ic;
use crate::theme::{Theme, sz, ty};
use crate::ui::widgets::{Kind, button, icon_button};

/// The largest cookie document the engine accepts.
pub const MAX_COOKIE_BYTES: u64 = 2 * 1024 * 1024;
/// Highest Google account slot the stepper offers (`/u/N` style index).
pub const MAX_ACCOUNT_INDEX: u32 = 9;

pub struct AccountUi {
    pub connected: bool,
    pub notice: Option<String>,
    /// Browser profile folders found on disk (names only: no cookie database was opened).
    pub profiles: Vec<BrowserProfile>,
    pub profiles_loaded: bool,
    /// The pasted Cookie header. Secure, and cleared after every use.
    pub header: TextEdit,
    /// What is being imported right now, if anything.
    pub busy: Option<String>,
    pub confirm_disconnect: bool,
    /// "Other ways to sign in" is expanded.
    pub more: bool,
}

impl Default for AccountUi {
    fn default() -> Self {
        Self {
            connected: false,
            notice: None,
            profiles: Vec::new(),
            profiles_loaded: false,
            header: TextEdit::new("").secure(),
            busy: None,
            confirm_disconnect: false,
            more: false,
        }
    }
}

pub fn enter(app: &mut App) {
    app.account.confirm_disconnect = false;
    refresh(app);
    let paths = app.be.paths.shared.clone();
    app.be.blocking(
        move || vidcue_services::auth::profiles(&paths),
        |app, found, _| {
            app.account.profiles = found;
            app.account.profiles_loaded = true;
        },
    );
}

pub fn refresh(app: &mut App) {
    app.be.call(op("account", json!({})), |app, r, _| {
        if let Ok(v) = r {
            app.account.connected = v["connected"].as_bool().unwrap_or(false);
            app.account.notice = v["notice"].as_str().map(str::to_owned);
        }
    });
}

// ---- actions ----

/// Common tail of every account change: refresh state, refetch feeds, reload saved items, toast.
fn changed(app: &mut App, r: Result<Value, ApiError>, success: &str) {
    app.account.busy = None;
    match r {
        Ok(v) => {
            if let Some(c) = v["connected"].as_bool() {
                app.account.connected = c;
            }
            app.account.notice = v["notice"].as_str().map(str::to_owned);
            app.account.confirm_disconnect = false;
            app.feeds.pages.clear();
            refresh(app);
            app.refresh_saved();
            app.toast(ToastKind::Success, success);
        }
        Err(e) => app.toast(ToastKind::Error, e.message),
    }
}

fn send(app: &mut App, name: &'static str, fields: Value, busy: &str, success: &'static str) {
    if app.account.busy.is_some() {
        return;
    }
    app.account.busy = Some(busy.to_owned());
    app.be
        .call(op(name, fields), move |app, r, _| changed(app, r, success));
}

fn import_browser(app: &mut App, profile: BrowserProfile) {
    if app.account.busy.is_some() {
        return;
    }
    let label = browser_label(&profile.browser);
    app.account.busy = Some(format!("Reading {label} cookies"));
    let (browser, path) = (profile.browser.clone(), profile.path.clone());
    app.be.blocking(
        move || {
            vidcue_services::auth::import_browser(&browser, Some(&path))
                .map_err(|e| vidcue_providers::diagnostic(&format!("{e:#}")))
                .and_then(|s| serde_json::to_value(&s.cookies).map_err(|e| e.to_string()))
        },
        move |app, r, _| {
            app.account.busy = None;
            match r {
                Ok(cookies) => send(
                    app,
                    "import_cookies",
                    json!({ "cookies": cookies }),
                    "Saving the session",
                    "Signed in from your browser",
                ),
                Err(e) => app.toast(
                    ToastKind::Error,
                    format!("Could not read {label} cookies: {e}"),
                ),
            }
        },
    );
}

/// Opens Google's sign-in page in Vidcue's own web view window and imports the YouTube session
/// once the user has signed in there.
fn sign_in_with_google(app: &mut App) {
    if app.account.busy.is_some() {
        return;
    }
    app.account.busy = Some("Sign in in the Google window".into());
    app.be.blocking(crate::signin::sign_in, |app, r, _| {
        app.account.busy = None;
        match r {
            Ok(header) => send(
                app,
                "import_cookies",
                json!({ "header": header }),
                "Saving the session",
                "Signed in with Google",
            ),
            Err(e) => app.toast(ToastKind::Error, e),
        }
    });
}

fn pick_cookie_file(tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: "Choose a Netscape cookies.txt".into(),
        ..Default::default()
    }
    .filter("Cookie files", &["txt"])
    .filter("All files", &["*"]);
    tx.open_file(options, |s: &mut App, r, _tx| match r {
        Ok(Some(path)) => import_cookie_file(s, path),
        Ok(None) => {}
        Err(e) => s.toast(ToastKind::Error, format!("File dialog unavailable: {e}")),
    });
}

fn import_cookie_file(app: &mut App, path: PathBuf) {
    if app.account.busy.is_some() {
        return;
    }
    app.account.busy = Some("Reading the cookie file".into());
    app.be.blocking(
        move || read_cookie_file(&path),
        |app, r, _| {
            app.account.busy = None;
            match r {
                Ok(text) => send(
                    app,
                    "import_cookie_file",
                    json!({ "text": text }),
                    "Saving the session",
                    "Signed in from the cookie file",
                ),
                Err(e) => app.toast(ToastKind::Error, e),
            }
        },
    );
}

/// Reads a cookies.txt, refusing anything the engine would reject anyway.
pub fn read_cookie_file(path: &std::path::Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Cannot open the file: {e}"))?;
    if !meta.is_file() {
        return Err("That is not a file".into());
    }
    if meta.len() > MAX_COOKIE_BYTES {
        return Err("That file is larger than 2 MiB, so it is not a cookie file".into());
    }
    std::fs::read_to_string(path).map_err(|e| format!("Cannot read the file as text: {e}"))
}

fn use_pasted_header(app: &mut App) {
    let header = app.account.header.text.trim().to_owned();
    app.account.header.clear();
    match clean_header(&header) {
        Some(h) => send(
            app,
            "import_cookies",
            json!({ "header": h }),
            "Saving the session",
            "Signed in with the pasted header",
        ),
        None => app.toast(
            ToastKind::Error,
            "Paste a Cookie header such as SID=...; HSID=...",
        ),
    }
}

/// A header with the optional `Cookie:` prefix removed, or None when it has no `name=value` pair.
pub fn clean_header(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let body = raw
        .strip_prefix("Cookie:")
        .or_else(|| raw.strip_prefix("cookie:"))
        .unwrap_or(raw)
        .trim();
    body.split(';')
        .any(|p| {
            p.trim()
                .split_once('=')
                .is_some_and(|(n, _)| !n.trim().is_empty())
        })
        .then(|| body.to_owned())
}

fn use_terminal_session(app: &mut App) {
    if app.account.busy.is_some() {
        return;
    }
    app.account.busy = Some("Reading the terminal app's session".into());
    let paths = app.be.paths.shared.clone();
    let mode = app.config.auth_store.clone();
    app.be.blocking(
        move || {
            vidcue_services::auth::SessionStore::new(&paths, &mode)
                .load()
                .map_err(|e| vidcue_providers::diagnostic(&format!("{e:#}")))
                .and_then(|s| {
                    s.map(|s| serde_json::to_value(&s.cookies).map_err(|e| e.to_string()))
                        .transpose()
                })
        },
        |app, r, _| {
            app.account.busy = None;
            match r {
                Ok(Some(cookies)) => send(
                    app,
                    "import_cookies",
                    json!({ "cookies": cookies }),
                    "Saving the session",
                    "Signed in with the terminal app's session",
                ),
                Ok(None) => app.toast(ToastKind::Info, "The terminal app has no stored session"),
                Err(e) => app.toast(
                    ToastKind::Error,
                    format!("Could not read the terminal session: {e}"),
                ),
            }
        },
    );
}

fn set_index(app: &mut App, i: u32) {
    let i = i.min(MAX_ACCOUNT_INDEX);
    if i != app.config.account_index {
        app.edit_config(|c| c.account_index = i);
        app.feeds.pages.clear();
        app.toast(ToastKind::Info, format!("Using Google account slot {i}"));
    }
}

pub fn browser_label(id: &str) -> String {
    match id {
        "brave-origin" => "Brave Origin".into(),
        "brave" => "Brave".into(),
        "chrome" => "Chrome".into(),
        "chromium" => "Chromium".into(),
        "firefox" => "Firefox".into(),
        "edge" => "Edge".into(),
        "vivaldi" => "Vivaldi".into(),
        "opera" => "Opera".into(),
        other => {
            let mut c = other.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
    }
}

/// The profile folder's own name (`Default`, `Profile 2`), which tells two profiles apart.
pub fn profile_name(path: &std::path::Path) -> String {
    let mut p = path;
    while let Some(n) = p.file_name().and_then(|n| n.to_str()) {
        if !matches!(n, "Cookies" | "cookies.sqlite" | "Network") {
            return n.to_owned();
        }
        match p.parent() {
            Some(q) => p = q,
            None => break,
        }
    }
    String::new()
}

// ---- view ----

pub fn view(app: &App, _cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let blocks: Vec<El> = vec![
        crate::ui::widgets::page_title(
            t,
            "Accounts",
            Some("Both are optional. Search, watch and listen work without them."),
        ),
        youtube_card(app),
        sync_card(app),
    ];
    let n = blocks.len();
    let stagger = Stagger::new(0.05);
    let blocks = blocks.into_iter().enumerate().map(|(i, c)| {
        c.transition(Transition::offset(0.0, 14.0).combined(Transition::opacity()))
            .enter_delay(stagger.delay(i, n))
    });

    col()
        .key("account-page")
        .w_full()
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
        .child(
            col()
                .w_full()
                .items_center()
                .px(sz::PAGE_PAD)
                .pt(sz::TOPBAR + 32.0)
                .pb(sz::DOCK_ROOM + 24.0)
                .child(col().w_full().max_w(680.0).gap(18.0).children(blocks)),
        )
}

/// The head of a service card: glyph tile, name, a status pill, and what it unlocks.
fn service_head(
    t: &Theme,
    glyph: &'static rune::Icon,
    name: &str,
    on: bool,
    status: &str,
    unlocks: &str,
) -> El {
    let tile = el()
        .size(48.0, 48.0)
        .radius(14.0)
        .fill(if on { t.accent } else { t.raised })
        .center()
        .motion(motion::POP)
        .child(icon(glyph, 24.0).color(if on { t.on_accent } else { t.muted }));
    let pill = row()
        .h(26.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(sz::R_PILL)
        .fill(if on { t.success.alpha(0.16) } else { t.raised })
        .child(
            el().size(7.0, 7.0)
                .radius(3.5)
                .fill(if on { t.success } else { t.faint }),
        )
        .child(text(status.to_owned()).font(ty::SMALL_STRONG).color(if on {
            t.text
        } else {
            t.muted
        }));
    row()
        .w_full()
        .gap(16.0)
        .center_y()
        .role("status")
        .label(format!("{name}: {status}"))
        .child(tile)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(3.0)
                .child(text(name.to_owned()).font(ty::H2).color(t.text))
                .child(
                    text(unlocks.to_owned())
                        .font(ty::BODY)
                        .color(t.muted)
                        .wrap(),
                ),
        )
        .child(pill)
}

/// YouTube: the session Vidcue uses for your Home, subscriptions and playlists.
fn youtube_card(app: &App) -> El {
    let t = &app.theme;
    let a = &app.account;
    let busy = a.busy.is_some();
    let connected = a.connected;
    let mut c = panel(t, if connected { "acct-on" } else { "acct-off" })
        .gap(18.0)
        .padding(24.0)
        .child(service_head(
            t,
            &ic::PLAY,
            "YouTube",
            connected,
            if connected {
                "Connected"
            } else {
                "Not connected"
            },
            "Your Home, subscriptions, liked videos and playlists.",
        ));
    if let Some(n) = &a.notice {
        c = c.child(text(n.clone()).font(ty::SMALL).color(t.muted).wrap());
    }
    if let Some(b) = &a.busy {
        c = c.child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    el().size(8.0, 8.0)
                        .radius(4.0)
                        .fill(t.accent)
                        .cycle(crate::ui::widgets::PULSE),
                )
                .child(text(b).font(ty::SMALL_STRONG).color(t.text)),
        );
    }
    if connected {
        c = c.child(session_block(app, busy));
    } else {
        c = c.child(google_block(t, busy));
    }
    c.child(other_ways(app, busy))
}

/// Vidcue Sync: your own server, separate from YouTube. Sign in right here.
fn sync_card(app: &App) -> El {
    let t = &app.theme;
    let signed_in = app.sync.signed_in();
    // The signed-in body names the user; the pill only says the state.
    let status = if signed_in {
        "Signed in"
    } else {
        "Not signed in"
    };
    let mut c = panel(t, "acct-sync")
        .gap(18.0)
        .padding(24.0)
        .child(service_head(
            t,
            &ic::REFRESH,
            "Vidcue Sync",
            signed_in,
            status,
            "History, queue, saved items and playlists on all your devices.",
        ))
        .child(crate::ui::sync::account_section(app));
    if signed_in {
        c = c.child(
            row().child(
                button(
                    t,
                    "Devices and what syncs",
                    Some(&ic::FORWARD),
                    Kind::Secondary,
                )
                .key("acct-sync-manage")
                .on_press(|s: &mut App| {
                    s.go(crate::app::Route::Settings(
                        crate::app::SettingsSection::Sync,
                    ))
                }),
            ),
        );
    }
    c
}

fn panel(t: &Theme, key: &str) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .padding(20.0)
        .gap(14.0)
        .radius(sz::R_PANEL)
        .fill(t.surface)
        .border(1.0, t.hairline)
}

fn dim(el: El, disabled: bool) -> El {
    if disabled {
        el.opacity(0.5).focusable(false)
    } else {
        el
    }
}

/// The one way in most people need: Google's own page in a Vidcue window.
fn google_block(t: &Theme, busy: bool) -> El {
    row()
        .key("m-google")
        .w_full()
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(dim(
            button(t, "Sign in with Google", Some(&ic::USER), Kind::Primary)
                .key("sign-in-google")
                .h(46.0)
                .px(26.0)
                .on_press(sign_in_with_google),
            busy,
        ))
        .child(
            text("Opens Google in a Vidcue window. Only the YouTube session is kept.")
                .font(ty::SMALL)
                .color(t.muted)
                .shrink()
                .wrap(),
        )
}

/// Collapsed by default: browser import, cookie file, pasted header, terminal session.
fn other_ways(app: &App, busy: bool) -> El {
    let t = &app.theme;
    let open = app.account.more;
    let toggle = row()
        .key("acct-more")
        .w_full()
        .h(44.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .motion(motion::SNAP)
        .focusable(true)
        .role("button")
        .label(if open {
            "Hide other ways to sign in"
        } else {
            "Other ways to sign in"
        })
        .on_press(|s: &mut App| s.account.more = !s.account.more)
        .child(icon(&ic::KEY, 18.0).color(t.muted))
        .child(
            text(if app.account.connected {
                "Switch or re-import the session"
            } else {
                "Other ways to sign in"
            })
            .font(ty::BODY_STRONG)
            .color(t.text)
            .grow(1.0),
        )
        .child(icon(if open { &ic::UP } else { &ic::DOWN }, 18.0).color(t.muted));
    let mut c = col()
        .key("acct-other")
        .w_full()
        .radius(sz::R_MD)
        .border(1.0, t.hairline)
        .child(toggle);
    if open {
        let mut body = col().w_full().px(16.0).pb(16.0).gap(8.0);
        if app.account.connected {
            body = body.child(google_row(t, busy));
        }
        body = body
            .children(browser_rows(app, busy))
            .child(file_row(t, busy))
            .child(header_row(app, busy))
            .child(terminal_row(t, busy));
        c = c.child(body.transition(Transition::opacity()));
    }
    c
}

/// One sign-in method: glyph, title, a short detail and its control on the right.
fn method_row(
    t: &Theme,
    key: String,
    glyph: &'static rune::Icon,
    title: &str,
    detail: &str,
    control: El,
) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(56.0)
        .px(14.0)
        .py(8.0)
        .gap(14.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(t.raised)
        .child(icon(glyph, 18.0).color(t.muted))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .child(text(title).font(ty::BODY_STRONG).color(t.text))
                .child(text(detail).font(ty::SMALL).color(t.muted).truncate()),
        )
        .child(control)
}

fn google_row(t: &Theme, busy: bool) -> El {
    method_row(
        t,
        "m-google".into(),
        &ic::USER,
        "Google",
        "Sign in again in a Vidcue window",
        dim(
            button(t, "Sign in", None, Kind::Secondary)
                .key("sign-in-google")
                .on_press(sign_in_with_google),
            busy,
        ),
    )
}

fn browser_rows(app: &App, busy: bool) -> Vec<El> {
    let t = &app.theme;
    if app.account.profiles.is_empty() {
        let msg = if app.account.profiles_loaded {
            "No browser profiles found"
        } else {
            "Looking for browser profiles…"
        };
        return vec![method_row(
            t,
            "m-browser".into(),
            &ic::GLOBE,
            "Import from a browser",
            msg,
            el(),
        )];
    }
    app.account
        .profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let profile = p.clone();
            let name = browser_label(&p.browser);
            let detail = profile_name(&p.path);
            let btn = dim(
                button(t, "Import", None, Kind::Secondary)
                    .key(format!("use-profile-{i}"))
                    .label(format!("Import cookies from {name} {detail}"))
                    .on_press(move |s: &mut App| import_browser(s, profile.clone())),
                busy,
            );
            method_row(
                t,
                format!("profile-{i}"),
                &ic::GLOBE,
                &name,
                &format!("{detail} · read once, when you press Import"),
                btn,
            )
        })
        .collect()
}

fn file_row(t: &Theme, busy: bool) -> El {
    method_row(
        t,
        "m-file".into(),
        &ic::FOLDER,
        "Cookie file",
        "A Netscape cookies.txt, up to 2 MiB",
        dim(
            button(t, "Choose…", None, Kind::Secondary)
                .key("pick-cookie-file")
                .on_press_tx(|_s: &mut App, tx: &mut Tx| pick_cookie_file(tx)),
            busy,
        ),
    )
}

fn header_row(app: &App, busy: bool) -> El {
    let t = &app.theme;
    let input = rune::text_input(&app.account.header, ty::BODY)
        .single_line()
        .placeholder("Paste a Cookie header: SID=…; HSID=…", t.faint)
        .on_edit(|s: &mut App| &mut s.account.header)
        .on_submit(|s: &mut App, _tx: &mut Tx| use_pasted_header(s))
        .label("Cookie header")
        .color(t.text)
        .py(10.0)
        .px(14.0)
        .grow(1.0)
        .radius(sz::R_MD)
        .fill(t.surface)
        .border(1.0, t.border);
    row()
        .key("m-header")
        .w_full()
        .min_h(56.0)
        .px(14.0)
        .py(8.0)
        .gap(14.0)
        .center_y()
        .radius(sz::R_MD)
        .fill(t.raised)
        .child(icon(&ic::KEY, 18.0).color(t.muted))
        .child(input)
        .child(dim(
            button(t, "Use", None, Kind::Secondary)
                .key("use-header")
                .label("Sign in with the pasted header")
                .on_press(|s: &mut App| use_pasted_header(s)),
            busy,
        ))
}

fn terminal_row(t: &Theme, busy: bool) -> El {
    method_row(
        t,
        "m-terminal".into(),
        &ic::LINK,
        "Terminal app",
        "Bring over the Vidcue or ytui terminal session",
        dim(
            button(t, "Use", None, Kind::Secondary)
                .key("use-terminal")
                .label("Use terminal session")
                .on_press(|s: &mut App| use_terminal_session(s)),
            busy,
        ),
    )
}

/// Signed in: reload, account slot and a confirmed disconnect.
fn session_block(app: &App, busy: bool) -> El {
    let t = &app.theme;
    let idx = app.config.account_index;
    let step = |key: &str, glyph: &'static rune::Icon, label: &str, to: u32, enabled: bool| {
        let b = icon_button(t, glyph, label, 32.0)
            .key(key.to_owned())
            .fill(t.raised)
            .on_press(move |s: &mut App| set_index(s, to));
        if enabled {
            b
        } else {
            b.opacity(0.4).focusable(false)
        }
    };
    let stepper = row()
        .gap(8.0)
        .center_y()
        .child(step(
            "acct-minus",
            &ic::DOWN,
            "Previous account slot",
            idx.saturating_sub(1),
            idx > 0,
        ))
        .child(
            text(idx.to_string())
                .font(ty::H3.features("'tnum' 1"))
                .color(t.text)
                .w(24.0)
                .align(rune::Align::Center),
        )
        .child(step(
            "acct-plus",
            &ic::UP,
            "Next account slot",
            idx + 1,
            idx < MAX_ACCOUNT_INDEX,
        ));

    let mut actions = row().gap(10.0).center_y().child(dim(
        button(t, "Reload", Some(&ic::REFRESH), Kind::Secondary)
            .key("acct-reload")
            .on_press(|s: &mut App| {
                send(
                    s,
                    "reload_account",
                    json!({}),
                    "Reloading",
                    "Account reloaded",
                )
            }),
        busy,
    ));
    if app.account.confirm_disconnect {
        actions = actions
            .child(
                text("Remove the saved session?")
                    .font(ty::SMALL_STRONG)
                    .color(t.error),
            )
            .child(
                button(t, "Disconnect", Some(&ic::LOGOUT), Kind::Danger)
                    .key("acct-disconnect-yes")
                    .on_press(|s: &mut App| {
                        send(s, "disconnect", json!({}), "Disconnecting", "Signed out")
                    }),
            )
            .child(
                button(t, "Cancel", None, Kind::Ghost)
                    .key("acct-disconnect-no")
                    .on_press(|s: &mut App| s.account.confirm_disconnect = false),
            );
    } else {
        actions = actions.child(
            button(t, "Disconnect", Some(&ic::LOGOUT), Kind::Danger)
                .key("acct-disconnect")
                .on_press(|s: &mut App| s.account.confirm_disconnect = true),
        );
    }

    let root = app.be.paths.root.display().to_string();
    panel(t, "m-session")
        .child(
            row()
                .gap(14.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("Google account").font(ty::BODY_STRONG).color(t.text))
                        .child(
                            text("When your browser had several, 0 is the first")
                                .font(ty::SMALL)
                                .color(t.muted),
                        ),
                )
                .child(stepper),
        )
        .child(actions)
        .child(
            text(format!(
                "Saved privately in {root}/account.json; cookies only go to YouTube."
            ))
            .font(ty::SMALL)
            .color(t.faint)
            .wrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_accepts_optional_prefix() {
        assert_eq!(
            clean_header("Cookie: SID=a; HSID=b").as_deref(),
            Some("SID=a; HSID=b")
        );
        assert_eq!(clean_header("  SID=a ").as_deref(), Some("SID=a"));
        assert_eq!(clean_header("nothing here"), None);
        assert_eq!(clean_header("=x"), None);
        assert_eq!(clean_header(""), None);
    }

    #[test]
    fn labels_and_profile_names() {
        assert_eq!(browser_label("brave-origin"), "Brave Origin");
        assert_eq!(browser_label("zen"), "Zen");
        assert_eq!(
            profile_name(std::path::Path::new("/x/Brave/Default")),
            "Default"
        );
        assert_eq!(
            profile_name(std::path::Path::new("/x/Brave/Profile 2/Network/Cookies")),
            "Profile 2"
        );
    }

    #[test]
    fn cookie_file_limits() {
        let dir = std::env::temp_dir().join(format!("vc-acct-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.txt");
        std::fs::write(&ok, "# Netscape HTTP Cookie File\n").unwrap();
        assert!(read_cookie_file(&ok).is_ok());
        let big = dir.join("big.txt");
        std::fs::write(&big, vec![b'a'; (MAX_COOKIE_BYTES + 1) as usize]).unwrap();
        assert!(read_cookie_file(&big).is_err());
        assert!(read_cookie_file(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
