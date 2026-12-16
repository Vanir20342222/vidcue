//! Discord login for the dashboard: OAuth2 authorization code with PKCE (S256), scope
//! `identify` only. Membership and roles come from the bot's own view of each guild, so the
//! dashboard never asks for the user's guild list. The access token is revoked right after
//! the profile is read; the browser keeps only a random session cookie (stored hashed).

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use data_encoding::BASE64URL_NOPAD;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::WebState;
use crate::config::Secret;
use crate::db::web::{self as dbw, NewSession, Pending, Session, User};

pub const SESSION_COOKIE: &str = "__Host-dcb_session";
pub const OAUTH_COOKIE: &str = "__Host-dcb_oauth";
const PENDING_S: i64 = 600;

/// Where and how to talk to Discord's OAuth endpoints (overridable in tests).
pub struct OAuth {
    pub client_id: u64,
    pub secret: Option<Secret>,
    pub redirect_uri: String,
    pub authorize_url: String,
    pub api_base: String,
    pub http: reqwest::Client,
}

impl OAuth {
    pub fn discord(
        client_id: u64,
        secret: Option<Secret>,
        public_url: &url::Url,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            client_id,
            secret,
            redirect_uri: format!(
                "{}/auth/callback",
                public_url.as_str().trim_end_matches('/')
            ),
            authorize_url: "https://discord.com/oauth2/authorize".into(),
            api_base: "https://discord.com/api/v10".into(),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    BASE64URL_NOPAD.encode(&bytes)
}

pub fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub fn pkce_challenge(verifier: &str) -> String {
    BASE64URL_NOPAD.encode(&Sha256::digest(verifier.as_bytes()))
}

/// Constant-time comparison for state and CSRF tokens.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Only same-site absolute paths survive as a post-login target.
pub fn safe_next(next: Option<&str>) -> String {
    match next {
        Some(p)
            if p.starts_with('/')
                && !p.starts_with("//")
                && !p.contains('\\')
                && !p.chars().any(char::is_control)
                && p.len() <= 200 =>
        {
            p.to_owned()
        }
        _ => "/".to_owned(),
    }
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}

fn set_cookie(name: &str, value: &str, max_age: i64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={max_age}"
    ))
    .expect("cookie values are base64url")
}

/// The signed-in user for this request, if any.
pub async fn current(state: &WebState, headers: &HeaderMap) -> Option<Session> {
    let token = cookie(headers, SESSION_COOKIE)?.to_owned();
    let token_hash = hash(&token);
    state
        .store
        .call(move |conn| dbw::session(conn, &token_hash, dbw::now_s()))
        .await
        .ok()
        .flatten()
}

/// Cross-site request checks for state-changing requests: a matching CSRF header and, when
/// the browser sends them, a same-origin `Origin` and no cross-site `Sec-Fetch-Site`.
pub fn csrf_ok(state: &WebState, headers: &HeaderMap, session: &Session) -> bool {
    let header_ok = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| same(v, &session.csrf));
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|o| o == &*state.origin);
    let site_ok = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_none_or(|s| s == "same-origin" || s == "none");
    header_ok && origin_ok && site_ok
}

#[derive(Deserialize)]
pub struct LoginQuery {
    next: Option<String>,
}

pub async fn login(State(state): State<WebState>, Query(q): Query<LoginQuery>) -> Response {
    if state.oauth.secret.is_none() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Login is not configured.").into_response();
    }
    let browser = random_token();
    let pending = Pending {
        state: random_token(),
        verifier: random_token(),
        next: Some(safe_next(q.next.as_deref())),
    };
    let url = format!(
        "{}?response_type=code&client_id={}&scope=identify&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=consent",
        state.oauth.authorize_url,
        state.oauth.client_id,
        urlencode(&state.oauth.redirect_uri),
        pending.state,
        pkce_challenge(&pending.verifier),
    );
    let browser_hash = hash(&browser);
    let saved = state
        .store
        .call(move |conn| dbw::put_pending(conn, &browser_hash, &pending, dbw::now_s() + PENDING_S))
        .await;
    if let Err(err) = saved {
        tracing::warn!("login start failed: {err:#}");
        return (StatusCode::INTERNAL_SERVER_ERROR, "Try again.").into_response();
    }
    let mut response = Redirect::to(&url).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        set_cookie(OAUTH_COOKIE, &browser, PENDING_S),
    );
    response
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct DiscordUser {
    id: String,
    username: String,
    global_name: Option<String>,
    avatar: Option<String>,
}

