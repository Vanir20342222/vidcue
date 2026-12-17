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
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content">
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
<div id="app"></div>
<div id="toast" role="status"></div>
</body>
</html>"##
    ))
}

/// A small standalone page for login errors: the dashboard's backdrop (a wall of generated
/// covers, drawn by app.css) and one card. No script; `text` is escaped.
pub fn message(text: &str, error: bool) -> Html<String> {
    let text = escape(text);
    let class = if error { "msg err" } else { "msg" };
    Html(format!(
        r##"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="dark"><meta name="theme-color" content="#0b0b0f">
<title>Vidcue</title><link rel="icon" href="/static/icon.svg">
<link rel="stylesheet" href="/static/app.css?v={ASSET_VERSION}"></head>
<body><main class="stage"><div class="mosaic" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i><i></i></div>
<div class="{class}"><img class="logo sm" src="/static/icon.svg" alt="">
<span class="msg-icon"><svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path class="s" d="M12 8v5M12 16.5h.01M10.3 3.9 2.6 17.5A2 2 0 0 0 4.3 20.5h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/></svg></span>
<p>{text}</p>
<a class="btn primary lg" href="/login"><svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path class="s" d="M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4M9 17l5-5-5-5M14 12H3"/></svg>Log in again</a></div></main></body></html>"##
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
    fn message_page_escapes_text_and_has_no_script() {
        let page = super::message("<script>alert(1)</script> & 'x'", true).0;
        assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; &#39;x&#39;"));
        assert!(
            !page.contains("<script"),
            "no script at all on the message page"
        );
        assert!(!page.contains("style="), "no inline styles (CSP)");
        assert!(page.contains(r#"class="msg err""#));
    }

    #[test]
    fn escape_neutralises_markup() {
        assert_eq!(
            super::escape("<a href='x'>&"),
            "&lt;a href=&#39;x&#39;&gt;&amp;"
        );
    }
}
