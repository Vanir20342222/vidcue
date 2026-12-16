//! Separate YouTube WEB and Music WEB_REMIX contexts; read-only InnerTube adapter.
use crate::auth::Session;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::Mutex;
use vidcue_core::{BrowseRequest, Media, MediaKind, Page, clean_text};

const MEMBERS_ONLY_NOTICE: &str = "Members-only videos are hidden.";
/// Sent on signed-out requests so EU/UK visitors are not redirected to the consent page.
const ANONYMOUS_CONSENT_COOKIE: &str = "SOCS=CAI";
/// Browse params that select a channel's Videos tab (every upload, newest first)
/// instead of its Home tab, which shows only a few featured shelves.
const CHANNEL_VIDEOS_PARAMS: &str = "EgZ2aWRlb3PyBgQKAjoA";

/// Only transient transport/service failures may trigger automatic feed recovery.
#[derive(Debug)]
pub struct FeedRetry {
    message: String,
    pub after: Duration,
}
impl FeedRetry {
    pub fn new(message: impl Into<String>, after: Duration) -> Self {
        Self {
            message: message.into(),
            after,
        }
    }
}
impl std::fmt::Display for FeedRetry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for FeedRetry {}

fn transient(error: anyhow::Error) -> anyhow::Error {
    FeedRetry::new(error.to_string(), Duration::ZERO).into()
}
fn response_status(response: &reqwest::Response, bootstrap: bool) -> Result<()> {
    let status = response.status().as_u16();
    let wait = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.parse::<u64>().ok().map(Duration::from_secs).or_else(|| {
                httpdate::parse_http_date(v)
                    .ok()
                    .map(|t| t.duration_since(SystemTime::now()).unwrap_or_default())
            })
        })
        .unwrap_or(if status == 429 {
            Duration::from_secs(60)
        } else {
            Duration::ZERO
        });
    match status {
        200..300 => Ok(()),
        408 | 425 | 429 | 500..=599 => Err(FeedRetry::new(
            if status == 429 {
                "YouTube rate limit; retrying automatically after the service cooldown".into()
            } else {
                format!("YouTube temporarily unavailable (HTTP {status})")
            },
            wait,
        )
        .into()),
        401 | 403 => bail!(
            "YouTube rejected this session/request; re-import the selected browser profile or check service access"
        ),
        _ if bootstrap => bail!(
            "YouTube bootstrap returned HTTP {status}. Check connectivity, consent, or browser session."
        ),
        _ => bail!("YouTube returned HTTP {status}"),
    }
}

#[derive(Debug)]
struct StaleContext;
impl std::fmt::Display for StaleContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YouTube rejected the refreshed client context")
    }
}
impl std::error::Error for StaleContext {}

#[derive(Clone)]
struct ClientContext {
    config: Value,
    loaded: Instant,
    initial_home: Option<Page>,
}

