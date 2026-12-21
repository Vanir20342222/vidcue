use super::client_ip::ClientIp;
use super::*;
use crate::config::Config;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

const GUILD: u64 = 100000000000000001;

fn config(hsts: bool) -> Arc<Config> {
    let url = if hsts {
        "https://dcbot.example.org"
    } else {
        "http://dcbot.example.org"
    };
    let vars = [
        ("DCBOT_PUBLIC_URL", url.to_owned()),
        ("DCBOT_DISCORD_CLIENT_ID", "100000000000000009".to_owned()),
        ("DCBOT_GUILD_ALLOWLIST", GUILD.to_string()),
        ("DCBOT_TRUSTED_PROXIES", "192.0.2.5".to_owned()),
    ];
    Arc::new(
        Config::from_lookup(|k| {
            vars.iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| v.clone())
        })
        .unwrap(),
    )
}

fn oauth(api: &str, secret: bool) -> auth::OAuth {
    let mut o = auth::OAuth::discord(
        100000000000000009,
        secret.then(|| crate::config::Secret::new("test-secret")),
        &url::Url::parse("https://dcbot.example.org").unwrap(),
    )
    .unwrap();
    o.api_base = api.to_owned();
    o.authorize_url = format!("{api}/authorize");
    o
}

fn state_with(hsts: bool, oauth: auth::OAuth) -> WebState {
    WebState::new(
        Arc::new(Health::default()),
        tokio::sync::watch::channel(false).1,
        config(hsts),
        crate::db::Store::in_memory(),
        access::LinkCell::default(),
        oauth,
    )
}

