use super::client_ip::ClientIp;
use super::*;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn state(hsts: bool) -> WebState {
    WebState {
        health: Arc::new(Health::default()),
        trusted_proxies: Arc::from(vec!["192.0.2.5".parse::<IpAddr>().unwrap()]),
        hsts,
    }
}

async fn get_path(router: Router, path: &str) -> axum::response::Response {
    router
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn healthz_reports_gateway_state() {
    let state = state(false);
    let response = get_path(router(state.clone()), "/healthz").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({ "ok": true, "voice": "degraded", "golive": "down" })
    );

    state.health.set_gateway_connected(true);
    let response = get_path(router(state.clone()), "/healthz").await;
    assert_eq!(
        body_json(response).await,
        json!({ "ok": true, "voice": "ok", "golive": "down" })
    );

    // A guild's voice watchdog recovering or failing degrades voice, without naming the guild.
    state.health.set_voice_guild_degraded(true);
    let response = get_path(router(state.clone()), "/healthz").await;
    assert_eq!(
        body_json(response).await,
        json!({ "ok": true, "voice": "degraded", "golive": "down" })
    );
    state.health.set_voice_guild_degraded(false);
    let response = get_path(router(state.clone()), "/healthz").await;
    assert_eq!(body_json(response).await["voice"], "ok");
}

#[tokio::test]
async fn security_headers_on_every_response() {
    for path in ["/", "/healthz", "/no-such-page"] {
        let response = get_path(router(state(false)), path).await;
        let h = response.headers();
        let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.starts_with("default-src 'self'"), "{path}: {csp}");
        assert!(csp.contains("frame-ancestors 'none'"), "{path}: {csp}");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{path}");
        assert_eq!(h[header::REFERRER_POLICY], "same-origin", "{path}");
        assert_eq!(h[header::X_FRAME_OPTIONS], "DENY", "{path}");
        assert!(h.get(header::STRICT_TRANSPORT_SECURITY).is_none(), "{path}");
    }
    let response = get_path(router(state(true)), "/").await;
    assert!(
        response.headers()[header::STRICT_TRANSPORT_SECURITY]
            .to_str()
            .unwrap()
            .starts_with("max-age=")
    );
}

#[tokio::test]
async fn placeholder_page_is_html_without_inline_script() {
    let response = get_path(router(state(false)), "/").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let html = std::str::from_utf8(&bytes).unwrap();
    assert!(html.contains("<title>dcbot</title>"));
    assert!(!html.contains("<script") && !html.contains("style="));
}

#[tokio::test]
async fn middleware_applies_forwarded_for_only_from_the_proxy() {
    let state = state(false);
    let app =
        Router::new()
            .route(
                "/ip",
                get(
                    |axum::Extension(ClientIp(ip)): axum::Extension<ClientIp>| async move {
                        ip.to_string()
                    },
                ),
            )
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                client_ip::layer,
            ))
            .with_state(state);
    let ask = |peer: &str| {
        let mut req = Request::get("/ip")
            .header("x-forwarded-for", "203.0.113.9")
            .body(Body::empty())
            .unwrap();
        let addr: SocketAddr = format!("{peer}:40000").parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        let app = app.clone();
        async move {
            let response = app.oneshot(req).await.unwrap();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            String::from_utf8(bytes.to_vec()).unwrap()
        }
    };
    assert_eq!(ask("192.0.2.5").await, "203.0.113.9");
    assert_eq!(ask("198.51.100.7").await, "198.51.100.7");
}