#[derive(Clone)]
pub struct Browser {
    client: reqwest::Client,
    session: Option<Arc<Session>>,
    account: u32,
    web: Arc<Mutex<Option<ClientContext>>>,
    music: Arc<Mutex<Option<ClientContext>>>,
    origins: [String; 2],
    pages: Arc<crate::cache::ResponseCache<Page>>,
    home_first: Arc<std::sync::Mutex<[Option<String>; 2]>>,
}
impl Browser {
    pub fn new(client: reqwest::Client, session: Option<Arc<Session>>, account: u32) -> Self {
        Self {
            client,
            session,
            account,
            pages: Arc::new(crate::cache::ResponseCache::new(64, 8 * 1024 * 1024)),
            home_first: Arc::new(std::sync::Mutex::new([None, None])),
            web: Arc::new(Mutex::new(None)),
            music: Arc::new(Mutex::new(None)),
            origins: [
                "https://www.youtube.com".into(),
                "https://music.youtube.com".into(),
            ],
        }
    }
    /// Reuse only already-loaded context; playback never waits for feed bootstrap.
    /// This identifier stays inside the same account/proxy-scoped Browser instance.
    pub fn playback_visitor(&self, music: bool) -> Option<String> {
        let caches = if music {
            [&self.music, &self.web]
        } else {
            [&self.web, &self.music]
        };
        for cache in caches {
            let Ok(guard) = cache.try_lock() else {
                continue;
            };
            if let Some(context) = guard
                .as_ref()
                .filter(|c| c.loaded.elapsed() < Duration::from_secs(1800))
                && let Some(value) = context
                    .config
                    .get("VISITOR_DATA")
                    .or_else(|| {
                        context
                            .config
                            .pointer("/INNERTUBE_CONTEXT/client/visitorData")
                    })
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty() && value.len() <= 8192)
            {
                return Some(value.to_owned());
            }
        }
        None
    }

    /// Points both clients at a loopback fixture server.
    #[cfg(test)]
    pub(crate) fn set_test_origins(&mut self, origin: &str) {
        self.origins = [origin.into(), origin.into()];
    }
    pub fn authenticated(&self) -> bool {
        self.session.is_some()
    }
    fn origin(&self, music: bool) -> &str {
        &self.origins[usize::from(music)]
    }
    fn authorized(
        &self,
        request: reqwest::RequestBuilder,
        origin: &str,
    ) -> Result<reqwest::RequestBuilder> {
        if let Some(s) = &self.session {
            let (cookie, authorization) = s.headers(origin)?;
            Ok(request
                .header("Cookie", cookie)
                .header("Authorization", authorization)
                .header("X-Goog-AuthUser", self.account.to_string()))
        } else {
            // Without a session, YouTube in the EU/UK redirects to its cookie-consent page and the
            // whole feed fails. `SOCS=CAI` records "reject all" for non-essential cookies, the
            // same answer a visitor gives on that page; it identifies no one.
            Ok(request.header("Cookie", ANONYMOUS_CONSENT_COOKIE))
        }
    }
    async fn bootstrap(&self, music: bool) -> Result<Value> {
        let cache = if music { &self.music } else { &self.web };
        let mut guard = cache.lock().await;
        if let Some(c) = &*guard
            && c.loaded.elapsed() < Duration::from_secs(30 * 60)
        {
            return Ok(c.config.clone());
        }
        let origin = self.origin(music);
        let mut start = url::Url::parse(origin)?;
        start.query_pairs_mut().append_pair("hl", "en");
        let response = crate::http::get(
            start,
            |url| {
                self.authorized(
                    self.client
                        .get(url.clone())
                        .header("Accept-Language", "en-US,en;q=0.9"),
                    origin,
                )
            },
            crate::http::Redirects::SameOrigin,
            if music { "YouTube Music" } else { "YouTube" },
        )
        .await
        .map_err(|error| {
            if error
                .downcast_ref::<crate::http::TransportError>()
                .is_some()
            {
                transient(error)
            } else {
                error
            }
        })?;
        response_status(&response, true)?;
        let text = limited_text(response, 8 * 1024 * 1024).await?;
        let config=extract_config(&text).context("YouTube did not return a supported client context; browser consent or a service change may require attention")?;
        let initial_home = if let Some(data) = extract_initial_data(&text) {
            self.check_session(&data)?;
            Some(parse_page(&data, music))
                .filter(|page| !page.items.is_empty() || page.notice.is_some())
        } else {
            None
        };
        *guard = Some(ClientContext {
            config: config.clone(),
            loaded: Instant::now(),
            initial_home,
        });
        Ok(config)
    }
    async fn invalidate(&self, music: bool) {
        *(if music { &self.music } else { &self.web }).lock().await = None;
    }
    pub(crate) async fn post(&self, music: bool, endpoint: &str, body: Value) -> Result<Value> {
        // A stale client version/visitor context can be rejected with 400/412.
        // Renew it once; never loop on authentication, consent, or rate limits.
        for attempt in 0..2 {
            let result = self.post_once(music, endpoint, body.clone()).await;
            if attempt == 0
                && result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.is::<StaleContext>())
            {
                self.invalidate(music).await;
            } else {
                return result;
            }
        }
        unreachable!()
    }
    async fn post_once(&self, music: bool, endpoint: &str, mut body: Value) -> Result<Value> {
        let config = self.bootstrap(music).await?;
        let origin = self.origin(music);
        let mut context = config
            .get("INNERTUBE_CONTEXT")
            .cloned()
            .unwrap_or_else(|| json!({"client":{}}));
        let version = config
            .get("INNERTUBE_CLIENT_VERSION")
            .and_then(Value::as_str)
            .or_else(|| {
                context
                    .pointer("/client/clientVersion")
                    .and_then(Value::as_str)
            })
            .context("Missing YouTube client version")?
            .to_owned();
        context["client"]["clientName"] = json!(if music { "WEB_REMIX" } else { "WEB" });
        context["client"]["clientVersion"] = json!(version);
        context["client"]["hl"] = json!("en");
        body["context"] = context;
        let mut request = self
            .client
            .post(format!("{origin}/youtubei/v1/{endpoint}"))
            .query(&[("prettyPrint", "false")])
            .header("Origin", origin)
            .header("X-Origin", origin)
            .header("X-Youtube-Client-Name", if music { "67" } else { "1" })
            .header("X-Youtube-Client-Version", &version);
        if let Some(key) = config.get("INNERTUBE_API_KEY").and_then(Value::as_str) {
            request = request.query(&[("key", key)]);
        }
        if let Some(visitor) = config
            .get("VISITOR_DATA")
            .or_else(|| config.pointer("/INNERTUBE_CONTEXT/client/visitorData"))
            .and_then(Value::as_str)
        {
            request = request.header("X-Goog-Visitor-Id", visitor);
        }
        let response = self
            .authorized(request, origin)?
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                transient(crate::http::request_error(
                    "YouTube API",
                    &url::Url::parse(origin).expect("validated origin"),
                    e,
                ))
            })?;
        if matches!(response.status().as_u16(), 400 | 412) {
            return Err(StaleContext.into());
        }
        response_status(&response, false)?;
        let data: Value = serde_json::from_str(&limited_text(response, 16 * 1024 * 1024).await?)
            .map_err(|_| {
                anyhow::Error::from(FeedRetry::new(
                    "YouTube returned an incomplete response",
                    Duration::from_secs(5),
                ))
            })?;
        if let Some(error) = data.get("error") {
            match error.get("code").and_then(Value::as_u64) {
                Some(400 | 412) => return Err(StaleContext.into()),
                Some(code @ (408 | 425 | 429 | 500..=599)) => {
                    return Err(FeedRetry::new(
                        format!("YouTube API temporarily unavailable ({code})"),
                        if code == 429 {
                            Duration::from_secs(60)
                        } else {
                            Duration::ZERO
                        },
                    )
                    .into());
                }
                _ => bail!(
                    "YouTube API rejected the request; check your session or this endpoint's availability"
                ),
            }
        }
        self.check_session(&data)?;
        Ok(data)
    }
    fn check_session(&self, data: &Value) -> Result<()> {
        ensure!(
            self.session.is_none()
                || data
                    .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                    .and_then(Value::as_bool)
                    != Some(true),
            "Browser session has expired; import it again"
        );
        Ok(())
    }
    pub async fn validate(&self) -> Result<String> {
        ensure!(self.session.is_some(), "No session loaded");
        let data = self.post(false, "account/account_menu", json!({})).await?;
        let account = find_key(&data, "accountName")
            .map(text)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                find_key(&data, "activeAccountHeaderRenderer")
                    .and_then(|v| v.get("accountName"))
                    .map(text)
            });
        account.context("Could not validate the selected account/channel; import a signed-in YouTube session and select the correct account index")
    }
    pub async fn fetch(&self, music: bool, request: &BrowseRequest) -> Result<Page> {
        let fetch = async {
            // Home remains live so recovery/refresh never repeats an old recommendation shell.
            if matches!(request, BrowseRequest::Home) {
                let mut page = self.fetch_page(music, request).await?;
                self.shuffle_home(music, &mut page);
                return Ok(page);
            }
            let ttl = Duration::from_secs(if matches!(request, BrowseRequest::Details(_)) {
                300
            } else {
                60
            });
            self.pages
                .load(Self::page_key(music, request)?, ttl, || {
                    self.fetch_page(music, request)
                })
                .await
        };
        tokio::time::timeout(Duration::from_secs(35), fetch)
            .await
            .unwrap_or_else(|_| {
                Err(FeedRetry::new(
                    "YouTube feed request timed out; reconnecting automatically",
                    Duration::ZERO,
                )
                .into())
            })
    }
    fn page_key(music: bool, request: &BrowseRequest) -> Result<String> {
        Ok(format!("{music}:{}", serde_json::to_string(request)?))
    }
    fn shuffle_home(&self, music: bool, page: &mut Page) {
        // YouTube can return an identical ranked list even for a fresh request.
        // Shuffle only Home's cards, leaving pagination and category endpoints intact.
        page.items.sort_by_cached_key(|_| uuid::Uuid::new_v4());
        let mut previous = self
            .home_first
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let first = &mut previous[usize::from(music)];
        if page.items.len() > 1 && page.items.first().map(|item| &item.id) == first.as_ref() {
            page.items.rotate_left(1);
        }
        if let Some(item) = page.items.first() {
            *first = Some(item.id.clone());
        }
    }
    pub fn invalidate_page(&self, music: bool, request: &BrowseRequest) {
        if let Ok(key) = Self::page_key(music, request) {
            self.pages.invalidate(&key);
        }
    }
    async fn fetch_page(&self, music: bool, request: &BrowseRequest) -> Result<Page> {
        let mut page = self.fetch_once(music, request).await?;
        // YouTube occasionally returns a bare Home shell. Renew the visitor context
        // once instead of making the user press refresh. Explicit empty-feed/consent
        // messages are meaningful and must not be hidden by retries.
        if matches!(request, BrowseRequest::Home)
            && page.items.is_empty()
            && page.continuation.is_none()
            && page.notice.is_none()
        {
            self.invalidate(music).await;
            page = self.fetch_once(music, request).await?;
            if self.session.is_some() && page.items.is_empty() && page.notice.is_none() {
                return Err(FeedRetry::new(
                    "YouTube returned an incomplete Home feed",
                    Duration::from_secs(30),
                )
                .into());
            }
        }
        // Some feeds (Music categories such as Podcasts, especially when signed in) send only a
        // shell whose first shelves sit behind a continuation. Follow it here, so the app never
        // shows an empty page that it would only fill after the user scrolled.
        // Membership filtering can also empty Home/continuation pages. Follow
        // those within the same budget without overriding service notices.
        let mut follow = 0;
        while page.items.is_empty()
            && (page.notice.is_none() || page.notice.as_deref() == Some(MEMBERS_ONLY_NOTICE))
            && follow < 2
            && (page.notice.as_deref() == Some(MEMBERS_ONLY_NOTICE)
                || !matches!(request, BrowseRequest::Home | BrowseRequest::Continue(_)))
            && let Some(token) = page.continuation.clone()
        {
            follow += 1;
            let next = self
                .fetch_once(music, &BrowseRequest::Continue(token))
                .await?;
            page.items = next.items;
            page.continuation = next.continuation;
            page.notice = next.notice;
            if page.categories.is_empty() {
                page.categories = next.categories;
            }
        }
        if page.items.is_empty() && page.notice.is_none() {
            page.notice = Some(if matches!(request, BrowseRequest::Home) && self.session.is_none() {
                "No anonymous Home recommendations were returned. Press / to search, or F2 → Account → Connect browser to import your signed-in browser profile."
            } else if matches!(request, BrowseRequest::Search(_) | BrowseRequest::MusicSearch { .. }) {
                "No search results were returned. Try a different query; if this persists, the service response may have changed."
            } else {
                "No supported items were returned. This feed may be empty, unavailable for this account, or using a changed YouTube response. Choose another feed or check your session."
            }.into());
        }
        Ok(page)
    }
    async fn fetch_once(&self, music: bool, request: &BrowseRequest) -> Result<Page> {
        // A YouTube `@handle` (from a description or channel link) opens the channel it names.
        let resolved;
        let request = match request {
            BrowseRequest::Collection(handle) if !music && is_channel_handle(handle) => {
                resolved = BrowseRequest::Collection(self.resolve_handle(handle).await?);
                &resolved
            }
            _ => request,
        };
        let (endpoint, body, title) = match request {
            BrowseRequest::Category { endpoint, payload } => {
                ensure!(
                    ["browse", "search", "next"].contains(&endpoint.as_str()),
                    "Unsupported category endpoint"
                );
                (endpoint.as_str(), payload.clone(), "Recommendations".into())
            }
            BrowseRequest::MusicSearch { query, category } => {
                ensure!(music, "Music categories require the Music tab");
                let bits = match category.as_str() {
                    "songs" => "II",
                    "albums" => "IY",
                    "artists" => "Ig",
                    "playlists" => "Io",
                    "videos" => "IQ",
                    _ => bail!("Unknown Music search category"),
                };
                let params = format!("EgWKAQ{bits}AUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D");
                (
                    "search",
                    json!({"query":query,"params":params}),
                    format!("{category} · {query}"),
                )
            }
            BrowseRequest::Details(id) => ("player", json!({"videoId":id}), "Video details".into()),
            BrowseRequest::Search(query) => (
                "search",
                json!({"query":query}),
                format!("Search · {query}"),
            ),
            BrowseRequest::Home => (
                "browse",
                json!({"browseId":if music{"FEmusic_home"}else{"FEwhat_to_watch"}}),
                "Home".into(),
            ),
            BrowseRequest::Subscriptions => {
                ensure!(
                    !music,
                    "Music does not provide the YouTube subscriptions feed"
                );
                self.require_auth()?;
                (
                    "browse",
                    json!({"browseId":"FEsubscriptions"}),
                    "Subscriptions".into(),
                )
            }
            BrowseRequest::Playlists => {
                self.require_auth()?;
                (
                    "browse",
                    json!({"browseId":if music{"FEmusic_liked_playlists"}else{"FEplaylist_aggregation"}}),
                    "Your playlists".into(),
                )
            }
            BrowseRequest::Library => {
                self.require_auth()?;
                (
                    "browse",
                    json!({"browseId":if music{"FEmusic_liked_playlists"}else{"FElibrary"}}),
                    "Your library".into(),
                )
            }
            BrowseRequest::WatchLater => {
                self.require_auth()?;
                ("browse", json!({"browseId":"VLWL"}), "Watch Later".into())
            }
            BrowseRequest::Liked => {
                self.require_auth()?;
                (
                    "browse",
                    json!({"browseId":if music{"VLLM"}else{"VLLL"}}),
                    "Liked".into(),
                )
            }
            BrowseRequest::History => {
                self.require_auth()?;
                (
                    "browse",
                    json!({"browseId":if music{"FEmusic_history"}else{"FEhistory"}}),
                    "History".into(),
                )
            }
            // Music keeps its artist page; a YouTube channel opens on its uploads.
            BrowseRequest::Collection(id) if !music && vidcue_core::is_channel_id(id) => (
                "browse",
                json!({"browseId":id,"params":CHANNEL_VIDEOS_PARAMS}),
                "Videos".into(),
            ),
            BrowseRequest::Collection(id) => {
                ("browse", json!({"browseId":id}), "Collection".into())
            }
            BrowseRequest::Related(id) => (
                "next",
                if music {
                    // WEB_REMIX returns a song radio queue for this generated mix.
                    json!({"videoId":id,"playlistId":format!("RDAMVM{id}"),"isAudioOnly":true})
                } else {
                    json!({"videoId":id})
                },
                "Related".into(),
            ),
            BrowseRequest::Continue(token) => {
                let (endpoint, token) = token.split_once(':').unwrap_or(("browse", token.as_str()));
                ensure!(
                    ["browse", "search", "next", "player"].contains(&endpoint),
                    "Invalid continuation endpoint"
                );
                (endpoint, json!({"continuation":token}), "More".into())
            }
            _ => bail!("This feed belongs to the radio provider"),
        };
        if matches!(request, BrowseRequest::Home) {
            // The HTML bootstrap often already contains the complete personalized
            // feed. Consume it once while fresh, saving another network round trip.
            self.bootstrap(music).await?;
            let mut guard = (if music { &self.music } else { &self.web }).lock().await;
            if let Some(context) = &mut *guard {
                let initial = context.initial_home.take();
                if context.loaded.elapsed() < Duration::from_secs(60)
                    && let Some(mut page) = initial
                {
                    page.title = title;
                    page.continuation =
                        page.continuation.map(|token| format!("{endpoint}:{token}"));
                    return Ok(page);
                }
            }
        }
        // The watch page supplies metadata in one request. WEB's player API can
        // reject a playable video without playback context; use it only when the
        // page has no supported metadata, preserving its specific service errors.
        let embedded = if let BrowseRequest::Details(id) = request {
            match self.watch_response(music, id).await {
                Ok(data) => Some(data),
                // Do not turn a transport failure or server cooldown into an
                // immediate second request through a different endpoint.
                Err(error) if error.is::<FeedRetry>() => return Err(error),
                Err(_) => None,
            }
        } else {
            None
        };
        let data = match embedded {
            Some(data) => data,
            None => self.post(music, endpoint, body).await?,
        };
        if endpoint == "player"
            && let Some(status) = data
                .pointer("/playabilityStatus/status")
                .and_then(Value::as_str)
            && status != "OK"
        {
            let reason = data
                .pointer("/playabilityStatus/reason")
                .and_then(Value::as_str)
                .map(clean_text)
                .unwrap_or_else(|| "This video cannot be played with the selected session".into());
            bail!("Video unavailable: {reason}");
        }
        let mut page = if let Some(details) = data.get("videoDetails") {
            Page {
                items: vec![Media {
                    id: details
                        .get("videoId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    title: details
                        .get("title")
                        .and_then(Value::as_str)
                        .map(clean_text)
                        .unwrap_or_default(),
                    creator: details
                        .get("author")
                        .and_then(Value::as_str)
                        .map(clean_text)
                        .unwrap_or_default(),
                    channel_id: details
                        .get("channelId")
                        .and_then(Value::as_str)
                        .filter(|id| vidcue_core::is_channel_id(id))
                        .unwrap_or_default()
                        .into(),
                    chapters: vidcue_core::chapters::from_description(
                        details
                            .get("shortDescription")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    ),
                    description: details
                        .get("shortDescription")
                        .and_then(Value::as_str)
                        .map(clean_text)
                        .unwrap_or_default(),
                    thumbnail: thumb(details),
                    thumbnails: thumbnails(details),
                    duration: details
                        .get("lengthSeconds")
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse().ok()),
                    url: format!(
                        "https://www.youtube.com/watch?v={}",
                        details
                            .get("videoId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                    ),
                    kind: if music {
                        MediaKind::Song
                    } else {
                        MediaKind::Video
                    },
                    live: {
                        // isLiveContent also remains true on archived broadcasts.
                        // Only a current-live signal may enable reconnect semantics.
                        let broadcast = data
                            .pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails");
                        let ended = broadcast
                            .and_then(|v| v.get("endTimestamp"))
                            .and_then(Value::as_str)
                            .is_some_and(|v| !v.is_empty());
                        !ended
                            && details.get("isUpcoming").and_then(Value::as_bool) != Some(true)
                            && broadcast
                                .and_then(|v| v.get("isLiveNow"))
                                .and_then(Value::as_bool)
                                .or_else(|| details.get("isLive").and_then(Value::as_bool))
                                .unwrap_or(false)
                    },
                    ..Default::default()
                }],
                ..Default::default()
            }
        } else {
            parse_page(&data, music)
        };
        page.title = match request {
            BrowseRequest::Collection(id) if title == "Videos" => {
                channel_title(&data).map_or(title, |name| format!("{name} · Videos"))
            }
            _ => title,
        };
        if let Some(token) = page.continuation.take() {
            page.continuation = Some(format!("{endpoint}:{token}"));
        }
        Ok(page)
    }
    /// The `UC…` channel ID behind a YouTube `@handle`, through the same lookup YouTube uses
    /// when a channel page is opened by its handle.
    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        let data = self
            .post(
                false,
                "navigation/resolve_url",
                json!({"url": format!("https://www.youtube.com/{handle}")}),
            )
            .await?;
        data.pointer("/endpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .filter(|id| vidcue_core::is_channel_id(id))
            .map(str::to_owned)
            .with_context(|| format!("No YouTube channel is called {handle}"))
    }
    /// Publication date, likes and subscribers for one video, which the fast playback path
    /// does not return (see `crate::watch_details`). One `next` request; no watch-page HTML.
    pub async fn watch_details(&self, id: &str) -> Result<Value> {
        ensure!(
            id.len() == 11
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "Invalid video ID"
        );
        let data = self
            .post(false, "next", crate::watch_details::request(id))
            .await?;
        Ok(crate::watch_details::parse(&data))
    }
    /// One page of a video's comments (see `crate::comments`). With `token` (a page's
    /// `continuation`, or the `comments_token` from `watch_details`) this is one `next` request.
    /// Without one, or when a first-page token for video `id` was refused (an expired token),
    /// the watch response is fetched again for a fresh token. Disabled comments come back as an
    /// empty page with YouTube's `notice`.
    pub async fn comments(&self, id: Option<&str>, token: Option<&str>) -> Result<Value> {
        if let Some(id) = id {
            ensure!(
                id.len() == 11
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                "Invalid video ID"
            );
        }
        if let Some(token) = token {
            ensure!(
                crate::comments::valid_token(token),
                "Invalid comments token"
            );
            let page = self
                .post(false, "next", crate::comments::request(token))
                .await;
            match (page, id) {
                (Ok(page), _) => return Ok(crate::comments::parse(&page)),
                (Err(error), None) => return Err(error),
                (Err(_), Some(_)) => {}
            }
        }
        let id = id.context("Missing video ID or comments token")?;
        let watch = self
            .post(false, "next", crate::watch_details::request(id))
            .await?;
        let Some(token) = crate::comments::first_token(&watch) else {
            let mut empty = json!({"comments": []});
            if let Some(notice) = crate::comments::notice(&watch) {
                empty["notice"] = notice.into();
            }
            return Ok(empty);
        };
        let page = self
            .post(false, "next", crate::comments::request(&token))
            .await?;
        Ok(crate::comments::parse(&page))
    }
    async fn watch_response(&self, music: bool, id: &str) -> Result<Value> {
        ensure!(
            id.len() == 11
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "Invalid video ID"
        );
        let origin = self.origin(music);
        let mut url = url::Url::parse(&format!("{origin}/watch"))?;
        url.query_pairs_mut()
            .append_pair("v", id)
            .append_pair("hl", "en");
        let response = crate::http::get(
            url,
            |url| self.authorized(self.client.get(url.clone()), origin),
            crate::http::Redirects::SameOrigin,
            "YouTube details",
        )
        .await
        .map_err(|error| {
            if error.is::<crate::http::TransportError>() {
                transient(error)
            } else {
                error
            }
        })?;
        response_status(&response, true)?;
        let html = limited_text(response, 8 * 1024 * 1024).await?;
        let data = extract_assignment(&html, "ytInitialPlayerResponse")
            .context("No watch-page metadata")?;
        ensure!(
            data.pointer("/videoDetails/videoId")
                .and_then(Value::as_str)
                == Some(id),
            "Watch-page video identity mismatch"
        );
        self.check_session(&data)?;
        Ok(data)
    }
    fn require_auth(&self) -> Result<()> {
        ensure!(
            self.session.is_some(),
            "Sign in first: use F2 → Account → Connect browser or `vidcue auth import --browser brave-origin --profile PATH`"
        );
        Ok(())
    }
}
/// A YouTube channel handle such as `@muyelive`: `@`, then 3–30 letters, digits, `_`, `-` or `.`.
fn is_channel_handle(id: &str) -> bool {
    id.strip_prefix('@').is_some_and(|name| {
        (3..=30).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    })
}

pub async fn limited_text(mut response: reqwest::Response, limit: usize) -> Result<String> {
    let mut bytes = Vec::new();
    let origin = response.url().clone();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| transient(crate::http::request_error("Service response", &origin, e)))?
    {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "Service response exceeds the size limit"
        );
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).context("Response was not UTF-8")
}
fn extract_config(html: &str) -> Option<Value> {
    let mut config = json!({});
    for part in html.split("ytcfg.set(").skip(1) {
        if let Some(Ok(Value::Object(obj))) = serde_json::Deserializer::from_str(part)
            .into_iter::<Value>()
            .next()
        {
            for (key, value) in obj {
                config[key] = value;
            }
        }
    }
    if config.get("INNERTUBE_CONTEXT").is_some() || config.get("INNERTUBE_CLIENT_VERSION").is_some()
    {
        Some(config)
    } else {
        None
    }
}
// Parse JSON only; never evaluate the bootstrap page's JavaScript.
fn extract_initial_data(html: &str) -> Option<Value> {
    extract_assignment(html, "ytInitialData")
}
fn extract_assignment(html: &str, name: &str) -> Option<Value> {
    for part in html.split(name).skip(1) {
        let part = part.trim_start();
        let part = part
            .strip_prefix("\"]")
            .or_else(|| part.strip_prefix("']"))
            .unwrap_or(part)
            .trim_start();
        if let Some(json) = part.strip_prefix('=')
            && let Some(Ok(value @ Value::Object(_))) =
                serde_json::Deserializer::from_str(json.trim_start())
                    .into_iter::<Value>()
                    .next()
        {
            return Some(value);
        }
    }
    None
}
pub fn text(value: &Value) -> String {
    let result = if let Some(s) = value.as_str() {
        s.into()
    } else if let Some(s) = value.get("simpleText").and_then(Value::as_str) {
        s.into()
    } else if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        runs.iter()
            .filter_map(|v| v.get("text").and_then(Value::as_str))
            .collect::<String>()
    } else {
        String::new()
    };
    clean_text(&result)
}
fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|v| find_key(v, key))),
        Value::Array(items) => items.iter().find_map(|v| find_key(v, key)),
        _ => None,
    }
}
fn duration(label: &str) -> Option<u64> {
    label
        .split(':')
        .try_fold(0u64, |v, n| Some(v * 60 + n.trim().parse::<u64>().ok()?))
}
/// Podcast lengths such as "3 hr 13 min", "45 min" or "50 sec".
fn spoken_duration(label: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut number: Option<u64> = None;
    let mut matched = false;
    for word in label.split(|c: char| c.is_whitespace() || c == '•') {
        if word.is_empty() {
            continue;
        }
        if let Ok(value) = word.parse::<u64>() {
            number = Some(value);
            continue;
        }
        let Some(value) = number.take() else { continue };
        let unit = match word.trim_end_matches(['s', '.']) {
            "hr" | "hour" | "h" => 3600,
            "min" | "minute" | "m" => 60,
            "sec" | "second" => 1,
            _ => continue,
        };
        total = total.checked_add(value.checked_mul(unit)?)?;
        matched = true;
    }
    matched.then_some(total)
}
fn thumbnails(value: &Value) -> Vec<vidcue_core::Thumbnail> {
    let mut images = Vec::new();
    fn walk(v: &Value, images: &mut Vec<vidcue_core::Thumbnail>) {
        match v {
            Value::Object(m) => {
                // Channel pictures are often protocol-relative (`//yt3.ggpht.com/...`).
                let url = m.get("url").and_then(Value::as_str).map(|url| {
                    if url.starts_with("//") {
                        format!("https:{url}")
                    } else {
                        url.to_owned()
                    }
                });
                if let (Some(url), Some(width), Some(height)) = (
                    url.as_deref(),
                    m.get("width").and_then(Value::as_u64),
                    m.get("height").and_then(Value::as_u64),
                ) && vidcue_core::http_url(url).is_ok()
                    && width > 0
                    && height > 0
                    && width <= 4096
                    && height <= 4096
                    && !images.iter().any(|t| t.url == url)
                {
                    images.push(vidcue_core::Thumbnail {
                        url: url.into(),
                        width: width as u32,
                        height: height as u32,
                    });
                }
                for (name, child) in m {
                    if ![
                        "avatar",
                        "avatarViewModel",
                        "channelThumbnail",
                        "channelThumbnailSupportedRenderers",
                        "menu",
                    ]
                    .contains(&name.as_str())
                    {
                        walk(child, images);
                    }
                }
            }
            Value::Array(a) => {
                for child in a {
                    walk(child, images)
                }
            }
            _ => {}
        }
    }
    walk(value, &mut images);
    images
}
/// Channel name from a channel browse response, for the page heading.
fn channel_title(data: &Value) -> Option<String> {
    data.pointer("/metadata/channelMetadataRenderer/title")
        .and_then(Value::as_str)
        .or_else(|| {
            data.pointer("/header/pageHeaderRenderer/pageTitle")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            data.pointer("/header/c4TabbedHeaderRenderer/title")
                .and_then(Value::as_str)
        })
        .map(clean_text)
        .filter(|name| !name.is_empty())
}
/// First channel browse ID linked anywhere under `value` (a byline, avatar or metadata row).
fn channel_link(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .get("browseEndpoint")
            .and_then(|endpoint| endpoint.get("browseId"))
            .and_then(Value::as_str)
            .filter(|id| vidcue_core::is_channel_id(id))
            .map(str::to_owned)
            .or_else(|| {
                map.iter()
                    .filter(|(name, _)| !matches!(name.as_str(), "menu" | "trackingParams"))
                    .find_map(|(_, child)| channel_link(child))
            }),
        Value::Array(items) => items.iter().find_map(channel_link),
        _ => None,
    }
}
fn thumb(value: &Value) -> String {
    thumbnails(value)
        .into_iter()
        .max_by_key(|t| t.width as u64 * t.height as u64)
        .map(|t| t.url)
        .unwrap_or_default()
}
/// Creator avatar from the channel-thumbnail slot that classic renderers carry,
/// or from the avatar beside a modern lockup's metadata (the first creator of a
/// collaboration stack). Avatars are kept out of `thumbnails`, so they never
/// replace the video artwork.
fn channel_avatar(value: &Value) -> String {
    const LOCKUP: &str = "/metadata/lockupMetadataViewModel/image";
    value
        .pointer("/channelThumbnailSupportedRenderers/channelThumbnailWithLinkRenderer/thumbnail")
        .or_else(|| value.pointer("/channelThumbnail"))
        .or_else(|| {
            value.pointer(&format!(
                "{LOCKUP}/decoratedAvatarViewModel/avatar/avatarViewModel/image"
            ))
        })
        .or_else(|| value.pointer(&format!("{LOCKUP}/avatarViewModel/image")))
        .or_else(|| {
            value.pointer(&format!(
                "{LOCKUP}/avatarStackViewModel/avatars/0/avatarViewModel/image"
            ))
        })
        .map(thumb)
        .unwrap_or_default()
}

