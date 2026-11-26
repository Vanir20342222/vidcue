//! Page-level failure states: offline, sign-in needed, YouTube refusing, or a plain failure.
//! Each is a centred glyph, one plain-language line and a primary action. The provider's own
//! text never leads; it waits behind "Details" for whoever wants it.

use rune::{Icon, col, el, icon, row, text};

use crate::app::{App, FeedRoute, Route};
use crate::backend::ApiError;
use crate::feed;
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets::{Kind, button};

/// A wifi glyph with a slash through it, for "you're offline".
pub static WIFI_OFF: Icon = Icon {
    name: "wifi-off",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8.8a15 15 0 0 1 4.2-2.6"/><path d="M10.7 5.1A15 15 0 0 1 22 8.8"/><path d="M5 12.6a10 10 0 0 1 5.2-2.6"/><path d="M16.9 11.2a10 10 0 0 1 2.1 1.4"/><path d="M8.5 16.4a5 5 0 0 1 7 0"/><path d="M12 20h.01"/><path d="M3 3l18 18"/></g>"#,
};

/// What went wrong, as far as the person reading the page is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Account,
    Refused,
    Other,
}

/// Sorts an engine error into the four cases the page can explain.
pub fn classify(e: &ApiError) -> Failure {
    if e.needs_account() || e.code == "anonymous_home_empty" {
        return Failure::Account;
    }
    if e.code == "provider_rejected" {
        return Failure::Refused;
    }
    let m = e.message.to_ascii_lowercase();
    let offline = [
        "error sending request",
        "dns",
        "failed to lookup",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "no route to host",
        "timed out",
        "offline",
        "tcp connect",
    ];
    if offline.iter().any(|k| m.contains(k)) {
        Failure::Offline
    } else {
        Failure::Other
    }
}

fn copy(f: Failure, e: &ApiError) -> (&'static Icon, &'static str, String) {
    match f {
        Failure::Offline => (
            &WIFI_OFF,
            "You're offline",
            "Check your connection. Downloads still play.".into(),
        ),
        Failure::Account if e.code == "anonymous_home_empty" => (
            &ic::USER,
            "Sign in for your feed",
            "YouTube has no picks for signed-out visitors right now.".into(),
        ),
        Failure::Account => (
            &ic::USER,
            "Sign in to see this",
            "This page comes from your YouTube account.".into(),
        ),
        Failure::Refused => (
            &ic::GAUGE,
            "YouTube is slowing us down",
            match e.retry_after_ms {
                Some(ms) => format!("Try again in about {} s.", (ms / 1000).max(1)),
                None => "Wait a moment, then try again.".into(),
            },
        ),
        Failure::Other => (
            &ic::WARNING,
            "This page didn't load",
            "Something went wrong on the way. Trying again usually works.".into(),
        ),
    }
}

/// The failure state for a feed page, with Retry (and Sign in when that is the fix).
pub fn feed_error(app: &App, route: &FeedRoute, e: &ApiError) -> El {
    let t = &app.theme;
    let f = classify(e);
    let (glyph, title, body) = copy(f, e);
    let tint = match f {
        Failure::Other => t.error,
        _ => t.accent,
    };
    let r = route.clone();
    let retry = button(t, "Try again", Some(&ic::REFRESH), Kind::Primary)
        .key("feed-retry")
        .on_press(move |s: &mut App| feed::ensure(s, &r, true));
    let mut actions = row().gap(10.0).pt(10.0).center_y();
    if f == Failure::Account {
        actions = actions
            .child(
                button(t, "Sign in", Some(&ic::USER), Kind::Primary)
                    .key("feed-sign-in")
                    .on_press(|s: &mut App| s.go_root(Route::Account)),
            )
            .child(
                button(t, "Try again", Some(&ic::REFRESH), Kind::Secondary).on_press({
                    let r = route.clone();
                    move |s: &mut App| feed::ensure(s, &r, true)
                }),
            );
    } else if f == Failure::Offline {
        actions = actions.child(retry).child(
            button(t, "Downloads", Some(&ic::DOWNLOAD), Kind::Secondary)
                .key("feed-downloads")
                .on_press(|s: &mut App| s.go_root(Route::Downloads)),
        );
    } else {
        actions = actions.child(retry);
    }
    let details_key = format!("err-details:{}", route.key());
    let open = app.scratch.contains_key(&details_key);
    let mut c = col()
        .key("feed-error")
        .w_full()
        .pt(72.0)
        .pb(48.0)
        .gap(12.0)
        .center()
        .child(
            el().size(88.0, 88.0)
                .radius(44.0)
                .fill(tint.alpha(0.14))
                .center()
                .child(icon(glyph, 38.0).color(tint)),
        )
        .child(text(title).font(ty::H2).color(t.text).pt(8.0))
        .child(
            text(body)
                .font(ty::BODY)
                .color(t.muted)
                .max_w(440.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .child(actions);
    if f != Failure::Account && !e.message.is_empty() {
        let k = details_key.clone();
        c = c.child(
            row()
                .key("feed-error-details")
                .gap(6.0)
                .pt(8.0)
                .center_y()
                .role("button")
                .label(if open { "Hide details" } else { "Details" })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App| {
                    if s.scratch.remove(&k).is_none() {
                        s.scratch.insert(k.clone(), String::new());
                    }
                })
                .child(
                    text(if open { "Hide details" } else { "Details" })
                        .font(ty::SMALL_STRONG)
                        .color(t.faint),
                )
                .child(icon(if open { &ic::UP } else { &ic::DOWN }, 12.0).color(t.faint)),
        );
        if open {
            c = c.child(
                el().max_w(520.0)
                    .px(14.0)
                    .py(10.0)
                    .radius(sz::R_MD)
                    .fill(t.surface)
                    .border(1.0, t.hairline)
                    .child(
                        text(&e.message)
                            .font(ty::SMALL)
                            .color(t.muted)
                            .wrap()
                            .selectable(true),
                    ),
            );
        }
    }
    c
}

use rune::El;

#[cfg(test)]
mod tests {
    use super::*;

    fn err(code: &'static str, message: &str) -> ApiError {
        ApiError {
            code,
            message: message.into(),
            retry_after_ms: None,
        }
    }

    #[test]
    fn failures_are_sorted_by_what_fixes_them() {
        assert_eq!(
            classify(&err(
                "provider_error",
                "error sending request for url (https://www.youtube.com/): dns error"
            )),
            Failure::Offline
        );
        assert_eq!(classify(&err("auth_required", "x")), Failure::Account);
        assert_eq!(
            classify(&err("provider_rejected", "HTTP 429")),
            Failure::Refused
        );
        assert_eq!(classify(&err("provider_error", "bad JSON")), Failure::Other);
    }
}
