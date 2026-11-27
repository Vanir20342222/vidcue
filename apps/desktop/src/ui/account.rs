//! Account: the optional YouTube/Google sign-in. Four ways to bring a session in (a browser's
//! cookies, a cookies.txt file, a pasted Cookie header, the terminal app's stored session), a
//! reload and a confirmed disconnect. Every cookie import is an explicit button press; nothing
//! here reads a browser, a file or the keyring on its own. Cookie values are never logged or
//! shown, and the paste field is cleared as soon as it is used.

use std::path::PathBuf;

use rune::tok::motion;
use rune::{Cx, El, Stagger, TextEdit, Transition, Tx, col, el, icon, row, text};
use serde_json::{Value, json};
use vidcue_services::auth::BrowserProfile;

use crate::app::{App, ToastKind};
use crate::backend::{ApiError, op};
use crate::icons as ic;
use crate::theme::{Theme, sz, ty};
use crate::ui::widgets::{Kind, button};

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
    /// "Advanced sign-in" is expanded.
    pub more: bool,
    /// The Google account picker is open.
    pub picker: bool,
    /// Who the selected Google account is, as YouTube names it (read once per change).
    pub identity: Option<Identity>,
    /// The identity request is in flight.
    pub identity_loading: bool,
    /// YouTube didn't name the account (offline, or an older session).
    pub identity_failed: bool,
}

/// The signed-in Google identity: name, @handle or email, and photo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub name: String,
    pub handle: Option<String>,
    pub photo: Option<String>,
}

impl Identity {
    pub fn from_value(v: &Value) -> Option<Self> {
        let name = v["name"].as_str().filter(|s| !s.is_empty())?.to_owned();
        let some = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        Some(Self {
            name,
            handle: some("handle"),
            photo: some("photo"),
        })
    }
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
            picker: false,
            identity: None,
            identity_loading: false,
            identity_failed: false,
        }
    }
}

pub fn enter(app: &mut App) {
    app.account.confirm_disconnect = false;
    app.account.picker = false;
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
            fetch_identity(app, false);
        }
    });
}

/// Asks YouTube who the selected account is. `announce` confirms a switch with a toast that
/// names the account now in use.
pub fn fetch_identity(app: &mut App, announce: bool) {
    if !app.account.connected {
        app.account.identity = None;
        app.account.identity_loading = false;
        app.account.identity_failed = false;
        return;
    }
    app.account.identity_loading = true;
    app.be
        .call(op("account_identity", json!({})), move |app, r, _| {
            app.account.identity_loading = false;
            let id = r.ok().as_ref().and_then(Identity::from_value);
            app.account.identity_failed = id.is_none();
            if announce {
                let who = id
                    .as_ref()
                    .map_or_else(|| slot_name(app.config.account_index), |i| i.name.clone());
                app.toast(ToastKind::Success, format!("Now using {who}"));
            }
            app.account.identity = id;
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

/// Switches the Google account slot. The settings are saved first, then YouTube is asked who
/// the new slot is, so the toast names the account actually in use.
fn set_index(app: &mut App, i: u32) {
    let i = i.min(MAX_ACCOUNT_INDEX);
    if i == app.config.account_index {
        return;
    }
    let previous = app.config.clone();
    let mut next = previous.clone();
    next.account_index = i;
    if let Err(e) = next.validate() {
        app.toast(ToastKind::Error, e.to_string());
        return;
    }
    app.apply_config(next.clone());
    app.feeds.pages.clear();
    app.account.identity = None;
    app.account.identity_loading = true;
    app.be.call(
        op("save_settings", json!({ "config": next })),
        move |app, r, _| match r {
            Ok(_) => fetch_identity(app, true),
            Err(e) => {
                app.apply_config(previous);
                app.account.identity_loading = false;
                app.toast(ToastKind::Error, format!("Settings were not saved: {e}"));
            }
        },
    );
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

/// Accounts is the first page of Settings: the settings list beside it, same template.
pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    crate::ui::settings::accounts_view(app, cx)
}

/// The page's cards, below the title the settings shell draws.
pub fn body(app: &App) -> Vec<El> {
    let t = &app.theme;
    let blocks: Vec<El> = vec![
        crate::ui::sync::section(t, "YouTube", youtube_card(app)),
        crate::ui::sync::section(t, "Vidcue Sync", sync_card(app)),
    ];
    let n = blocks.len();
    let stagger = Stagger::new(0.05);
    blocks
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            c.transition(Transition::offset(0.0, 14.0).combined(Transition::opacity()))
                .enter_delay(stagger.delay(i, n))
        })
        .collect()
}

/// A Google account slot as people see it: "Account 1" is the browser's first.
pub fn slot_name(i: u32) -> String {
    format!("Account {}", i + 1)
}

/// The head of a service card: glyph tile, the state, and what the service unlocks. The
/// service's name is the section label above the card.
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
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(el().size(8.0, 8.0).radius(4.0).fill(if on {
                            t.success
                        } else {
                            t.faint
                        }))
                        .child(text(status.to_owned()).font(ty::H3).color(t.text)),
                )
                .child(
                    text(unlocks.to_owned())
                        .font(ty::BODY)
                        .color(t.muted)
                        .wrap(),
                ),
        )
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
    c.child(advanced(app, busy))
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
    panel(t, "acct-sync")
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
        .child(crate::ui::sync::account_section(app))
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