/// A card for a broadcast that is on air now. Classic cards mark it with a
/// LIVE_NOW badge or a LIVE time-status overlay, lockup cards with a LIVE
/// thumbnail badge. Upcoming premieres ("UPCOMING") and archived broadcasts (a
/// duration) carry other styles and stay ordinary videos. Only style fields
/// count, so a title or description that says "LIVE" never marks a card.
fn live_now(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(name, child)| {
            (matches!(name.as_str(), "style" | "badgeStyle")
                && matches!(
                    child.as_str(),
                    Some(
                        "BADGE_STYLE_TYPE_LIVE_NOW" | "LIVE" | "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE"
                    )
                ))
                || live_now(child)
        }),
        Value::Array(items) => items.iter().any(live_now),
        _ => false,
    }
}

/// Inspect content badges, not titles/creator text, verification badges or
/// membership buttons in menus. Classic and lockup cards use different styles.
fn members_only(value: &Value) -> bool {
    fn badge(value: &Value) -> bool {
        if ["style", "badgeStyle"].iter().any(|field| {
            matches!(
                value.get(field).and_then(Value::as_str),
                Some(
                    "BADGE_STYLE_TYPE_MEMBERS_ONLY"
                        | "BADGE_MEMBERS_ONLY"
                        | "THUMBNAIL_OVERLAY_BADGE_STYLE_MEMBERS_ONLY"
                )
            )
        }) {
            return true;
        }
        [
            "label",
            "tooltip",
            "iconTooltip",
            "text",
            "accessibilityLabel",
        ]
        .into_iter()
        .filter_map(|field| value.get(field))
        .chain(value.pointer("/accessibilityData/label"))
        .chain(value.pointer("/accessibility/accessibilityData/label"))
        .any(|label| {
            let label = label
                .get("content")
                .map(text)
                .unwrap_or_else(|| text(label))
                .to_lowercase()
                .replace(['-', '\u{2010}', '\u{2011}'], " ");
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            matches!(
                label.as_str(),
                "members only" | "member only" | "nur für mitglieder"
            )
        })
    }
    match value {
        Value::Object(map) => map.iter().any(|(name, child)| {
            if matches!(
                name.as_str(),
                "metadataBadgeRenderer"
                    | "badgeViewModel"
                    | "thumbnailBadgeViewModel"
                    | "musicInlineBadgeRenderer"
            ) && badge(child)
            {
                return true;
            }
            !matches!(
                name.as_str(),
                "title"
                    | "headline"
                    | "description"
                    | "descriptionSnippet"
                    | "menu"
                    | "ownerBadges"
                    | "avatar"
                    | "avatarViewModel"
                    | "navigationEndpoint"
                    | "onTap"
                    | "onLongPress"
                    | "trackingParams"
                    | "loggingDirectives"
            ) && members_only(child)
        }),
        Value::Array(items) => items.iter().any(members_only),
        _ => false,
    }
}

