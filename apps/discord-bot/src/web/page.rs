//! The dashboard is one HTML shell plus a script that renders from the JSON API, so every
//! route (`/`, `/g/<id>`, `/g/<id>/settings`) serves the same page.

use axum::http::header;
use axum::response::{Html, IntoResponse, Response};

const APP_JS: &str = include_str!("../../web/app.js");
const APP_CSS: &str = include_str!("../../web/app.css");
const ICON_SVG: &str = include_str!("../../web/icon.svg");

/// Cache-busting query for the assets (they are also served with `no-cache`).
const ASSET_VERSION: &str = env!("CARGO_PKG_VERSION");

pub async fn shell() -> Html<String> {
    Html(format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="#0b0b0f">
<title>Vidcue</title>
<link rel="icon" href="/static/icon.svg">
<link rel="stylesheet" href="/static/app.css?v={ASSET_VERSION}">
<script type="module" src="/static/app.js?v={ASSET_VERSION}"></script>
</head>
<body>
<div id="wash"></div>
<div id="app" aria-live="polite"></div>
<div id="toast" role="status"></div>
</body>
</html>"##
    ))
}

/// A small standalone page for login errors.
pub fn message(text: &str, error: bool) -> Html<String> {
    let text = escape(text);
    let class = if error { "msg err" } else { "msg" };
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Vidcue</title><link rel="stylesheet" href="/static/app.css?v={ASSET_VERSION}"></head>
<body><main class="center"><div class="{class}"><p>{text}</p><a class="btn primary" href="/login">Log in again</a></div></main></body></html>"#
    ))
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn asset(kind: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

pub async fn app_js() -> Response {
    asset("text/javascript; charset=utf-8", APP_JS)
}

pub async fn app_css() -> Response {
    asset("text/css; charset=utf-8", APP_CSS)
}

pub async fn icon() -> Response {
    asset("image/svg+xml", ICON_SVG)
}

#[cfg(test)]
mod tests {
    #[test]
    fn escape_neutralises_markup() {
        assert_eq!(
            super::escape("<a href='x'>&"),
            "&lt;a href=&#39;x&#39;&gt;&amp;"
        );
    }
}
