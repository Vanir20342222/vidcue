//! HTTP side of dcbot (axum): `/healthz` and the dashboard (Discord login, live player,
//! search, queue, uploads and settings for each allowlisted guild).

// Handlers return `axum::response::Response` as their error type: it is the response the
// client gets, and boxing it would only add noise to every handler.
pub mod access;
#[allow(clippy::result_large_err)]
pub mod api;
pub mod auth;
pub mod client_ip;
pub mod page;
#[allow(clippy::result_large_err)]
pub mod playlists;
#[allow(clippy::result_large_err)]
pub mod upload;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde_json::json;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::db::Store;
use crate::discord::ratelimit::SearchLimiter;
use crate::state::Health;

/// Artwork comes from YouTube's and Google's image hosts and Discord's CDN; nothing else
/// loads from outside.
pub const CSP: &str = "default-src 'self'; base-uri 'none'; form-action 'self'; \
                       object-src 'none'; frame-ancestors 'none'; \
                       img-src 'self' data: https://i.ytimg.com https://*.googleusercontent.com \
                       https://*.ggpht.com https://cdn.discordapp.com https://i.scdn.co \
                       https://mosaic.scdn.co https://*.spotifycdn.com https://*.mzstatic.com \
                       https://*.dzcdn.net https://*.sndcdn.com https://*.bcbits.com";

#[derive(Clone)]
pub struct WebState {
    pub health: Arc<Health>,
    pub shutdown: tokio::sync::watch::Receiver<bool>,
    pub trusted_proxies: Arc<[IpAddr]>,
    /// Send HSTS (only when the public URL is https).
    pub hsts: bool,
    pub config: Arc<Config>,
    pub store: Store,
    /// Filled by the Discord side once the gateway is ready.
    pub link: access::LinkCell,
    pub oauth: Arc<auth::OAuth>,
    pub members: Arc<access::Members>,
    pub limiter: Arc<SearchLimiter>,
    /// `scheme://host[:port]` of the public URL, for Origin checks.
    pub origin: Arc<str>,
}

impl WebState {
    pub fn new(
        health: Arc<Health>,
        shutdown: tokio::sync::watch::Receiver<bool>,
        config: Arc<Config>,
        store: Store,
        link: access::LinkCell,
        oauth: auth::OAuth,
    ) -> Self {
        Self {
            health,
            shutdown,
            trusted_proxies: config.trusted_proxies.clone().into(),
            hsts: config.public_url.scheme() == "https",
            origin: config.public_url.origin().ascii_serialization().into(),
            config,
            store,
            link,
            oauth: Arc::new(oauth),
            members: Arc::default(),
            limiter: Arc::default(),
        }
    }
}

pub fn router(state: WebState) -> Router {
    let headers: [(HeaderName, &'static str); 5] = [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            HeaderName::from_static("permissions-policy"),
            "camera=(), microphone=(), geolocation=()",
        ),
    ];
    let hsts = state.hsts;
    let mut router = Router::new()
        .route("/", get(page::shell))
        .route("/g/{guild}", get(page::shell))
        .route("/g/{guild}/{tab}", get(page::shell))
        .route("/static/app.js", get(page::app_js))
        .route("/static/app.css", get(page::app_css))
        .route("/static/icon.svg", get(page::icon))
        .route("/static/manifest.webmanifest", get(page::manifest))
        .route("/static/icon-192.png", get(page::icon_192))
        .route("/static/icon-512.png", get(page::icon_512))
        .route("/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .route("/logout", post(auth::logout))
        .route("/api/me", get(api::me))
        .route("/api/g/{guild}/state", get(api::state))
        .route(
            "/api/g/{guild}/events",
            get(api::events).layer(SetResponseHeaderLayer::overriding(
                HeaderName::from_static("x-accel-buffering"),
                HeaderValue::from_static("no"),
            )),
        )
        .route("/api/g/{guild}/op", post(api::op))
        .route("/api/g/{guild}/search", get(api::search))
        .route("/api/g/{guild}/enqueue", post(api::enqueue))
        .route("/api/g/{guild}/library", get(api::library))
        .route("/api/g/{guild}/history", get(api::history))
        .route("/api/g/{guild}/stats", get(api::stats))
        .route(
            "/api/g/{guild}/upload",
            post(upload::upload).layer(DefaultBodyLimit::max(
                upload::MAX_BYTES as usize + 64 * 1024,
            )),
        )
        .route(
            "/api/g/{guild}/playlists",
            get(playlists::list).post(playlists::create),
        )
        .route(
            "/api/g/{guild}/playlists/{id}",
            get(playlists::show).delete(playlists::delete),
        )
        .route("/api/g/{guild}/playlists/{id}/play", post(playlists::play))
        .route("/api/g/{guild}/playlists/{id}/add", post(playlists::add))
        .route("/api/g/{guild}/playlists/{id}/remove", post(playlists::remove))
        .route("/api/g/{guild}/playlists/{id}/move", post(playlists::move_item))
        .route("/api/g/{guild}/playlists/{id}/rename", post(playlists::rename))
        .route(
            "/api/g/{guild}/playlists/{id}/refresh",
            post(playlists::refresh),
        )
        .route(
            "/api/g/{guild}/settings",
            get(api::get_settings).post(api::put_settings),
        )
        .route("/healthz", get(healthz))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            client_ip::layer,
        ))
        .with_state(state)
        // OAuth callback query parameters can contain authorization codes.
        .layer(TraceLayer::new_for_http().make_span_with(|request: &axum::extract::Request| {
            tracing::debug_span!("request", method = %request.method(), path = request.uri().path())
        }));
    for (name, value) in headers {
        router = router.layer(SetResponseHeaderLayer::overriding(
            name,
            HeaderValue::from_static(value),
        ));
    }
    if hsts {
        router = router.layer(SetResponseHeaderLayer::overriding(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ));
    }
    router
}

/// Public and minimal on purpose (plan C12): Kuma reaches it through the proxy.
async fn healthz(State(state): State<WebState>) -> impl IntoResponse {
    // "degraded" when the gateway is down or any guild's voice watchdog is failing; the
    // response never says which guild.
    let voice = if state.health.voice_ok() {
        "ok"
    } else {
        "degraded"
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "ok": true, "voice": voice, "golive": "down" })),
    )
}

/// Binds the web port. Done before anything else starts, so a taken port fails startup.
pub async fn bind(addr: SocketAddr) -> anyhow::Result<tokio::net::TcpListener> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow::anyhow!("bind {addr}: {e}"))?;
    tracing::info!(bind = %addr, "web server listening");
    Ok(listener)
}

/// Serves on `listener` until `shutdown` resolves. Peer addresses feed [`client_ip`].
pub async fn serve(
    listener: tokio::net::TcpListener,
    state: WebState,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
