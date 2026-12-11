//! HTTP side of dcbot (axum). DC1 serves only `/healthz` and a placeholder page; the
//! dashboard (OAuth, guild pages, SSE) arrives in DC8.

pub mod client_ip;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, header};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use serde_json::json;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::state::Health;

pub const CSP: &str = "default-src 'self'; base-uri 'none'; form-action 'self'; \
                       object-src 'none'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct WebState {
    pub health: Arc<Health>,
    pub trusted_proxies: Arc<[IpAddr]>,
    /// Send HSTS (only when the public URL is https).
    pub hsts: bool,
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
        .route("/", get(index))
        .route("/healthz", get(healthz))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            client_ip::layer,
        ))
        .with_state(state)
        .layer(TraceLayer::new_for_http());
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

async fn index() -> Html<&'static str> {
    Html(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>dcbot</title></head><body><main><h1>dcbot</h1>\
         <p>The dashboard is not available yet.</p></main></body></html>",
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