fn parse_lockup(r: &Value, music: bool) -> Option<Media> {
    let id = r.get("contentId")?.as_str()?;
    let metadata = r.pointer("/metadata/lockupMetadataViewModel")?;
    let title = metadata
        .pointer("/title/content")
        .and_then(Value::as_str)
        .map(clean_text)?;
    let creator = metadata
        .pointer("/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content")
        .and_then(Value::as_str)
        .map(clean_text)
        .unwrap_or_default();
    let kind = r.get("contentType").and_then(Value::as_str).unwrap_or("");
    let collection = kind.contains("PLAYLIST");
    // Lockups carry no Music page type; the list id (and the listing client) decide.
    let catalog = collection.then(|| vidcue_core::playlist_catalog(id, None, music));
    // Modern WEB home/related cards put views and age in a second metadata row,
    // rather than the classic renderer's viewCountText/publishedTimeText fields.
    // Keep the server's localized labels instead of guessing numeric counts/dates.
    let details = metadata
        .pointer("/metadata/contentMetadataViewModel/metadataRows/1/metadataParts")
        .and_then(Value::as_array);
    let detail = |index: usize| {
        details
            .and_then(|parts| parts.get(index))
            .and_then(|part| part.pointer("/text/content"))
            .and_then(Value::as_str)
            .map(clean_text)
            .unwrap_or_default()
    };
    let views_text = if collection { String::new() } else { detail(0) };
    let published_text = if collection { String::new() } else { detail(1) };
    // Only thumbnail badges can supply a duration. Counts in collection badges
    // and numbers in titles/menus must never become playback lengths.
    let duration = (!collection)
        .then(|| r.pointer("/contentImage/thumbnailViewModel/overlays"))
        .flatten()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|overlay| {
            overlay
                .pointer("/thumbnailOverlayBadgeViewModel/thumbnailBadges")
                .and_then(Value::as_array)
        })
        .flatten()
        .filter_map(|badge| badge.pointer("/thumbnailBadgeViewModel/text"))
        .filter_map(Value::as_str)
        .filter(|label| label.contains(':'))
        .find_map(duration);
    Some(Media {
        id: id.into(),
        title,
        creator,
        views_text,
        published_text,
        duration,
        thumbnail: thumb(r),
        thumbnails: thumbnails(r),
        kind: match catalog {
            Some((kind, _)) => kind,
            None if music => MediaKind::Song,
            None => MediaKind::Video,
        },
        url: match catalog {
            Some((_, catalog)) => vidcue_core::playlist_url(id, catalog),
            None => format!("https://www.youtube.com/watch?v={id}"),
        },
        browse_id: collection.then(|| format!("VL{id}")),
        channel_thumbnail: channel_avatar(r),
        // The byline row and the avatar beside it both link to the publishing channel.
        channel_id: metadata
            .pointer("/metadata/contentMetadataViewModel/metadataRows/0")
            .and_then(channel_link)
            .or_else(|| metadata.get("image").and_then(channel_link))
            .unwrap_or_default(),
        live: !collection && live_now(r),
        ..Default::default()
    })
}
/// Video ID behind a podcast episode page (`MPED` followed by the 11-character video ID).
fn episode_video(browse_id: &str) -> Option<&str> {
    browse_id.strip_prefix("MPED").filter(|id| {
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}
/// YouTube Music's own name for the page a card opens (`MUSIC_PAGE_TYPE_PLAYLIST`,
/// `MUSIC_PAGE_TYPE_ALBUM`, …), read from the same three links as the card's browse id.
fn music_page_type(r: &Value) -> Option<&str> {
    const CONFIG: &str = "/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType";
    [
        "/navigationEndpoint",
        "/title/runs/0/navigationEndpoint",
        "/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint",
    ]
    .into_iter()
    .find_map(|link| {
        r.pointer(&format!("{link}{CONFIG}"))
            .and_then(Value::as_str)
    })
}
fn parse_renderer(name: &str, r: &Value, music: bool) -> Option<Media> {
    if r.get("unplayableText").is_some()
        || r.get("isPlayable").and_then(Value::as_bool) == Some(false)
    {
        return None;
    }
    let mut title = r
        .get("title")
        .or_else(|| r.get("headline"))
        .map(text)
        .unwrap_or_default();
    if title.is_empty() {
        title = r
            .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text")
            .map(text)
            .unwrap_or_default();
    }
    if title.is_empty() {
        return None;
    }
    let mut item = Media {
        title,
        thumbnail: thumb(r),
        thumbnails: thumbnails(r),
        ..Default::default()
    };
    item.creator = r
        .get("ownerText")
        .or_else(|| r.get("shortBylineText"))
        .or_else(|| r.get("longBylineText"))
        .or_else(|| r.get("subtitle"))
        .map(text)
        .unwrap_or_default();
    if item.creator.is_empty() {
        item.creator = r
            .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
            .map(text)
            .unwrap_or_default();
    }
    // Podcast episodes name their show in a second title line.
    let episode = name == "musicMultiRowListItemRenderer";
    if episode && let Some(show) = r.get("secondTitle").map(text).filter(|s| !s.is_empty()) {
        item.creator = show;
    }
    item.channel_thumbnail = channel_avatar(r);
    item.channel_id = [
        "ownerText",
        "shortBylineText",
        "longBylineText",
        "channelThumbnailSupportedRenderers",
        "subtitle",
    ]
    .into_iter()
    .filter_map(|field| r.get(field))
    .find_map(channel_link)
    .or_else(|| {
        r.pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text")
            .and_then(channel_link)
    })
    .unwrap_or_default();
    item.description = r.get("descriptionSnippet").map(text).unwrap_or_default();
    item.views_text = r
        .get("viewCountText")
        .or_else(|| r.get("shortViewCountText"))
        .map(text)
        .unwrap_or_default();
    item.published_text = r.get("publishedTimeText").map(text).unwrap_or_default();
    if episode {
        // "12K views • Mar 25" under an episode title.
        let parts: Vec<String> = r
            .pointer("/subtitle/runs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .map(|part| clean_text(part.trim()))
            .filter(|part| !part.is_empty() && part != "•")
            .collect();
        for part in parts {
            if part.ends_with("views") || part.ends_with("view") {
                item.views_text = part;
            } else if item.published_text.is_empty() {
                item.published_text = part;
            }
        }
    }
    item.duration = r
        .get("lengthText")
        .map(text)
        .as_deref()
        .and_then(duration)
        .or_else(|| {
            r.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
                .map(text)
                .as_deref()
                .and_then(duration)
        })
        .or_else(|| {
            r.pointer("/playbackProgress/musicPlaybackProgressRenderer/durationText")
                .map(text)
                .as_deref()
                .and_then(spoken_duration)
        });
    let video = r
        .get("videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            r.pointer("/playlistItemData/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            r.pointer("/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            r.pointer("/onTap/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            find_key(r, "watchEndpoint")
                .and_then(|v| v.get("videoId"))
                .and_then(Value::as_str)
        });
    // Album/artist/playlist navigation takes precedence over decorative play buttons.
    // An episode's title links to its detail page; the playable item is the episode itself.
    let browse = if episode {
        None
    } else {
        r.pointer("/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str)
        .or_else(||r.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str))
        .or_else(||r.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str))
    };
    // Episode rows in show playlists and episode tiles link to `MPED<video ID>`, a page with
    // no playable items. Unlike albums or playlists, the row itself is the playable episode.
    let episode_page = browse.and_then(episode_video);
    let browse = browse.filter(|_| episode_page.is_none());
    let video = video.or(episode_page);
    let playlist = r.get("playlistId").and_then(Value::as_str);
    if let Some(list) = browse.and_then(|id| id.strip_prefix("MPSP")) {
        // A podcast show is a playlist; its detail page id wraps the playlist id.
        item.id = list.into();
        item.kind = MediaKind::Playlist;
        item.browse_id = Some(format!("VL{list}"));
        item.url = format!("https://www.youtube.com/playlist?list={list}");
    } else if let Some(id) = browse {
        item.id = id.into();
        item.browse_id = Some(id.into());
        if vidcue_core::is_channel_id(id) {
            item.channel_id = id.into();
        }
        if id.starts_with("UC") {
            item.kind = if music {
                MediaKind::Artist
            } else {
                MediaKind::Channel
            };
            item.url = format!(
                "https://{}/browse/{id}",
                if music {
                    "music.youtube.com"
                } else {
                    "www.youtube.com"
                }
            );
        } else {
            let (kind, catalog) = vidcue_core::playlist_catalog(id, music_page_type(r), music);
            item.kind = kind;
            item.url = if id.starts_with("VL") || id.starts_with("MPRE") {
                vidcue_core::playlist_url(id, catalog)
            } else {
                format!("https://{}/browse/{id}", catalog.host())
            };
        }
    } else if let Some(id) = playlist {
        let (kind, catalog) = vidcue_core::playlist_catalog(id, music_page_type(r), music);
        item.id = id.into();
        item.kind = kind;
        item.browse_id = Some(format!("VL{id}"));
        item.url = vidcue_core::playlist_url(id, catalog);
    } else if let Some(id) = video {
        item.id = id.into();
        item.kind = if music {
            MediaKind::Song
        } else {
            MediaKind::Video
        };
        item.url = format!("https://www.youtube.com/watch?v={id}");
    } else if name == "channelRenderer" {
        let id = r.get("channelId").and_then(Value::as_str)?;
        item.id = id.into();
        item.channel_id = id.into();
        item.kind = MediaKind::Channel;
        item.browse_id = Some(id.into());
        item.url = format!("https://www.youtube.com/channel/{id}");
    } else {
        return None;
    }
    item.live = !item.collection() && live_now(r);
    Some(item)
}
pub fn parse_page(data: &Value, music: bool) -> Page {
    let mut page = Page::default();
    let mut seen = HashSet::new();
    let mut hidden = HashSet::new();
    fn push(
        item: Option<Media>,
        renderer: &Value,
        page: &mut Page,
        seen: &mut HashSet<String>,
        hidden: &mut HashSet<String>,
        section: &str,
    ) {
        let video_id = match item.as_ref() {
            Some(item) => {
                matches!(item.kind, MediaKind::Video | MediaKind::Song).then_some(item.id.as_str())
            }
            // Locked cards may omit titles or explicitly set isPlayable=false.
            // Still record their ID so an unmarked duplicate cannot reappear.
            None => renderer
                .get("videoId")
                .or_else(|| renderer.pointer("/playlistItemData/videoId"))
                .or_else(|| {
                    (renderer["contentType"] == "LOCKUP_CONTENT_TYPE_VIDEO")
                        .then(|| renderer.get("contentId"))
                        .flatten()
                })
                .and_then(Value::as_str),
        };
        if let Some(id) = video_id
            && members_only(renderer)
        {
            hidden.insert(id.to_owned());
            return;
        }
        let Some(mut item) = item else { return };
        if seen.insert(item.id.clone()) {
            item.section = section.into();
            page.items.push(item);
        } else if item.live
            && let Some(first) = page.items.iter_mut().find(|first| first.id == item.id)
        {
            // A duplicate elsewhere on the page may be the only card with the LIVE badge.
            first.live = true;
        }
    }
    fn walk(
        value: &Value,
        music: bool,
        page: &mut Page,
        seen: &mut HashSet<String>,
        hidden: &mut HashSet<String>,
        section: &str,
    ) {
        match value {
            Value::Object(map) => {
                for (name, v) in map {
                    if [
                        "shelfRenderer",
                        "richShelfRenderer",
                        "musicCarouselShelfRenderer",
                        "musicShelfRenderer",
                    ]
                    .contains(&name.as_str())
                    {
                        let title = v
                            .get("title")
                            .or_else(|| {
                                v.pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                            })
                            .map(text)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| section.into());
                        walk(v, music, page, seen, hidden, &title);
                    } else if [
                        "chipCloudChipRenderer",
                        "musicNavigationButtonRenderer",
                        "chipViewModel",
                    ]
                    .contains(&name.as_str())
                    {
                        let title = v
                            .get("text")
                            .or_else(|| v.get("buttonText"))
                            .map(text)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                v.pointer("/text/content")
                                    .and_then(Value::as_str)
                                    .map(clean_text)
                            })
                            .unwrap_or_default();
                        let target = [
                            ("browseEndpoint", "browse"),
                            ("searchEndpoint", "search"),
                            ("watchEndpoint", "next"),
                        ]
                        .into_iter()
                        .find_map(|(key, endpoint)| {
                            find_key(v, key).map(|payload| (endpoint, payload.clone()))
                        });
                        if let Some((endpoint, payload)) = target
                            && !title.is_empty()
                            && !page.categories.iter().any(|c| c.title == title)
                        {
                            page.categories.push(vidcue_core::Category {
                                title,
                                request: BrowseRequest::Category {
                                    endpoint: endpoint.into(),
                                    payload,
                                },
                            });
                        }
                    } else if name == "lockupViewModel" {
                        push(parse_lockup(v, music), v, page, seen, hidden, section);
                    } else if name == "playlistPanelVideoWrapperRenderer" {
                        // Music can offer a video counterpart for the same song.
                        // It is a playback-mode alternative, not another queue row.
                        if let Some(primary) = v.get("primaryRenderer") {
                            walk(primary, music, page, seen, hidden, section);
                        }
                    } else if [
                        "videoRenderer",
                        "gridVideoRenderer",
                        "compactVideoRenderer",
                        "playlistVideoRenderer",
                        "playlistPanelVideoRenderer",
                        "playlistRenderer",
                        "gridPlaylistRenderer",
                        "channelRenderer",
                        "musicResponsiveListItemRenderer",
                        "musicTwoRowItemRenderer",
                        "musicMultiRowListItemRenderer",
                    ]
                    .contains(&name.as_str())
                    {
                        push(
                            parse_renderer(name, v, music),
                            v,
                            page,
                            seen,
                            hidden,
                            section,
                        );
                        // Do not recurse into menus/overlays and mistake their actions for cards.
                    } else if name == "continuationCommand" || name == "nextContinuationData" {
                        if page.continuation.is_none() {
                            page.continuation = v
                                .get("token")
                                .or_else(|| v.get("continuation"))
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                        }
                    } else if name == "messageRenderer" || name == "backgroundPromoRenderer" {
                        let message = v
                            .get("text")
                            .or_else(|| v.get("bodyText"))
                            .map(text)
                            .unwrap_or_default();
                        if !message.is_empty() {
                            page.notice = Some(message);
                        }
                    } else if name != "menu" && name != "trackingParams" {
                        walk(v, music, page, seen, hidden, section);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, music, page, seen, hidden, section);
                }
            }
            _ => {}
        }
    }
    // Playlist responses also contain recommendation carousels with their own
    // continuations. Only the track list defines membership and pagination.
    let playlist = [
        "musicPlaylistShelfRenderer",
        "musicPlaylistShelfContinuation",
        "playlistVideoListRenderer",
        "playlistVideoListContinuation",
    ]
    .into_iter()
    .find_map(|key| find_key(data, key));
    walk(
        playlist.unwrap_or(data),
        music,
        &mut page,
        &mut seen,
        &mut hidden,
        "",
    );
    // A duplicate elsewhere on this page may omit the badge. A positive
    // membership marker wins regardless of the order the cards were returned.
    page.items.retain(|item| {
        !matches!(item.kind, MediaKind::Video | MediaKind::Song) || !hidden.contains(&item.id)
    });
    if page.items.is_empty() && !hidden.is_empty() && page.notice.is_none() {
        page.notice = Some(MEMBERS_ONLY_NOTICE.into());
    }
    page
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn podcast_episodes_and_shows_become_playable_items() {
        let data = json!({"contents":[{"musicCarouselShelfRenderer":{
        "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":"Popular episodes"}]}}},
        "contents":[
            {"musicMultiRowListItemRenderer":{
                "title":{"runs":[{"text":"Episode one","navigationEndpoint":{"browseEndpoint":{"browseId":"MPEDepisode01"}}}]},
                "secondTitle":{"runs":[{"text":"Fixture show","navigationEndpoint":{"browseEndpoint":{"browseId":"MPSPPLfixture"}}}]},
                "subtitle":{"runs":[{"text":"12K views"},{"text":" \u{2022} "},{"text":"Mar 25"}]},
                "onTap":{"watchEndpoint":{"videoId":"episode0001"}},
                "playbackProgress":{"musicPlaybackProgressRenderer":{"durationText":{"runs":[{"text":" \u{2022} "},{"text":"3 hr 13 min"}]}}},
                "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"https://i.ytimg.test/vi/episode0001/hq.jpg","width":400,"height":225}]}}}}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Fixture show"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"MPSPPLfixture"}}}}
        ]}}]});
        let page = parse_page(&data, true);
        assert_eq!(page.items.len(), 2);
        let episode = &page.items[0];
        assert_eq!(episode.kind, MediaKind::Song);
        assert_eq!(episode.url, "https://www.youtube.com/watch?v=episode0001");
        assert_eq!(episode.creator, "Fixture show");
        assert_eq!(episode.views_text, "12K views");
        assert_eq!(episode.published_text, "Mar 25");
        assert_eq!(episode.duration, Some(3 * 3600 + 13 * 60));
        assert_eq!(episode.section, "Popular episodes");
        let show = &page.items[1];
        assert_eq!(show.kind, MediaKind::Playlist);
        assert_eq!(show.browse_id.as_deref(), Some("VLPLfixture"));
        assert_eq!(show.url, "https://www.youtube.com/playlist?list=PLfixture");
        assert_eq!(spoken_duration("45 min"), Some(2700));
        assert_eq!(spoken_duration("Played"), None);
    }
    #[test]
    fn show_episode_rows_play_instead_of_opening_their_episode_page() {
        // Shape of a show playlist (`VLPL…`) row and a home episode tile: the title links to the
        // episode page, the second column to the show. Neither is a collection.
        let episode_link = |id: &str| {
            json!({"browseEndpoint":{"browseId":format!("MPED{id}"),
            "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":
                {"pageType":"MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE"}}}})
        };
        let data = json!({"contents":[
            {"musicResponsiveListItemRenderer":{
                "flexColumns":[
                    {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                        {"text":"Episode in a show","navigationEndpoint":episode_link("episode0001")}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                        {"text":"Fixture show","navigationEndpoint":{"browseEndpoint":{"browseId":"MPSPPLfixture"}}}]}}}],
                "fixedColumns":[{"musicResponsiveListItemFixedColumnRenderer":{"text":{"runs":[{"text":"3:34:27"}]}}}],
                "playlistItemData":{"playlistSetVideoId":"SET1","videoId":"episode0001"}}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Episode tile"}]},
                "navigationEndpoint":episode_link("episode0002")}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Album"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"MPREalbum"}}}}
        ]});
        let page = parse_page(&data, true);
        assert_eq!(page.items.len(), 3);
        let row = &page.items[0];
        assert_eq!(
            (row.kind, row.id.as_str()),
            (MediaKind::Song, "episode0001")
        );
        assert_eq!(row.url, "https://www.youtube.com/watch?v=episode0001");
        assert_eq!(row.browse_id, None);
        assert_eq!(row.creator, "Fixture show");
        assert_eq!(row.duration, Some(3 * 3600 + 34 * 60 + 27));
        let tile = &page.items[1];
        assert_eq!(
            (tile.kind, tile.id.as_str()),
            (MediaKind::Song, "episode0002")
        );
        assert_eq!(page.items[2].kind, MediaKind::Album);
        // Only a well-formed video ID makes an episode page playable.
        assert_eq!(episode_video("MPEDepisode0001"), Some("episode0001"));
        assert_eq!(episode_video("MPEDshort"), None);
        assert_eq!(episode_video("MPREalbum0001"), None);
    }
    #[test]
    fn parses_music_album_and_song_without_overlay_duplicates() {
        let data = json!({"contents":[{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Album"}]},"navigationEndpoint":{"browseEndpoint":{"browseId":"MPREtest"}},"overlay":{"watchEndpoint":{"videoId":"decoration"}}}},
            {"musicResponsiveListItemRenderer":{"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song"}]}}}],"playlistItemData":{"videoId":"song"}}}],"continuations":[{"nextContinuationData":{"continuation":"token"}}]});
        let page = parse_page(&data, true);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].kind, MediaKind::Album);
        assert_eq!(page.items[1].id, "song");
        assert_eq!(page.continuation.as_deref(), Some("token"));
    }
    #[tokio::test]
    async fn playback_visitor_is_nonblocking_expiring_and_browser_scoped() {
        let browser = Browser::new(reqwest::Client::new(), None, 0);
        assert_eq!(browser.playback_visitor(false), None);
        let mut guard = browser.web.lock().await;
        *guard = Some(ClientContext {
            config: json!({"VISITOR_DATA":"synthetic-web-visitor"}),
            loaded: Instant::now(),
            initial_home: None,
        });
        assert_eq!(browser.playback_visitor(false), None); // never waits on bootstrap
        drop(guard);
        assert_eq!(
            browser.playback_visitor(false).as_deref(),
            Some("synthetic-web-visitor")
        );
        assert_eq!(
            Browser::new(reqwest::Client::new(), None, 1).playback_visitor(false),
            None
        );
        browser.web.lock().await.as_mut().unwrap().loaded =
            Instant::now() - Duration::from_secs(1801);
        assert_eq!(browser.playback_visitor(false), None);
        *browser.music.lock().await = Some(ClientContext {
            config: json!({"INNERTUBE_CONTEXT":{"client":{"visitorData":"synthetic-music-visitor"}}}),
            loaded: Instant::now(),
            initial_home: None,
        });
        assert_eq!(
            browser.playback_visitor(true).as_deref(),
            Some("synthetic-music-visitor")
        );
    }

    #[test]
    fn combines_multiple_ytcfg_calls() {
        let c=extract_config("ytcfg.set({\"INNERTUBE_CLIENT_VERSION\":\"test\"});ytcfg.set({\"VISITOR_DATA\":\"x\"});").unwrap();
        assert_eq!(c["VISITOR_DATA"], "x");
    }
}