/// Collapsed by default, at the foot of the card: every way in besides Google's own page
/// (browser cookies, a cookie file, a pasted header, an earlier Vidcue session) and where the
/// session is kept.
fn advanced(app: &App, busy: bool) -> El {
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
        .checked(open)
        .label(if open {
            "Hide advanced sign-in"
        } else {
            "Advanced sign-in"
        })
        .on_press(|s: &mut App| s.account.more = !s.account.more)
        .child(icon(&ic::KEY, 18.0).color(t.muted))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .child(text("Advanced sign-in").font(ty::BODY_STRONG).color(t.text))
                .child(
                    text("Use your browser's session, a cookie file or an earlier Vidcue session")
                        .font(ty::SMALL)
                        .color(t.muted)
                        .truncate(),
                ),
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
            .child(slot_row(app, busy))
            .child(file_row(t, busy))
            .child(header_row(app, busy))
            .child(terminal_row(t, busy))
            .child(
                text("The session stays on this computer and is only sent to YouTube.")
                    .font(ty::SMALL)
                    .color(t.faint)
                    .px(4.0)
                    .pt(4.0)
                    .wrap(),
            );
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
        "A cookies.txt saved by a browser extension",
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
        .placeholder(
            "Paste cookies copied from your browser's developer tools",
            t.faint,
        )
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
        "Earlier Vidcue session",
        "Reuse the sign-in from Vidcue's terminal app on this computer",
        dim(
            button(t, "Use", None, Kind::Secondary)
                .key("use-terminal")
                .label("Use terminal session")
                .on_press(|s: &mut App| use_terminal_session(s)),
            busy,
        ),
    )
}

/// Signed in: which Google account, reload, and a confirmed disconnect.
fn session_block(app: &App, busy: bool) -> El {
    let t = &app.theme;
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
    col()
        .key("m-session")
        .w_full()
        .gap(16.0)
        .child(el().w_full().h(1.0).fill(t.hairline))
        .child(identity_row(app))
        .child(account_picker(app))
        .child(actions)
}

/// The identity's photo, else its initial on the accent tint (a person glyph while unknown).
fn identity_avatar(app: &App, id: Option<&Identity>, d: f32) -> El {
    let t = &app.theme;
    let mut a = el()
        .size(d, d)
        .radius(d / 2.0)
        .clip_rounded(d / 2.0)
        .fill(t.accent_soft)
        .center();
    let photo = id
        .and_then(|i| i.photo.as_deref())
        .and_then(|u| app.images.get(u, crate::images::Size::AVATAR));
    if let Some(img) = photo {
        return a.child(
            el().w_full()
                .h_full()
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fill),
        );
    }
    a = match id.and_then(|i| i.name.chars().next()) {
        Some(c) => a.child(
            text(c.to_uppercase().collect::<String>())
                .font(ty::H3)
                .color(t.accent),
        ),
        None => a.child(icon(&ic::USER, d * 0.45).color(t.accent)),
    };
    a
}

