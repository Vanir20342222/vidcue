//! HTTP status mapping shared by every source. Requests never carry cookies; the
//! client given to the resolver should be `vidcue_providers::http_client`, which
//! does not follow redirects.
use crate::LinkError;
use reqwest::{RequestBuilder, Response, header::HeaderMap};
use serde_json::Value;
use std::time::{Duration, SystemTime};

pub(crate) const BODY_LIMIT: usize = 16 * 1024 * 1024;
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(10);

pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get("retry-after")?.to_str().ok()?.trim();
    value
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
        .or_else(|| {
            httpdate::parse_http_date(value)
                .ok()
                .map(|at| at.duration_since(SystemTime::now()).unwrap_or_default())
        })
}

pub(crate) fn transport(service: &str, error: reqwest::Error) -> LinkError {
    let reason = if error.is_timeout() {
        "request timed out".to_owned()
    } else {
        error.without_url().to_string()
    };
    LinkError::Unavailable(format!("{service}: {reason}"))
}

/// Map a response status to a [`LinkError`]; 2xx returns the response.
pub(crate) fn status(service: &str, response: Response) -> Result<Response, LinkError> {
    let code = response.status().as_u16();
    match code {
        200..=299 => Ok(response),
        404 | 410 => Err(LinkError::NotFound(format!("{service} has no such item"))),
        401 | 403 => Err(LinkError::Unauthorized(format!(
            "{service} rejected the request (HTTP {code})"
        ))),
        429 => Err(LinkError::RateLimited {
            retry_after: retry_after(response.headers()).unwrap_or(DEFAULT_RETRY_AFTER),
        }),
        300..=399 => Err(LinkError::Unavailable(format!(
            "{service} answered with an unexpected redirect"
        ))),
        400 => Err(LinkError::NotFound(format!(
            "{service} did not accept this id (HTTP 400)"
        ))),
        _ => Err(LinkError::Unavailable(format!(
            "{service} returned HTTP {code}"
        ))),
    }
}

pub(crate) async fn text(service: &str, request: RequestBuilder) -> Result<String, LinkError> {
    let response = request.send().await.map_err(|e| transport(service, e))?;
    let response = status(service, response)?;
    vidcue_providers::browse::limited_text(response, BODY_LIMIT)
        .await
        .map_err(|e| LinkError::Unavailable(format!("{service}: {e}")))
}

pub(crate) async fn json(service: &str, request: RequestBuilder) -> Result<Value, LinkError> {
    let body = text(service, request).await?;
    serde_json::from_str(&body)
        .map_err(|_| LinkError::Unavailable(format!("{service} returned malformed JSON")))
}

pub(crate) fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

pub(crate) fn string_at(value: &Value, pointer: &str) -> String {
    str_at(value, pointer).unwrap_or_default().trim().to_owned()
}

/// Join a service's relative "next page" link onto the configured base, refusing
/// anything that would leave the API (absolute links keep only their path and query).
pub(crate) fn next_page(base: &str, next: &str, prefix: &str) -> Option<String> {
    let path = if let Ok(url) = url::Url::parse(next) {
        format!(
            "{}{}",
            url.path(),
            url.query().map(|q| format!("?{q}")).unwrap_or_default()
        )
    } else {
        next.to_owned()
    };
    (path.starts_with(prefix) && !path.contains("..")).then(|| format!("{base}{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_page_links_stay_on_the_configured_api() {
        assert_eq!(
            next_page(
                "http://127.0.0.1:9",
                "https://api.example.org/v1/playlists/x/items?offset=100",
                "/v1/"
            )
            .as_deref(),
            Some("http://127.0.0.1:9/v1/playlists/x/items?offset=100")
        );
        assert_eq!(
            next_page(
                "http://127.0.0.1:9",
                "/v1/catalog/us/albums/1/tracks?offset=300",
                "/v1/catalog/"
            )
            .as_deref(),
            Some("http://127.0.0.1:9/v1/catalog/us/albums/1/tracks?offset=300")
        );
        assert!(next_page("http://127.0.0.1:9", "/elsewhere", "/v1/").is_none());
        assert!(next_page("http://127.0.0.1:9", "/v1/../admin", "/v1/").is_none());
    }
}