#[cfg(test)]
mod modern_tests {
    use super::*;

    #[test]
    fn lockup_card_details_survive_the_mobile_json_boundary() {
        let card = json!({"lockupViewModel":{
            "contentId":"abcdefghijk", "contentType":"LOCKUP_CONTENT_TYPE_VIDEO",
            "metadata":{"lockupMetadataViewModel":{
                "title":{"content":"Modern video"},
                "metadata":{"contentMetadataViewModel":{"metadataRows":[
                    {"metadataParts":[{"text":{"content":"Fixture creator"}}]},
                    {"metadataParts":[
                        {"text":{"content":"12.345 Aufrufe"}},
                        {"text":{"content":"vor 3 Tagen"}}
                    ]}
                ]}}
            }},
            "contentImage":{"thumbnailViewModel":{"overlays":[
                {"thumbnailOverlayBadgeViewModel":{"thumbnailBadges":[
                    {"thumbnailBadgeViewModel":{"text":"4K"}},
                    {"thumbnailBadgeViewModel":{"text":"1:02:03"}}
                ]}}
            ]}}
        }});
        let page = parse_page(&json!({"contents":[card.clone()]}), false);
        let media = serde_json::to_value(&page.items[0]).unwrap();
        assert_eq!(media["creator"], "Fixture creator");
        assert_eq!(media["views_text"], "12.345 Aufrufe");
        assert_eq!(media["published_text"], "vor 3 Tagen");
        assert_eq!(media["duration"], 3723);
        assert!(media.get("view_count").is_none());
        assert!(media.get("upload_date").is_none());

        let mut playlist = card.clone();
        playlist["lockupViewModel"]["contentType"] = json!("LOCKUP_CONTENT_TYPE_PLAYLIST");
        let page = parse_page(&json!({"contents":[playlist]}), false);
        assert!(page.items[0].views_text.is_empty());
        assert!(page.items[0].published_text.is_empty());
        assert_eq!(page.items[0].duration, None);

        let mut sparse = card;
        sparse["lockupViewModel"]["metadata"]["lockupMetadataViewModel"]["metadata"] = json!({});
        sparse["lockupViewModel"]["contentImage"] = json!({});
        let page = parse_page(&json!({"contents":[sparse]}), false);
        assert!(page.items[0].views_text.is_empty());
        assert!(page.items[0].published_text.is_empty());
        assert_eq!(page.items[0].duration, None);
    }