fn state(hsts: bool) -> WebState {
    state_with(hsts, oauth("http://discord.invalid", true))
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
async fn pages_are_one_shell_without_inline_script() {
    for path in [
        "/",
        "/g/100000000000000001",
        "/g/100000000000000001/settings",
        "/g/100000000000000001/stats",
    ] {
        let response = get_path(router(state(false)), path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains("<title>Vidcue</title>"));
        assert!(html.contains(r#"<script type="module" src="/static/app.js"#));
        assert!(
            !html.contains("<script>") && !html.contains("style="),
            "no inline code"
        );
    }
    for (path, kind) in [
        ("/static/app.js", "text/javascript"),
        ("/static/app.css", "text/css"),
        ("/static/icon.svg", "image/svg+xml"),
        ("/static/manifest.webmanifest", "application/manifest+json"),
        ("/static/icon-192.png", "image/png"),
        ("/static/icon-512.png", "image/png"),
    ] {
        let response = get_path(router(state(false)), path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with(kind)
        );
    }
}

#[tokio::test]
async fn api_needs_a_session_and_writes_need_csrf() {
    let st = state(false);
    for path in [
        "/api/me",
        "/api/g/100000000000000001/state",
        "/api/g/100000000000000001/settings",
        "/api/g/100000000000000001/playlists",
        "/api/g/100000000000000001/playlists/1",
        "/api/g/100000000000000001/stats?range=365d&tz=60",
    ] {
        let response = get_path(router(st.clone()), path).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    // A session: reads work up to the guild checks, writes need the CSRF header.
    let token = "session-token-for-tests";
    let user = crate::db::web::User {
        id: 100000000000000002,
        username: "tester".into(),
        global_name: None,
        avatar: None,
    };
    let hash = auth::hash(token);
    st.store
        .call(move |conn| {
            let now = crate::db::web::now_s();
            crate::db::web::upsert_user(conn, &user, now)?;
            crate::db::web::create_session(
                conn,
                &crate::db::web::NewSession {
                    token_hash: &hash,
                    user: user.id,
                    csrf: "csrf-1",
                    ip: None,
                    user_agent: None,
                },
                now,
            )
        })
        .await
        .unwrap();
    let cookie = format!("{}={token}", auth::SESSION_COOKIE);
    let get = |path: &str| {
        Request::get(path)
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap()
    };
    let me = router(st.clone()).oneshot(get("/api/me")).await.unwrap();
    assert_eq!(me.status(), StatusCode::OK);
    let me = body_json(me).await;
    assert_eq!(
        (me["user"]["name"].as_str(), me["csrf"].as_str()),
        (Some("tester"), Some("csrf-1"))
    );
    // Not allowlisted: 404. Allowlisted but the bot has not connected yet: 503.
    let other = router(st.clone())
        .oneshot(get("/api/g/100000000000000099/state"))
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
    let ours = router(st.clone())
        .oneshot(get("/api/g/100000000000000001/state"))
        .await
        .unwrap();
    assert_eq!(ours.status(), StatusCode::SERVICE_UNAVAILABLE);
    let post = |csrf: Option<&str>, origin: Option<&str>| {
        let mut r = Request::post("/api/g/100000000000000001/op")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(c) = csrf {
            r = r.header("x-csrf-token", c);
        }
        if let Some(o) = origin {
            r = r.header(header::ORIGIN, o);
        }
        r.body(Body::from(r#"{"action":"pause"}"#)).unwrap()
    };
    for (csrf, origin) in [
        (None, None),
        (Some("wrong"), None),
        (Some("csrf-1"), Some("https://evil.invalid")),
    ] {
        let r = router(st.clone())
            .oneshot(post(csrf, origin))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{csrf:?} {origin:?}");
    }
    let r = router(st.clone())
        .oneshot(post(Some("csrf-1"), Some("http://dcbot.example.org")))
        .await
        .unwrap();
    assert_eq!(
        r.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "passes CSRF, bot not connected"
    );
    // Playlist writes take the same CSRF check.
    let create = Request::post("/api/g/100000000000000001/playlists")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"name":"x","from":"empty"}"#))
        .unwrap();
    let r = router(st.clone()).oneshot(create).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::FORBIDDEN,
        "playlist create without CSRF"
    );
    let reorder = Request::post("/api/g/100000000000000001/playlists/1/move")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"item":1,"before":null}"#))
        .unwrap();
    let r = router(st.clone()).oneshot(reorder).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::FORBIDDEN,
        "playlist reorder without CSRF"
    );
    let refresh = Request::post("/api/g/100000000000000001/playlists/1/refresh")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let r = router(st.clone()).oneshot(refresh).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::FORBIDDEN,
        "playlist refresh without CSRF"
    );
    // Playlist rows are addressed by item id; the old position shape is refused outright
    // rather than read as a position that could point at another song.
    for (path, body) in [
        ("move", r#"{"from":0,"to":1}"#),
        ("remove", r#"{"index":0}"#),
    ] {
        let old = Request::post(format!("/api/g/100000000000000001/playlists/1/{path}"))
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        let r = router(st.clone()).oneshot(old).await.unwrap();
        assert_eq!(
            r.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "playlist {path} by position"
        );
    }
}

fn set_cookies(response: &axum::response::Response) -> Vec<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect()
}

fn cookie_value(cookies: &[String], name: &str) -> Option<String> {
    cookies.iter().find_map(|c| {
        c.split(';')
            .next()?
            .split_once('=')
            .filter(|(k, v)| *k == name && !v.is_empty())
            .map(|(_, v)| v.to_owned())
    })
}

#[tokio::test]
async fn login_round_trip_with_pkce_creates_a_session_and_revokes_the_token() {
    let (api, seen) = crate::test_http::serve(|req| {
        let line = req.lines().next().unwrap_or_default();
        if line.starts_with("POST /oauth2/token/revoke") {
            (200, b"{}".to_vec())
        } else if line.starts_with("POST /oauth2/token") {
            (200, br#"{"access_token":"access-for-tests","token_type":"Bearer"}"#.to_vec())
        } else if line.starts_with("GET /users/@me") {
            (200, br#"{"id":"100000000000000002","username":"tester","global_name":"Tester","avatar":null}"#.to_vec())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let st = state_with(true, oauth(&api, true));
    let start = get_path(router(st.clone()), "/login?next=/g/100000000000000001").await;
    assert!(start.status().is_redirection());
    let location = start.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(location.starts_with(&format!("{api}/authorize?")));
    assert!(location.contains("&prompt=consent"));
    assert!(
        location.contains("scope=identify&") && location.contains("code_challenge_method=S256")
    );
    let browser = cookie_value(&set_cookies(&start), auth::OAUTH_COOKIE).unwrap();
    let state_param = location
        .split("&state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    let callback = |state_value: &str, cookie: &str| {
        Request::get(format!("/auth/callback?code=code-1&state={state_value}"))
            .header(header::COOKIE, format!("{}={cookie}", auth::OAUTH_COOKIE))
            .body(Body::empty())
            .unwrap()
    };
    let bad = router(st.clone())
        .oneshot(callback("forged", &browser))
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "wrong state");
    // The pending login was consumed by the failed attempt: start again.
    let start = get_path(router(st.clone()), "/login?next=/g/100000000000000001").await;
    let location = start.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let browser = cookie_value(&set_cookies(&start), auth::OAUTH_COOKIE).unwrap();
    let state_param2 = location
        .split("&state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    assert_ne!(state_param, state_param2);
    let done = router(st.clone())
        .oneshot(callback(state_param2, &browser))
        .await
        .unwrap();
    assert!(done.status().is_redirection(), "{:?}", done.status());
    assert_eq!(done.headers()[header::LOCATION], "/g/100000000000000001");
    let cookies = set_cookies(&done);
    let session = cookie_value(&cookies, auth::SESSION_COOKIE).unwrap();
    assert!(cookies.iter().any(|c| c.starts_with(auth::SESSION_COOKIE)
        && c.contains("HttpOnly")
        && c.contains("Secure")));
    let me = router(st.clone())
        .oneshot(
            Request::get("/api/me")
                .header(
                    header::COOKIE,
                    format!("{}={session}", auth::SESSION_COOKIE),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(me).await["user"]["name"], "Tester");
    let requests = seen.lock().unwrap().clone();
    let token_req = requests
        .iter()
        .find(|r| r.starts_with("POST /oauth2/token "))
        .unwrap();
    assert!(token_req.to_lowercase().contains("authorization: basic"));
    assert!(
        requests
            .iter()
            .any(|r| r.starts_with("POST /oauth2/token/revoke")),
        "token revoked"
    );
    // A replayed callback is refused (single-use pending login).
    let replay = router(st)
        .oneshot(callback(state_param2, &browser))
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn login_is_unavailable_without_a_client_secret() {
    let st = state_with(true, oauth("http://discord.invalid", false));
    assert_eq!(
        get_path(router(st), "/login").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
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
