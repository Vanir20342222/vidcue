//! The dashboard is one HTML shell plus a script that renders from the JSON API, so every
//! route (`/`, `/g/<id>`, `/g/<id>/settings`) serves the same page.

use axum::http::header;
use axum::response::{Html, IntoResponse, Response};

const APP_JS: &str = include_str!("../../web/app.js");
const APP_CSS: &str = include_str!("../../web/app.css");
const ICON_SVG: &str = include_str!("../../web/icon.svg");
const MANIFEST: &str = include_str!("../../web/manifest.webmanifest");
const ICON_192: &[u8] = include_bytes!("../../web/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../../web/icon-512.png");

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
<link rel="manifest" href="/static/manifest.webmanifest">
<link rel="apple-touch-icon" href="/static/icon-192.png">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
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

fn asset(kind: &'static str, body: impl IntoResponse) -> Response {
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

pub async fn manifest() -> Response {
    asset("application/manifest+json", MANIFEST)
}

pub async fn icon_192() -> Response {
    asset("image/png", ICON_192)
}

pub async fn icon_512() -> Response {
    asset("image/png", ICON_512)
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