/// Who is signed in: avatar, name and @handle as YouTube names them, plus "Switch account".
/// While YouTube hasn't answered (or can't), it says so in one line instead of guessing.
fn identity_row(app: &App) -> El {
    let t = &app.theme;
    let a = &app.account;
    let slot = slot_name(app.config.account_index);
    let (name, detail) = match (&a.identity, a.identity_loading, a.identity_failed) {
        (Some(i), _, _) => (
            i.name.clone(),
            i.handle.clone().unwrap_or_else(|| "Google account".into()),
        ),
        (None, true, _) => ("Checking your account…".into(), slot.clone()),
        (None, _, true) => (
            slot.clone(),
            "YouTube didn't share this account's name. Reload to try again.".into(),
        ),
        (None, _, _) => (slot.clone(), "Google account".into()),
    };
    let open = a.picker;
    let switch = button(
        t,
        "Switch account",
        Some(if open { &ic::UP } else { &ic::DOWN }),
        Kind::Secondary,
    )
    .key("acct-picker")
    .checked(open)
    .label(if open {
        "Close the account list"
    } else {
        "Switch Google account"
    })
    .on_press(|s: &mut App| s.account.picker = !s.account.picker);
    row()
        .key("acct-identity")
        .w_full()
        .gap(16.0)
        .center_y()
        .role("status")
        .label(format!("Signed in to YouTube as {name}"))
        .child(identity_avatar(app, a.identity.as_ref(), 56.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(text(name).font(ty::H3).color(t.text).truncate())
                .child(text(detail).font(ty::SMALL).color(t.muted).wrap()),
        )
        .child(switch)
}

/// "Switch account": the account in use (checked) and a way to bring in another one. YouTube
/// only names the selected account, so other browser slots live under Advanced sign-in.
fn account_picker(app: &App) -> El {
    let t = &app.theme;
    if !app.account.picker {
        return el().key("acct-picker-none");
    }
    let busy = app.account.busy.is_some();
    let a = &app.account;
    let current_name = a
        .identity
        .as_ref()
        .map_or_else(|| slot_name(app.config.account_index), |i| i.name.clone());
    let current_detail = a
        .identity
        .as_ref()
        .and_then(|i| i.handle.clone())
        .unwrap_or_else(|| "In use now".into());
    let option = |key: &str, lead: El, title: String, detail: String| {
        row()
            .key(key.to_owned())
            .w_full()
            .h(60.0)
            .px(12.0)
            .gap(14.0)
            .center_y()
            .radius(sz::R_MD)
            .child(lead)
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(1.0)
                    .child(text(title).font(ty::BODY_STRONG).color(t.text).truncate())
                    .child(text(detail).font(ty::SMALL).color(t.muted).truncate()),
            )
    };
    let current = option(
        "acct-current",
        identity_avatar(app, a.identity.as_ref(), 36.0),
        current_name.clone(),
        current_detail,
    )
    .fill(t.accent_soft)
    .role("option")
    .checked(true)
    .label(format!("{current_name}, in use"))
    .child(icon(&ic::CHECK, 18.0).color(t.accent));
    let another = dim(
        option(
            "acct-another",
            el().size(36.0, 36.0)
                .radius(18.0)
                .fill(t.raised)
                .center()
                .child(icon(&ic::PLUS, 18.0).color(t.text)),
            "Use another Google account".into(),
            "Sign in with Google in a Vidcue window".into(),
        )
        .hover(t.hover)
        .motion(motion::SNAP)
        .role("option")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .label("Use another Google account")
        .on_press(|s: &mut App| {
            s.account.picker = false;
            sign_in_with_google(s);
        }),
        busy,
    );
    col()
        .key("acct-picker-list")
        .w_full()
        .padding(6.0)
        .gap(2.0)
        .radius(sz::R_PANEL)
        .fill(t.raised)
        .border(1.0, t.hairline)
        .role("listbox")
        .focus_group()
        .child(current)
        .child(another)
        .transition(Transition::opacity())
}

/// Advanced: which of a browser's signed-in Google accounts to use, by its position there.
fn slot_row(app: &App, busy: bool) -> El {
    let t = &app.theme;
    let idx = app.config.account_index;
    let step = |key: &str, glyph: &'static rune::Icon, label: &str, to: Option<u32>| {
        let b = el()
            .key(key.to_owned())
            .size(32.0, 32.0)
            .radius(16.0)
            .center()
            .role("button")
            .label(label.to_owned())
            .child(icon(glyph, 16.0).color(if to.is_some() { t.text } else { t.faint }));
        match to {
            Some(i) if !busy => b
                .hover(t.hover)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| set_index(s, i)),
            _ => b.opacity(0.5),
        }
    };
    let control = row()
        .key("acct-slot")
        .gap(4.0)
        .center_y()
        .child(step(
            "acct-slot-prev",
            &ic::BACK,
            "Previous account",
            idx.checked_sub(1),
        ))
        .child(
            text(slot_name(idx))
                .font(ty::BODY_STRONG.features("'tnum' 1"))
                .color(t.text)
                .w(92.0)
                .align(rune::Align::Center),
        )
        .child(step(
            "acct-slot-next",
            &ic::FORWARD,
            "Next account",
            (idx < MAX_ACCOUNT_INDEX).then_some(idx + 1),
        ));
    method_row(
        t,
        "m-slot".into(),
        &ic::USER,
        "Account in a shared browser",
        "Signed in to several Google accounts? Pick yours by its place in the browser's list",
        control,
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