pub async fn callback(
    State(state): State<WebState>,
    ip: Option<axum::Extension<super::client_ip::ClientIp>>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let fail = |text: &'static str| {
        let mut r = (StatusCode::BAD_REQUEST, super::page::message(text, true)).into_response();
        r.headers_mut()
            .append(header::SET_COOKIE, set_cookie(OAUTH_COOKIE, "", 0));
        r
    };
    if q.error.is_some() {
        return fail("Login was cancelled.");
    }
    let (Some(code), Some(got_state), Some(browser)) = (
        q.code,
        q.state,
        cookie(&headers, OAUTH_COOKIE).map(str::to_owned),
    ) else {
        return fail("That login link is not valid any more. Start again.");
    };
    let browser_hash = hash(&browser);
    let pending = state
        .store
        .call(move |conn| dbw::take_pending(conn, &browser_hash, dbw::now_s()))
        .await
        .ok()
        .flatten();
    let Some(pending) = pending.filter(|p| same(&p.state, &got_state)) else {
        return fail("That login link is not valid any more. Start again.");
    };
    let user = match exchange(&state.oauth, &code, &pending.verifier).await {
        Ok(user) => user,
        Err(err) => {
            tracing::warn!("login failed: {err:#}");
            return fail("Discord did not confirm the login. Try again.");
        }
    };
    let token = random_token();
    let csrf = random_token();
    let token_hash = hash(&token);
    let ip = ip.map(|axum::Extension(super::client_ip::ClientIp(ip))| ip.to_string());
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect());
    let uid = user.id;
    let saved = state
        .store
        .call(move |conn| {
            let now = dbw::now_s();
            dbw::upsert_user(conn, &user, now)?;
            dbw::create_session(
                conn,
                &NewSession {
                    token_hash: &token_hash,
                    user: user.id,
                    csrf: &csrf,
                    ip,
                    user_agent: agent,
                },
                now,
            )?;
            dbw::audit(conn, None, Some(user.id), "login", &serde_json::json!({}))
        })
        .await;
    if let Err(err) = saved {
        tracing::warn!(user = uid, "session save failed: {err:#}");
        return fail("Try again.");
    }
    let mut response = Redirect::to(&safe_next(pending.next.as_deref())).into_response();
    let h = response.headers_mut();
    h.append(
        header::SET_COOKIE,
        set_cookie(SESSION_COOKIE, &token, dbw::SESSION_ABSOLUTE_S),
    );
    h.append(header::SET_COOKIE, set_cookie(OAUTH_COOKIE, "", 0));
    response
}

/// Code → access token → profile, then the token is revoked (it is never stored).
async fn exchange(oauth: &OAuth, code: &str, verifier: &str) -> anyhow::Result<User> {
    let secret = oauth
        .secret
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no client secret"))?;
    let client_id = oauth.client_id.to_string();
    let token: TokenResponse = oauth
        .http
        .post(format!("{}/oauth2/token", oauth.api_base))
        .basic_auth(&client_id, Some(secret.expose()))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", oauth.redirect_uri.as_str()),
            ("code_verifier", verifier),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let profile = oauth
        .http
        .get(format!("{}/users/@me", oauth.api_base))
        .bearer_auth(&token.access_token)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    let revoke = oauth
        .http
        .post(format!("{}/oauth2/token/revoke", oauth.api_base))
        .basic_auth(&client_id, Some(secret.expose()))
        .form(&[
            ("token", token.access_token.as_str()),
            ("token_type_hint", "access_token"),
        ])
        .send()
        .await;
    if let Err(err) = revoke {
        tracing::warn!("token revoke failed: {err}");
    }
    let me: DiscordUser = profile?.json().await?;
    Ok(User {
        id: me.id.parse()?,
        username: me.username,
        global_name: me.global_name,
        avatar: me.avatar,
    })
}

pub async fn logout(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(session) = current(&state, &headers).await {
        if !csrf_ok(&state, &headers, &session) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if let Some(token) = cookie(&headers, SESSION_COOKIE) {
            let token_hash = hash(token);
            let _ = state
                .store
                .call(move |conn| dbw::delete_session(conn, &token_hash))
                .await;
        }
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, set_cookie(SESSION_COOKIE, "", 0));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_paths_stay_on_this_site() {
        assert_eq!(
            safe_next(Some("/g/100000000000000001")),
            "/g/100000000000000001"
        );
        for bad in [
            "//evil.invalid",
            "https://evil.invalid",
            "/\\evil",
            "g/1",
            "/a\nb",
        ] {
            assert_eq!(safe_next(Some(bad)), "/", "{bad:?}");
        }
        assert_eq!(safe_next(None), "/");
    }

    #[test]
    fn pkce_matches_rfc7636_example() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn cookies_parse_and_tokens_compare() {
        let mut h = HeaderMap::new();
        h.append(
            header::COOKIE,
            HeaderValue::from_static("a=1; __Host-dcb_session=xyz"),
        );
        assert_eq!(cookie(&h, SESSION_COOKIE), Some("xyz"));
        assert_eq!(cookie(&h, "b"), None);
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd") && !same("abc", "ab"));
        assert_eq!(random_token().len(), 43);
        assert_ne!(random_token(), random_token());
    }
}