    #[test]
    fn parses_home_lockups_and_preserves_search_continuations() {
        let data = json!({"contents":[{"lockupViewModel":{"contentId":"abcdefghijk","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","metadata":{"lockupMetadataViewModel":{"title":{"content":"A modern card"},"metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{"text":{"content":"Creator"}}]}]}}}}}}],"continuationCommand":{"token":"next"}});
        let page = parse_page(&data, false);
        assert_eq!(page.items[0].title, "A modern card");
        assert_eq!(page.items[0].creator, "Creator");
        assert_eq!(page.continuation.as_deref(), Some("next"));
    }

    #[test]
    fn library_playlists_carry_their_catalog_on_kind_and_host() {
        let lockup = |id: &str| {
            json!({"lockupViewModel":{"contentId":id,"contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST",
                "metadata":{"lockupMetadataViewModel":{"title":{"content":format!("List {id}")}}}}})
        };
        let data = json!({"contents":[
            lockup("PLsyntheticuser"), lockup("LL"), lockup("WL"), lockup("LM"),
            lockup("RDCLAK5uy_synthetic"), lockup("OLAK5uy_synthetic"),
        ]});
        let summary = |page: &Page| {
            page.items
                .iter()
                .map(|m| {
                    (
                        m.id.clone(),
                        m.kind,
                        m.url.clone(),
                        m.browse_id.clone().unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let www = |id: &str| format!("https://www.youtube.com/playlist?list={id}");
        let music = |id: &str| format!("https://music.youtube.com/playlist?list={id}");
        let row = |id: &str, kind, url: String| (id.to_owned(), kind, url, format!("VL{id}"));
        assert_eq!(
            summary(&parse_page(&data, false)),
            [
                row(
                    "PLsyntheticuser",
                    MediaKind::Playlist,
                    www("PLsyntheticuser")
                ),
                row("LL", MediaKind::Playlist, www("LL")),
                row("WL", MediaKind::Playlist, www("WL")),
                row("LM", MediaKind::Playlist, music("LM")),
                row(
                    "RDCLAK5uy_synthetic",
                    MediaKind::Playlist,
                    music("RDCLAK5uy_synthetic")
                ),
                row(
                    "OLAK5uy_synthetic",
                    MediaKind::Album,
                    music("OLAK5uy_synthetic")
                ),
            ]
        );
        // The same user playlist listed by YouTube Music opens there.
        let page = parse_page(&json!({"contents":[lockup("PLsyntheticuser")]}), true);
        assert_eq!(page.items[0].url, music("PLsyntheticuser"));

        let two_row = |id: &str, page_type: Option<&str>| {
            let mut endpoint = json!({"browseEndpoint":{"browseId":id}});
            if let Some(page_type) = page_type {
                endpoint["browseEndpoint"]["browseEndpointContextSupportedConfigs"] =
                    json!({"browseEndpointContextMusicConfig":{"pageType":page_type}});
            }
            json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":format!("Tile {id}")}]},
                "navigationEndpoint":endpoint}})
        };
        let data = json!({"contents":[
            two_row("VLPLsyntheticmusic", Some("MUSIC_PAGE_TYPE_PLAYLIST")),
            two_row("VLPLsyntheticplain", None),
            two_row("MPREb_synthetic", Some("MUSIC_PAGE_TYPE_ALBUM")),
            two_row("VLLL", Some("MUSIC_PAGE_TYPE_PLAYLIST")),
        ]});
        let tiles = |music_client| {
            parse_page(&data, music_client)
                .items
                .into_iter()
                .map(|m| (m.kind, m.url))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            tiles(false),
            [
                (MediaKind::Playlist, music("PLsyntheticmusic")),
                (MediaKind::Playlist, www("PLsyntheticplain")),
                (
                    MediaKind::Album,
                    "https://music.youtube.com/browse/MPREb_synthetic".into()
                ),
                (MediaKind::Playlist, www("LL")),
            ]
        );
        assert_eq!(
            tiles(true)[1],
            (MediaKind::Playlist, music("PLsyntheticplain"))
        );
        // The page type also counts when it sits on the title link.
        let titled = json!({"contents":[{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Tile",
            "navigationEndpoint":{"browseEndpoint":{"browseId":"VLPLsyntheticmusic",
                "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":
                    {"pageType":"MUSIC_PAGE_TYPE_PLAYLIST"}}}}}]}}}]});
        assert_eq!(
            parse_page(&titled, false).items[0].url,
            music("PLsyntheticmusic")
        );
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap()
    }
    #[tokio::test]
    async fn music_related_requests_a_song_mix_and_parses_its_playlist_panel() {
        let (base, task) = crate::test_http::serve_request(|request| {
            let data = if request.starts_with("GET") {
                return (200, String::new(), br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec());
            } else {
                assert!(request.starts_with("POST /youtubei/v1/next?"));
                let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
                let music = body.pointer("/context/client/clientName").unwrap() == "WEB_REMIX";
                assert_eq!(body["videoId"], "aaaaaaaaaaa");
                if music {
                    assert_eq!(body["playlistId"], "RDAMVMaaaaaaaaaaa");
                    assert_eq!(body["isAudioOnly"], true);
                    json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{"watchNextTabbedResultsRenderer":{"tabs":[{"tabRenderer":{"content":{"musicQueueRenderer":{"content":{"playlistPanelRenderer":{"contents":[
                        {"playlistPanelVideoRenderer":{"videoId":"aaaaaaaaaaa","title":{"runs":[{"text":"Current song"}]}}},
                        {"playlistPanelVideoWrapperRenderer":{"counterpart":[{"counterpartRenderer":{"playlistPanelVideoRenderer":{"videoId":"eeeeeeeeeee","title":{"simpleText":"Alternative video for this same song"}}}}],"primaryRenderer":{"playlistPanelVideoRenderer":{"videoId":"bbbbbbbbbbb","title":{"runs":[{"text":"Next song"}]},"longBylineText":{"runs":[{"text":"Fixture artist"}]},"lengthText":{"simpleText":"3:21"},"menu":{"videoRenderer":{"videoId":"menu-action","title":{"simpleText":"Not a song"}}}}}}},
                        {"playlistPanelVideoRenderer":{"videoId":"ccccccccccc","title":{"simpleText":"Unavailable"},"unplayableText":{"simpleText":"Unavailable"}}},
                        {"playlistPanelVideoRenderer":{"videoId":"ddddddddddd","title":{"simpleText":"Deleted"},"isPlayable":false}},
                        {"playlistPanelVideoRenderer":{"videoId":"bbbbbbbbbbb","title":{"simpleText":"Duplicate"}}}
                    ]}}}}}}]}}}}})
                } else {
                    assert!(body.get("playlistId").is_none());
                    assert!(body.get("isAudioOnly").is_none());
                    json!({"contents":[{"compactVideoRenderer":{"videoId":"bbbbbbbbbbb","title":{"simpleText":"Next video"}}}]})
                }
            };
            (200, String::new(), data.to_string().into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let query = BrowseRequest::Related("aaaaaaaaaaa".into());
        let music = browser.fetch(true, &query).await.unwrap();
        assert_eq!(
            music.items.len(),
            2,
            "ignore unavailable, duplicate and menu entries"
        );
        let next = &music.items[1];
        assert_eq!(next.id, "bbbbbbbbbbb");
        assert_eq!(next.title, "Next song");
        assert_eq!(next.creator, "Fixture artist");
        assert_eq!(next.duration, Some(201));
        assert_eq!(next.kind, MediaKind::Song);
        let video = browser.fetch(false, &query).await.unwrap();
        assert_eq!(video.items.len(), 1);
        assert_eq!(video.items[0].kind, MediaKind::Video);
        task.abort();
    }
    #[tokio::test]
    async fn comments_use_a_given_token_or_fetch_one_and_fall_back_when_it_is_refused() {
        let posts = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen = posts.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            if request.starts_with("GET") {
                return (200, String::new(), br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec());
            }
            assert!(request.starts_with("POST /youtubei/v1/next?"));
            let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body.pointer("/context/client/clientName").unwrap(), "WEB");
            seen.lock().unwrap().push(body.clone());
            let page = |id: &str, next: &str| json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {"continuationItems": [
                {"commentThreadRenderer": {"comment": {"commentRenderer": {"commentId": id, "authorText": {"simpleText": "A"}, "contentText": {"simpleText": "Text"}}}}},
                {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": next}}}}
            ]}}]});
            let data = match (body["videoId"].as_str(), body["continuation"].as_str()) {
                (Some("aaaaaaaaaaa"), None) => crate::comments::tests::watch_response(json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "fresh"}}}})),
                (Some("ccccccccccc"), None) => json!({"contents": {"twoColumnWatchNextResults": {"results": {"results": {"contents": [{"itemSectionRenderer": {"sectionIdentifier": "comment-item-section", "contents": [{"messageRenderer": {"text": {"simpleText": "Comments are turned off."}}}]}}]}}}}}),
                (None, Some("fresh")) => page("c1", "page-2"),
                (None, Some("page-2")) => page("c2", "page-3"),
                (None, Some("expired")) => return (400, String::new(), br#"{"error":{"code":400,"status":"INVALID_ARGUMENT"}}"#.to_vec()),
                other => panic!("unexpected next body {other:?}"),
            };
            (200, String::new(), data.to_string().into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        // No token: the watch response gives one, then the first page.
        let first = browser.comments(Some("aaaaaaaaaaa"), None).await.unwrap();
        assert_eq!(first["comments"][0]["id"], "c1");
        assert_eq!(first["continuation"], "page-2");
        // A continuation is one request with no video ID.
        posts.lock().unwrap().clear();
        let second = browser.comments(None, Some("page-2")).await.unwrap();
        assert_eq!(second["comments"][0]["id"], "c2");
        assert_eq!(posts.lock().unwrap().len(), 1);
        assert!(posts.lock().unwrap()[0].get("videoId").is_none());
        // A refused first-page token falls back to a fresh one for that video.
        let recovered = browser
            .comments(Some("aaaaaaaaaaa"), Some("expired"))
            .await
            .unwrap();
        assert_eq!(recovered["comments"][0]["id"], "c1");
        assert!(browser.comments(None, Some("expired")).await.is_err());
        // Turned off: an empty page with YouTube's notice.
        let off = browser.comments(Some("ccccccccccc"), None).await.unwrap();
        assert_eq!(
            off,
            json!({"comments": [], "notice": "Comments are turned off."})
        );
        assert!(browser.comments(Some("bad"), None).await.is_err());
        assert!(browser.comments(None, None).await.is_err());
        assert!(browser.comments(None, Some("bad token")).await.is_err());
        task.abort();
    }
    #[tokio::test]
    async fn repeated_and_concurrent_searches_share_one_request_per_provider() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            let body = if request.starts_with("GET") {
                r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.into()
            } else {
                count.fetch_add(1, Ordering::SeqCst);
                json!({"contents":[{"videoRenderer":{"videoId":"cached","title":{"simpleText":"Cached"}}}]}).to_string()
            };
            (200, String::new(), body.into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let request = BrowseRequest::Search("repeat".into());
        let (a, b) = tokio::join!(
            browser.fetch(false, &request),
            browser.fetch(false, &request)
        );
        assert_eq!(a.unwrap().items[0].id, "cached");
        assert_eq!(b.unwrap().items[0].id, "cached");
        browser.fetch(false, &request).await.unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "identical searches must share their network result"
        );
        browser.fetch(true, &request).await.unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "Music and YouTube must not share pages"
        );
        browser.invalidate_page(false, &request);
        browser.fetch(false, &request).await.unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "explicit refresh must fetch again"
        );
        task.abort();
    }
    #[tokio::test]
    async fn youtube_channels_open_on_their_videos_tab_and_music_artists_do_not() {
        const CHANNEL: &str = "UCsyntheticchannel0000ab";
        let bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = bodies.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            let body = if request.starts_with("GET") {
                r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.into()
            } else {
                seen.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(request.split_once("\r\n\r\n").unwrap().1.into());
                json!({
                    "metadata":{"channelMetadataRenderer":{"title":"Synthetic Channel"}},
                    "contents":{"twoColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{
                        "selected":true,
                        "content":{"richGridRenderer":{"contents":[
                            {"richItemRenderer":{"content":{"videoRenderer":{
                                "videoId":"aaaaaaaaaaa","title":{"runs":[{"text":"Newest upload"}]}
                            }}}},
                            {"richItemRenderer":{"content":{"videoRenderer":{
                                "videoId":"bbbbbbbbbbb","title":{"runs":[{"text":"Older upload"}]}
                            }}}},
                            {"continuationItemRenderer":{"continuationEndpoint":{
                                "continuationCommand":{"token":"more-uploads"}
                            }}}
                        ]}}
                    }}]}}
                })
                .to_string()
            };
            (200, String::new(), body.into_bytes())
        })
        .await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let request = BrowseRequest::Collection(CHANNEL.into());
        let page = browser.fetch(false, &request).await.unwrap();
        assert_eq!(page.title, "Synthetic Channel · Videos");
        assert_eq!(
            page.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["aaaaaaaaaaa", "bbbbbbbbbbb"]
        );
        assert_eq!(page.continuation.as_deref(), Some("browse:more-uploads"));
        browser.fetch(true, &request).await.unwrap();
        browser
            .fetch(false, &BrowseRequest::Collection("VLPLsynthetic".into()))
            .await
            .unwrap();
        let bodies = bodies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sent: Vec<Value> = bodies
            .iter()
            .map(|body| serde_json::from_str(body).unwrap())
            .collect();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0]["browseId"], CHANNEL);
        assert_eq!(sent[0]["params"], CHANNEL_VIDEOS_PARAMS);
        assert_eq!(sent[1]["browseId"], CHANNEL, "Music keeps the artist page");
        assert!(sent[1].get("params").is_none());
        assert!(sent[2].get("params").is_none(), "playlists are unchanged");
        task.abort();
    }
    #[tokio::test]
    async fn channel_handles_resolve_to_the_channel_videos_tab() {
        const CHANNEL: &str = "UCsyntheticchannel0000ab";
        let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = requests.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            let body = if request.starts_with("GET") {
                r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.into()
            } else {
                seen.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(request.to_owned());
                if request.contains("/navigation/resolve_url") {
                    if request.contains("@missing") {
                        json!({"endpoint":{"urlEndpoint":{"url":"https://www.youtube.com/"}}})
                    } else {
                        json!({"endpoint":{"browseEndpoint":{"browseId":CHANNEL}}})
                    }
                } else {
                    json!({
                        "metadata":{"channelMetadataRenderer":{"title":"Synthetic Channel"}},
                        "contents":{"twoColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{
                            "selected":true,
                            "content":{"richGridRenderer":{"contents":[
                                {"richItemRenderer":{"content":{"videoRenderer":{
                                    "videoId":"aaaaaaaaaaa","title":{"runs":[{"text":"Upload"}]}
                                }}}}
                            ]}}
                        }}]}}
                    })
                }
                .to_string()
            };
            (200, String::new(), body.into_bytes())
        })
        .await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let page = browser
            .fetch(
                false,
                &BrowseRequest::Collection("@synthetic.handle".into()),
            )
            .await
            .unwrap();
        assert_eq!(page.title, "Synthetic Channel · Videos");
        assert_eq!(page.items[0].id, "aaaaaaaaaaa");
        let error = browser
            .fetch(false, &BrowseRequest::Collection("@missing".into()))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("@missing"), "{error}");
        let requests = requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bodies: Vec<Value> = requests
            .iter()
            .map(|r| serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap())
            .collect();
        assert!(requests[0].contains("/youtubei/v1/navigation/resolve_url"));
        assert_eq!(
            bodies[0]["url"],
            "https://www.youtube.com/@synthetic.handle"
        );
        assert_eq!(bodies[1]["browseId"], CHANNEL);
        assert_eq!(bodies[1]["params"], CHANNEL_VIDEOS_PARAMS);
        assert_eq!(requests.len(), 3, "a handle with no channel is not browsed");
        assert!(is_channel_handle("@muyelive"));
        assert!(!is_channel_handle("@ab"));
        assert!(!is_channel_handle("muyelive"));
        assert!(!is_channel_handle("@bad/path"));
        task.abort();
    }

    #[test]
    fn video_cards_remember_the_channel_that_published_them() {
        const CHANNEL: &str = "UCsyntheticchannel0000ab";
        let link = json!({"browseEndpoint":{"browseId":CHANNEL}});
        let page = parse_page(
            &json!({"contents":[
                {"videoRenderer":{
                    "videoId":"aaaaaaaaaaa", "title":{"runs":[{"text":"Classic"}]},
                    "ownerText":{"runs":[{"text":"Synthetic","navigationEndpoint":link}]}
                }},
                {"lockupViewModel":{
                    "contentId":"bbbbbbbbbbb", "contentType":"LOCKUP_CONTENT_TYPE_VIDEO",
                    "metadata":{"lockupMetadataViewModel":{
                        "title":{"content":"Lockup"},
                        "metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{
                            "text":{"content":"Synthetic","commandRuns":[{"onTap":{
                                "innertubeCommand":link
                            }}]}
                        }]}]}}
                    }}
                }},
                {"videoRenderer":{
                    "videoId":"ccccccccccc", "title":{"runs":[{"text":"No byline link"}]},
                    "ownerText":{"runs":[{"text":"Unknown"}]},
                    "menu":{"menuRenderer":{"items":[{"navigationEndpoint":link}]}}
                }},
                {"channelRenderer":{"channelId":CHANNEL, "title":{"simpleText":"Synthetic"}}}
            ]}),
            false,
        );
        let ids: Vec<_> = page.items.iter().map(|m| m.channel_id.as_str()).collect();
        assert_eq!(ids, [CHANNEL, CHANNEL, "", CHANNEL]);
        let unknown = serde_json::to_value(&page.items[2]).unwrap();
        assert!(
            unknown.get("channel_id").is_none(),
            "unknown channels serialize as before"
        );
    }
    #[tokio::test]
    async fn rejected_player_api_recovers_metadata_from_the_watch_page() {
        let (base, task) = crate::test_http::serve_request(|request| {
            let body = if request.starts_with("GET /watch?") {
                r#"var ytInitialPlayerResponse = {"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"abcdefghijk","title":"Playable video","lengthSeconds":"19"},"streamingData":{"formats":[{"url":"https://cdn.test/private?sig=synthetic"}]}};"#.into()
            } else if request.starts_with("GET") {
                r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.into()
            } else {
                json!({"playabilityStatus":{"status":"ERROR","reason":"Video unavailable"}}).to_string()
            };
            (200, String::new(), body.into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let page = browser
            .fetch(false, &BrowseRequest::Details("abcdefghijk".into()))
            .await
            .unwrap();
        assert_eq!(page.items[0].title, "Playable video");
        assert!(!serde_json::to_string(&page).unwrap().contains("synthetic"));
        task.abort();
    }
    #[tokio::test]
    async fn redirected_bootstrap_search_empty_home_and_music_keep_separate_contexts() {
        let bootstraps = Arc::new(AtomicUsize::new(0));
        let count = bootstraps.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            let target = headers.lines().next().unwrap().split_whitespace().nth(1).unwrap();
            let lower = headers.to_ascii_lowercase();
            // Signed out, the only cookie is the consent answer; no session is ever sent.
            let cookies: Vec<&str> = lower.lines().filter(|line| line.starts_with("cookie:")).collect();
            assert_eq!(cookies, ["cookie: socs=cai"]);
            assert!(!lower.contains("\nauthorization:"));
            let music = target.starts_with("/music");
            let version = if music {"music-fixture"} else {"web-fixture"};
            if target.starts_with("/web?") || target.starts_with("/music?") {
                count.fetch_add(1, Ordering::SeqCst);
                return (302, format!("Location: /{}-ready\r\n", if music {"music"} else {"web"}), vec![]);
            }
            if target.ends_with("-ready") {
                let config = json!({"INNERTUBE_CONTEXT":{"client":{"clientVersion":version,"visitorData":"synthetic-visitor"}},"INNERTUBE_API_KEY":"synthetic-key"});
                return (200, String::new(), format!("<script>ytcfg.set({config});</script>").into_bytes());
            }
            if target.contains("/watch?") {
                return (200, String::new(), b"No embedded player metadata".to_vec());
            }
            let body: Value = serde_json::from_str(body).unwrap();
            assert_eq!(body.pointer("/context/client/clientName").unwrap(), if music {"WEB_REMIX"} else {"WEB"});
            assert_eq!(body.pointer("/context/client/clientVersion").unwrap(), version);
            assert!(lower.contains("x-goog-visitor-id: synthetic-visitor"));
            assert!(lower.contains(&format!("x-youtube-client-name: {}", if music {"67"} else {"1"})));
            let data = if body.get("videoId").is_some() {
                if body["videoId"] == "unavailable" {json!({"playabilityStatus":{"status":"ERROR","reason":"Fixture video is private"}})}
                else {json!({"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"synthetic","title":"Fixture details","lengthSeconds":"20"}})}
            } else if body.get("continuation").is_some() {
                assert!(target.contains("/search?"));
                assert_eq!(body["continuation"], "page2");
                json!({"contents":[{"videoRenderer":{"videoId":"synthetic-page2","title":{"simpleText":"Next result"}}}]})
            } else if target.contains("/search?") {
                assert_eq!(body["query"], "fixture & song");
                json!({"contents":[{"videoRenderer":{"videoId":"synthetic","title":{"simpleText":"Fixture result"}}}],"continuationCommand":{"token":"page2"}})
            } else {
                assert_eq!(body["browseId"], if music {"FEmusic_home"} else {"FEwhat_to_watch"});
                json!({"contents":[]})
            };
            (200, "Content-Type: application/json\r\n".into(), data.to_string().into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [format!("{base}/web"), format!("{base}/music")];
        for music in [false, true] {
            let home = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert!(
                home.notice
                    .unwrap()
                    .contains("F2 → Account → Connect browser")
            );
            let results = browser
                .fetch(music, &BrowseRequest::Search("fixture & song".into()))
                .await
                .unwrap();
            assert_eq!(results.items.len(), 1);
            assert_eq!(results.continuation.as_deref(), Some("search:page2"));
            let next = browser
                .fetch(
                    music,
                    &BrowseRequest::Continue(results.continuation.unwrap()),
                )
                .await
                .unwrap();
            assert_eq!(next.items[0].id, "synthetic-page2");
            let details = browser
                .fetch(music, &BrowseRequest::Details("synthetic".into()))
                .await
                .unwrap();
            assert_eq!(details.items[0].title, "Fixture details");
            let error = browser
                .fetch(music, &BrowseRequest::Details("unavailable".into()))
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("Fixture video is private"));
        }
        for category in ["songs", "albums", "artists", "videos", "playlists"] {
            let page = browser
                .fetch(
                    true,
                    &BrowseRequest::MusicSearch {
                        query: "fixture & song".into(),
                        category: category.into(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(page.items.len(), 1);
        }
        assert_eq!(bootstraps.load(Ordering::SeqCst), 4);
        task.abort();
        let _ = task.await;
    }
    #[tokio::test]
    async fn empty_category_shell_follows_its_continuation() {
        let (base, task) = crate::test_http::serve_request(move |request| {
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            let target = headers.lines().next().unwrap().split_whitespace().nth(1).unwrap();
            if target.starts_with("/music?") {
                return (302, "Location: /music-ready\r\n".into(), vec![]);
            }
            if target.ends_with("-ready") {
                let config = json!({"INNERTUBE_CONTEXT":{"client":{"clientVersion":"music-fixture","visitorData":"synthetic-visitor"}},"INNERTUBE_API_KEY":"synthetic-key"});
                return (200, String::new(), format!("<script>ytcfg.set({config});</script>").into_bytes());
            }
            let body: Value = serde_json::from_str(body).unwrap();
            let data = if body.get("continuation").is_some() {
                assert_eq!(body["continuation"], "shelves");
                json!({"contents":[{"musicMultiRowListItemRenderer":{
                    "title":{"runs":[{"text":"Episode"}]},
                    "onTap":{"watchEndpoint":{"videoId":"episode0001"}}}}]})
            } else {
                assert_eq!(body["params"], "podcasts");
                json!({"contents":{"sectionListRenderer":{"continuations":[{"nextContinuationData":{"continuation":"shelves"}}]}}})
            };
            (200, "Content-Type: application/json\r\n".into(), data.to_string().into_bytes())
        })
        .await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [format!("{base}/web"), format!("{base}/music")];
        let page = browser
            .fetch(
                true,
                &BrowseRequest::Category {
                    endpoint: "browse".into(),
                    payload: json!({"browseId":"FEmusic_home","params":"podcasts"}),
                },
            )
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, "episode0001");
        assert!(page.notice.is_none());
        task.abort();
        let _ = task.await;
    }
    #[tokio::test]
    async fn consent_rate_limit_and_rejected_requests_have_actionable_errors() {
        for (status, location, body, expected) in [
            (
                302,
                "Location: https://consent.youtube.com/m?token=synthetic-secret\r\n",
                "",
                "F2 → Account → Connect browser",
            ),
            (429, "", "", "rate limit"),
            (403, "", "", "re-import"),
        ] {
            let (base, task) = crate::test_http::serve_request(move |request| {
                if request.starts_with("GET") && status != 302 {
                    return (
                        200,
                        String::new(),
                        b"ytcfg.set({\"INNERTUBE_CLIENT_VERSION\":\"fixture\"});".to_vec(),
                    );
                }
                (status, location.into(), body.as_bytes().to_vec())
            })
            .await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let error = browser
                .fetch(true, &BrowseRequest::Search("test".into()))
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("synthetic-secret"));
            task.abort();
        }
    }
    #[test]
    fn initial_home_json_is_parsed_without_executing_scripts() {
        for assignment in [
            "var ytInitialData =",
            "window[\"ytInitialData\"] =",
            "window['ytInitialData']=",
            "ytInitialData=",
        ] {
            let html = format!(
                "<script>{assignment} {{\"contents\":[]}}; throw new Error('never execute');</script>"
            );
            assert_eq!(extract_initial_data(&html), Some(json!({"contents":[]})));
        }
        assert!(extract_initial_data("ytInitialData = window.secret;").is_none());
        let browser = Browser::new(
            client(),
            Some(Arc::new(Session {
                cookies: vec![],
                account: "synthetic".into(),
                imported_at: 0,
            })),
            0,
        );
        assert!(
            browser
                .check_session(
                    &json!({"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}})
                )
                .is_err()
        );
    }
    #[tokio::test]
    async fn home_refresh_changes_top_card_even_when_service_repeats_the_same_feed() {
        let data = json!({
            "contents": [
                {"videoRenderer":{"videoId":"a","title":{"simpleText":"A"}}},
                {"videoRenderer":{"videoId":"b","title":{"simpleText":"B"}}},
                {"videoRenderer":{"videoId":"c","title":{"simpleText":"C"}}}
            ],
            "continuationCommand":{"token":"next-page"}
        });
        let (base, task) = crate::test_http::serve_request(move |request| {
            let body = if request.starts_with("GET") {
                format!("ytcfg.set({{\"INNERTUBE_CLIENT_VERSION\":\"fixture\"}});var ytInitialData = {data};")
            } else {
                data.to_string()
            };
            (200, String::new(), body.into_bytes())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let mut previous = [None, None];
        for _ in 0..10 {
            for music in [false, true] {
                // Clones share the previous order, as they do for mobile RPC calls.
                let page = browser
                    .clone()
                    .fetch(music, &BrowseRequest::Home)
                    .await
                    .unwrap();
                let first = &mut previous[usize::from(music)];
                assert_ne!(Some(page.items[0].id.clone()), *first);
                *first = Some(page.items[0].id.clone());
                let mut ids: Vec<_> = page.items.iter().map(|item| item.id.as_str()).collect();
                ids.sort_unstable();
                assert_eq!(ids, ["a", "b", "c"]);
                assert_eq!(page.continuation.as_deref(), Some("browse:next-page"));
                assert!(page.notice.is_none());
            }
        }
        // Other request types retain the provider's ranking/pagination order.
        for request in [
            BrowseRequest::Search("fixture".into()),
            BrowseRequest::Continue("browse:next-page".into()),
        ] {
            let page = browser.fetch(false, &request).await.unwrap();
            assert_eq!(
                page.items
                    .iter()
                    .map(|item| item.id.as_str())
                    .collect::<Vec<_>>(),
                ["a", "b", "c"]
            );
        }
        task.abort();
    }
    #[test]
    fn home_shuffle_accepts_empty_and_single_card_pages() {
        let browser = Browser::new(client(), None, 0);
        let mut page = parse_page(&json!({"contents":[]}), false);
        browser.shuffle_home(false, &mut page);
        assert!(page.items.is_empty());
        let mut page = parse_page(
            &json!({"contents":[{"videoRenderer":{"videoId":"only","title":{"simpleText":"Only"}}}]}),
            false,
        );
        for _ in 0..2 {
            browser.shuffle_home(false, &mut page);
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].id, "only");
        }
    }
    #[tokio::test]
    async fn home_uses_fresh_html_feed_once_and_then_requests_new_data() {
        for music in [false, true] {
            let gets = Arc::new(AtomicUsize::new(0));
            let posts = Arc::new(AtomicUsize::new(0));
            let (g, p) = (gets.clone(), posts.clone());
            let (base,task) = crate::test_http::serve_request(move |request| {
                let id = if request.starts_with("GET") {g.fetch_add(1,Ordering::SeqCst); "html-home"}
                    else {p.fetch_add(1,Ordering::SeqCst); "fresh-home"};
                let data = json!({"contents":[{"videoRenderer":{"videoId":id,"title":{"simpleText":"Recommendation"}}}],"continuationCommand":{"token":"next-page"}});
                let body = if request.starts_with("GET") {
                    format!("ytcfg.set({{\"INNERTUBE_CLIENT_VERSION\":\"fixture\"}});var ytInitialData = {data};")
                } else {data.to_string()};
                (200,String::new(),body.into_bytes())
            }).await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let first = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert_eq!(first.items[0].id, "html-home");
            assert_eq!(first.continuation.as_deref(), Some("browse:next-page"));
            assert_eq!(
                posts.load(Ordering::SeqCst),
                0,
                "initial home should need only one request"
            );
            let second = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert_eq!(second.items[0].id, "fresh-home");
            assert_eq!(gets.load(Ordering::SeqCst), 1);
            assert_eq!(posts.load(Ordering::SeqCst), 1);
            // A bootstrap loaded by another endpoint cannot provide an old Home snapshot.
            browser.invalidate(music).await;
            browser.bootstrap(music).await.unwrap();
            (if music { &browser.music } else { &browser.web })
                .lock()
                .await
                .as_mut()
                .unwrap()
                .loaded = Instant::now() - Duration::from_secs(61);
            let third = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert_eq!(third.items[0].id, "fresh-home");
            assert_eq!(posts.load(Ordering::SeqCst), 2);
            task.abort();
        }
    }
    #[tokio::test]
    async fn stale_context_renews_once_and_expired_context_refreshes_before_use() {
        let gets = Arc::new(AtomicUsize::new(0));
        let posts = Arc::new(AtomicUsize::new(0));
        let (g, p) = (gets.clone(), posts.clone());
        let (base, task) = crate::test_http::serve_request(move |request| {
            if request.starts_with("GET") {
                let n = g.fetch_add(1, Ordering::SeqCst) + 1;
                return (200, String::new(), format!("ytcfg.set({{\"INNERTUBE_CLIENT_VERSION\":\"v{n}\"}});").into_bytes());
            }
            p.fetch_add(1, Ordering::SeqCst);
            if request.contains("x-youtube-client-version: v1") {
                return (400, String::new(), vec![]);
            }
            (200, String::new(), br#"{"contents":[{"videoRenderer":{"videoId":"recovered","title":{"simpleText":"Recovered"}}}]}"#.to_vec())
        }).await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let page = browser
            .fetch(false, &BrowseRequest::Search("test".into()))
            .await
            .unwrap();
        assert_eq!(page.items[0].id, "recovered");
        assert_eq!(gets.load(Ordering::SeqCst), 2);
        assert_eq!(posts.load(Ordering::SeqCst), 2);
        browser.web.lock().await.as_mut().unwrap().loaded =
            Instant::now() - Duration::from_secs(1801);
        browser.invalidate_page(false, &BrowseRequest::Search("test".into()));
        browser
            .fetch(false, &BrowseRequest::Search("test".into()))
            .await
            .unwrap();
        assert_eq!(gets.load(Ordering::SeqCst), 3);
        // Refreshing WEB must not prime/replace the Music context.
        assert!(browser.music.lock().await.is_none());
        task.abort();
    }
    #[tokio::test]
    async fn bare_home_shell_recovers_without_refresh_and_explicit_notice_is_not_retried() {
        for music in [false, true] {
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let (base, task) = crate::test_http::serve_request(move |request| {
                if request.starts_with("GET") {
                    return (200, String::new(), br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec());
                }
                let n = count.fetch_add(1, Ordering::SeqCst);
                let data = match n {
                    0 => json!({"contents": []}),
                    1 => json!({"contents":[{"videoRenderer":{"videoId":"home","title":{"simpleText":"Recovered Home"}}}]}),
                    _ => json!({"backgroundPromoRenderer":{"bodyText":{"simpleText":"Turn on watch history"}}}),
                };
                (200, String::new(), data.to_string().into_bytes())
            }).await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let page = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert_eq!(page.items[0].id, "home");
            assert_eq!(calls.load(Ordering::SeqCst), 2);
            let page = browser.fetch(music, &BrowseRequest::Home).await.unwrap();
            assert_eq!(page.notice.as_deref(), Some("Turn on watch history"));
            assert_eq!(calls.load(Ordering::SeqCst), 3);
            task.abort();
        }
    }
    #[tokio::test]
    async fn interrupted_bootstrap_and_api_bodies_retry_then_recover() {
        for bootstrap in [false, true] {
            let calls = Arc::new(AtomicUsize::new(0));
            let observed = calls.clone();
            let (base, task) = crate::test_http::serve_raw_request(move |request| {
                let get = request.starts_with("GET");
                if get == bootstrap && observed.fetch_add(1, Ordering::SeqCst) == 0 {
                    return b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n{partial".to_vec();
                }
                let body = if get { r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"# }
                    else { r#"{"contents":[{"videoRenderer":{"videoId":"recovered","title":{"simpleText":"Recovered"}}}]}"# };
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
            }).await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let request = BrowseRequest::Search("fixture".into());
            let error = browser.fetch(false, &request).await.unwrap_err();
            assert!(error.is::<FeedRetry>(), "{error}");
            assert_eq!(
                browser.fetch(false, &request).await.unwrap().items[0].id,
                "recovered"
            );
            task.abort();
        }
    }

    #[tokio::test]
    async fn archived_and_upcoming_broadcast_details_are_not_current_live_streams() {
        for (flags, broadcast, expected) in [
            (
                json!({}),
                json!({"isLiveNow":false,"endTimestamp":"2020-01-01T00:00:00Z"}),
                false,
            ),
            (json!({}), json!({}), false),
            (json!({"isUpcoming":true}), json!({"isLiveNow":true}), false),
            (json!({"isLive":true}), json!({}), true),
            (json!({}), json!({"isLiveNow":true}), true),
        ] {
            let (base, task) = crate::test_http::serve_request(move |_| {
                let mut details = json!({"videoId":"abcdefghijk","title":"Broadcast fixture","isLiveContent":true,"lengthSeconds":"60"});
                for (name,value) in flags.as_object().unwrap() { details[name] = value.clone(); }
                let data = json!({"videoDetails":details,"microformat":{"playerMicroformatRenderer":{"liveBroadcastDetails":broadcast}},"playabilityStatus":{"status":"OK"}});
                (200, String::new(), format!("var ytInitialPlayerResponse = {data};").into_bytes())
            }).await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let result = browser
                .fetch(false, &BrowseRequest::Details("abcdefghijk".into()))
                .await;
            task.abort();
            assert_eq!(result.unwrap().items[0].live, expected);
        }
    }

    #[tokio::test]
    async fn details_obey_watch_page_rate_limits_without_an_api_fallback() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let (base, task) = crate::test_http::serve_request(move |request| {
            observed.fetch_add(1, Ordering::SeqCst);
            if request.starts_with("GET /watch?") {
                (429, "Retry-After: 120\r\n".into(), vec![])
            } else if request.starts_with("GET") {
                (
                    200,
                    String::new(),
                    br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec(),
                )
            } else {
                (
                    200,
                    String::new(),
                    br#"{"videoDetails":{"videoId":"abcdefghijk","title":"Unexpected fallback"}}"#
                        .to_vec(),
                )
            }
        })
        .await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base];
        let result = browser
            .fetch(false, &BrowseRequest::Details("abcdefghijk".into()))
            .await;
        task.abort();
        let error = result.expect_err("Watch-page cooldown must not be bypassed");
        assert_eq!(
            error.downcast_ref::<FeedRetry>().unwrap().after,
            Duration::from_secs(120)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn transient_statuses_retry_after_and_permanent_errors_are_distinguished() {
        for (status, headers, body, retry, minimum) in [
            (503, "", "", true, 0),
            (408, "", "", true, 0),
            (429, "Retry-After: 120\r\n", "", true, 120),
            (429, "", "", true, 60),
            (200, "", r#"{"error":{"code":503}}"#, true, 0),
            (200, "", "{incomplete", true, 5),
            (403, "", "", false, 0),
            (401, "", "", false, 0),
            (404, "", "", false, 0),
            (400, "", "", false, 0),
        ] {
            let posts = Arc::new(AtomicUsize::new(0));
            let count = posts.clone();
            let (base, task) = crate::test_http::serve_request(move |request| {
                if request.starts_with("GET") {
                    return (
                        200,
                        String::new(),
                        br#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"fixture"});"#.to_vec(),
                    );
                }
                count.fetch_add(1, Ordering::SeqCst);
                (status, headers.into(), body.as_bytes().to_vec())
            })
            .await;
            let mut browser = Browser::new(client(), None, 0);
            browser.origins = [base.clone(), base];
            let error = browser
                .fetch(false, &BrowseRequest::Home)
                .await
                .unwrap_err();
            assert_eq!(error.is::<FeedRetry>(), retry, "HTTP {status}: {error}");
            if retry {
                assert!(
                    error.downcast_ref::<FeedRetry>().unwrap().after
                        >= Duration::from_secs(minimum)
                );
            }
            assert_eq!(
                posts.load(Ordering::SeqCst),
                if status == 400 { 2 } else { 1 }
            );
            task.abort();
        }
    }
    #[tokio::test]
    async fn bootstrap_rate_limits_http_dates_and_transport_failures_are_retryable() {
        let date = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(120));
        let (base, task) = crate::test_http::serve_request(move |request| {
            // Signed out, the consent answer is the only cookie sent.
            let lower = request.to_ascii_lowercase();
            let cookies: Vec<&str> = lower
                .lines()
                .filter(|line| line.starts_with("cookie:"))
                .collect();
            assert_eq!(cookies, ["cookie: socs=cai"]);
            (429, format!("Retry-After: {date}\r\n"), vec![])
        })
        .await;
        let mut browser = Browser::new(client(), None, 0);
        browser.origins = [base.clone(), base.clone()];
        let error = browser
            .fetch(false, &BrowseRequest::Home)
            .await
            .unwrap_err();
        let delay = error.downcast_ref::<FeedRetry>().unwrap().after;
        assert!(delay > Duration::from_secs(115) && delay <= Duration::from_secs(120));
        task.abort();
        let _ = task.await;
        let error = browser
            .fetch(false, &BrowseRequest::Home)
            .await
            .unwrap_err();
        assert!(error.is::<FeedRetry>(), "{error}");
        assert!(error.to_string().contains("cannot reach"));
        assert!(!error.to_string().contains("?"));
    }
    #[test]
    fn empty_feed_preserves_service_message_without_terminal_controls() {
        let page = parse_page(
            &json!({"contents":{"backgroundPromoRenderer":{"bodyText":{"simpleText":"Turn on watch history\u{001b}[31m"}}}}),
            false,
        );
        let message = page.notice.unwrap();
        assert!(message.contains("Turn on watch history"));
        assert!(!message.contains('\u{001b}'));
    }
}

#[cfg(test)]
mod category_tests {
    use super::*;
    #[test]
    fn video_metadata_preserves_server_counts_and_dates_without_an_extra_request() {
        let page = parse_page(
            &json!({"contents":[{"videoRenderer":{
                "videoId":"fixture", "title":{"simpleText":"Video"},
                "viewCountText":{"simpleText":"12,345 views"},
                "publishedTimeText":{"simpleText":"3 days ago"}
            }}]}),
            false,
        );
        assert_eq!(page.items[0].views_text, "12,345 views");
        assert_eq!(page.items[0].published_text, "3 days ago");
    }

    #[tokio::test]
    async fn personal_playlist_sources_require_a_session_before_any_network_request() {
        let browser = Browser::new(crate::http_client(None).unwrap(), None, 0);
        for music in [false, true] {
            let error = browser
                .fetch(music, &BrowseRequest::Playlists)
                .await
                .unwrap_err()
                .to_string();
            assert!(error.to_lowercase().contains("sign in"), "{error}");
        }
    }
    #[test]
    fn shelves_keep_labels_thumbnail_variants_and_real_category_payloads() {
        let page = parse_page(
            &json!({"contents":[
                {"chipCloudChipRenderer":{"text":{"simpleText":"Music"},"navigationEndpoint":{"browseEndpoint":{"browseId":"FEwhat_to_watch","params":"server-filter"}}}},
                {"musicCarouselShelfRenderer":{"header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":"Listen again"}]}}},"contents":[
                    {"musicResponsiveListItemRenderer":{"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song"}]}}}],"playlistItemData":{"videoId":"fixture"},"thumbnail":{"thumbnails":[{"url":"https://cdn.test/small","width":120,"height":120},{"url":"https://cdn.test/large","width":600,"height":600}]}}}
                ]}},
                {"continuationCommand":{"token":"next"}}
            ]}),
            true,
        );
        assert_eq!(page.items[0].section, "Listen again");
        assert_eq!(page.items[0].thumbnails.len(), 2);
        assert_eq!(page.categories[0].title, "Music");
        let BrowseRequest::Category { endpoint, payload } = &page.categories[0].request else {
            panic!("category was lost")
        };
        assert_eq!(endpoint, "browse");
        assert_eq!(payload["params"], "server-filter");
        assert_eq!(page.continuation.as_deref(), Some("next"));
    }

    #[test]
    fn channel_avatar_is_kept_for_the_creator_and_never_used_as_video_artwork() {
        let page = parse_page(
            &json!({"contents":[{"videoRenderer":{
                "videoId":"aaaaaaaaaaa", "title":{"simpleText":"Video"},
                "thumbnail":{"thumbnails":[{"url":"https://i.ytimg.com/vi/aaaaaaaaaaa/hq.jpg","width":480,"height":360}]},
                "ownerText":{"runs":[{"text":"Synthetic Channel"}]},
                "channelThumbnailSupportedRenderers":{"channelThumbnailWithLinkRenderer":{"thumbnail":{"thumbnails":[
                    {"url":"https://yt3.ggpht.com/synthetic=s48-c-k","width":48,"height":48},
                    {"url":"https://yt3.ggpht.com/synthetic=s88-c-k","width":88,"height":88}
                ]}}}
            }}]}),
            false,
        );
        let item = &page.items[0];
        assert_eq!(item.creator, "Synthetic Channel");
        assert_eq!(
            item.channel_thumbnail,
            "https://yt3.ggpht.com/synthetic=s88-c-k"
        );
        assert_eq!(item.thumbnail, "https://i.ytimg.com/vi/aaaaaaaaaaa/hq.jpg");
        assert!(
            item.thumbnails.iter().all(|t| !t.url.contains("ggpht")),
            "avatar URLs must not leak into video artwork: {:?}",
            item.thumbnails
        );
    }

    #[test]
    fn lockup_card_keeps_its_creator_avatar_apart_from_the_artwork() {
        let page = parse_page(
            &json!({"contents":[{"lockupViewModel":{
                "contentId":"ccccccccccc", "contentType":"LOCKUP_CONTENT_TYPE_VIDEO",
                "contentImage":{"thumbnailViewModel":{"image":{"sources":[
                    {"url":"https://i.ytimg.com/vi/ccccccccccc/hq.jpg","width":480,"height":360}
                ]}}},
                "metadata":{"lockupMetadataViewModel":{
                    "title":{"content":"Lockup video"},
                    "image":{"decoratedAvatarViewModel":{"avatar":{"avatarViewModel":{"image":{"sources":[
                        {"url":"https://yt3.ggpht.com/lockup=s68-c-k","width":68,"height":68}
                    ]}}}}},
                    "metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{"text":{"content":"Lockup Channel"}}]}]}}
                }}
            }}]}),
            false,
        );
        let item = &page.items[0];
        assert_eq!(item.creator, "Lockup Channel");
        assert_eq!(
            item.channel_thumbnail,
            "https://yt3.ggpht.com/lockup=s68-c-k"
        );
        assert_eq!(item.thumbnail, "https://i.ytimg.com/vi/ccccccccccc/hq.jpg");
        assert!(
            item.thumbnails.iter().all(|t| !t.url.contains("ggpht")),
            "avatar URLs must not leak into video artwork: {:?}",
            item.thumbnails
        );
    }

    #[test]
    fn lockup_cards_keep_their_creator_avatar_apart_from_the_video_artwork() {
        let avatar = |url: &str| {
            json!({"avatarViewModel":{"image":{"sources":[
                {"url":url,"width":68,"height":68}
            ]}}})
        };
        let lockup = |id: &str, image: Value| {
            json!({"lockupViewModel":{
                "contentId":id, "contentType":"LOCKUP_CONTENT_TYPE_VIDEO",
                "contentImage":{"thumbnailViewModel":{"image":{"sources":[
                    {"url":format!("https://i.ytimg.com/vi/{id}/hq.jpg"),"width":480,"height":270}
                ]}}},
                "metadata":{"lockupMetadataViewModel":{
                    "title":{"content":"Modern card"},
                    "image":image,
                    "metadata":{"contentMetadataViewModel":{"metadataRows":[
                        {"metadataParts":[{"text":{"content":"Synthetic Channel"}}]}
                    ]}}
                }}
            }})
        };
        let page = parse_page(
            &json!({"contents":[
                lockup("aaaaaaaaaaa", json!({"decoratedAvatarViewModel":{
                    "avatar":avatar("https://yt3.ggpht.com/synthetic=s68-c-k")
                }})),
                lockup("bbbbbbbbbbb", json!({"avatarStackViewModel":{"avatars":[
                    avatar("//yt3.ggpht.com/first=s68-c-k"),
                    avatar("https://yt3.ggpht.com/second=s68-c-k")
                ]}})),
                lockup("ccccccccccc", json!({}))
            ]}),
            false,
        );
        assert_eq!(page.items.len(), 3);
        assert_eq!(
            page.items[0].channel_thumbnail,
            "https://yt3.ggpht.com/synthetic=s68-c-k"
        );
        assert_eq!(
            page.items[1].channel_thumbnail,
            "https://yt3.ggpht.com/first=s68-c-k"
        );
        assert!(page.items[2].channel_thumbnail.is_empty());
        for item in &page.items {
            assert_eq!(
                item.thumbnail,
                format!("https://i.ytimg.com/vi/{}/hq.jpg", item.id)
            );
            assert!(item.thumbnails.iter().all(|t| !t.url.contains("ggpht")));
        }
    }

    #[test]
    fn current_broadcast_cards_are_live_but_premieres_and_archives_are_not() {
        let badge = |style: &str, text: &str| {
            json!({"thumbnailOverlayBadgeViewModel":{"thumbnailBadges":[
                {"thumbnailBadgeViewModel":{"text":text,"badgeStyle":style}}
            ]}})
        };
        let lockup = |id: &str, kind: &str, title: &str, overlays: Value| {
            json!({"lockupViewModel":{
                "contentId":id, "contentType":kind,
                "contentImage":{"thumbnailViewModel":{"overlays":overlays}},
                "metadata":{"lockupMetadataViewModel":{"title":{"content":title}}}
            }})
        };
        let classic = |id: &str, title: &str, extra: Value| {
            let mut card = json!({"videoId":id,"title":{"runs":[{"text":title}]}});
            card.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({"videoRenderer":card})
        };
        let page = parse_page(
            &json!({"contents":[
                lockup("aaaaaaaaaaa", "LOCKUP_CONTENT_TYPE_VIDEO", "Lockup on air",
                    json!([badge("THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE", "LIVE")])),
                lockup("bbbbbbbbbbb", "LOCKUP_CONTENT_TYPE_VIDEO", "LIVE in the title only",
                    json!([badge("THUMBNAIL_OVERLAY_BADGE_STYLE_DEFAULT", "1:02:03")])),
                lockup("ccccccccccc", "LOCKUP_CONTENT_TYPE_VIDEO", "Lockup premiere",
                    json!([badge("THUMBNAIL_OVERLAY_BADGE_STYLE_DEFAULT", "UPCOMING")])),
                lockup("PLsynthetic", "LOCKUP_CONTENT_TYPE_PLAYLIST", "Playlist",
                    json!([badge("THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE", "LIVE")])),
                classic("ddddddddddd", "Classic badge", json!({"badges":[
                    {"metadataBadgeRenderer":{"style":"BADGE_STYLE_TYPE_LIVE_NOW","label":"LIVE"}}
                ]})),
                classic("eeeeeeeeeee", "Classic overlay", json!({"thumbnailOverlays":[
                    {"thumbnailOverlayTimeStatusRenderer":{"style":"LIVE","text":{"simpleText":"LIVE"}}}
                ]})),
                classic("fffffffffff", "Classic premiere", json!({"thumbnailOverlays":[
                    {"thumbnailOverlayTimeStatusRenderer":{"style":"UPCOMING"}}
                ]})),
                classic("ggggggggggg", "Unbadged first", json!({})),
                lockup("ggggggggggg", "LOCKUP_CONTENT_TYPE_VIDEO", "Badged duplicate",
                    json!([badge("THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE", "LIVE")]))
            ]}),
            false,
        );
        let live = page
            .items
            .iter()
            .map(|item| (item.id.as_str(), item.live))
            .collect::<Vec<_>>();
        assert_eq!(
            live,
            [
                ("aaaaaaaaaaa", true),
                ("bbbbbbbbbbb", false),
                ("ccccccccccc", false),
                ("PLsynthetic", false),
                ("ddddddddddd", true),
                ("eeeeeeeeeee", true),
                ("fffffffffff", false),
                ("ggggggggggg", true),
            ]
        );
    }

    #[test]
    fn channel_search_results_accept_protocol_relative_pictures() {
        let page = parse_page(
            &json!({"contents":[{"channelRenderer":{
                "channelId":"UCsynthetic", "title":{"simpleText":"Synthetic Channel"},
                "thumbnail":{"thumbnails":[
                    {"url":"//yt3.googleusercontent.com/synthetic=s176-c-k","width":176,"height":176}
                ]}
            }}]}),
            false,
        );
        assert_eq!(
            page.items[0].thumbnail,
            "https://yt3.googleusercontent.com/synthetic=s176-c-k"
        );
    }

    #[test]
    fn missing_channel_avatar_stays_empty_so_the_model_serializes_as_before() {
        let page = parse_page(
            &json!({"contents":[{"videoRenderer":{"videoId":"bbbbbbbbbbb","title":{"simpleText":"Plain"}}}]}),
            false,
        );
        assert!(page.items[0].channel_thumbnail.is_empty());
        let value = serde_json::to_value(&page.items[0]).unwrap();
        assert!(value.get("channel_thumbnail").is_none());
    }
}

#[cfg(test)]
#[path = "collection_tests.rs"]
mod collection_tests;

#[cfg(test)]
#[path = "membership_tests.rs"]
mod membership_tests;
