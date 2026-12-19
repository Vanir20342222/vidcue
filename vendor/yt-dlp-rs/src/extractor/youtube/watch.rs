//! Upstream `YoutubeIE._real_extract`'s acquisition: the watch page, its
//! `ytcfg`, initial data and player response, then one player API request
//! per requested InnerTube client (`_extract_player_responses`), whose
//! responses feed [`super::streams`].
use super::{challenge, innertube, streams};
use crate::{Error, Result};
use regex::Regex;
use reqwest::blocking::Client;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;
use url::Url;

/// `_DEFAULT_CLIENTS`, `_DEFAULT_JSLESS_CLIENTS` and `_DEFAULT_AUTHED_CLIENTS`.
const DEFAULT_CLIENTS: [&str; 3] = ["tv_samsung", "visionos", "web"];
const DEFAULT_JSLESS_CLIENTS: [&str; 1] = ["visionos"];
const DEFAULT_AUTHED_CLIENTS: [&str; 3] = ["web_embedded", "tv_samsung", "web"];
const WEBPAGE_CLIENT: &str = "web";
const EJS_WIKI_URL: &str = "https://github.com/yt-dlp/yt-dlp/wiki/EJS";
/// `_PLAYER_JS_VARIANT_MAP['main']`.
const MAIN_PLAYER_VARIANT: &str = "player_ias.vflset/en_US/base.js";
/// `_PLAYER_JS_VARIANT_MAP_BY_STS_SUFFIX['']` paths (5-digit STS players).
const UNSUFFIXED_PLAYER_VARIANTS: [&str; 26] = [
    "player_ias.vflset/en_US/base.js",
    "player_ias_tcc.vflset/en_US/base.js",
    "player_ias_tce.vflset/en_US/base.js",
    "player_es6.vflset/en_US/base.js",
    "player_es6_tcc.vflset/en_US/base.js",
    "player_es6_tce.vflset/en_US/base.js",
    "tv-player-ias.vflset/tv-player-ias.js",
    "tv-player-ias-tcc.vflset/tv-player-ias-tcc.js",
    "tv-player-ias-tce.vflset/tv-player-ias-tce.js",
    "tv-player-es6.vflset/tv-player-es6.js",
    "tv-player-es6-tcc.vflset/tv-player-es6-tcc.js",
    "tv-player-es6-tce.vflset/tv-player-es6-tce.js",
    "player-plasma-ias-phone-en_US.vflset/base.js",
    "player-plasma-ias-phone-tcc-en_US.vflset/base.js",
    "player-plasma-ias-phone-tce-en_US.vflset/base.js",
    "player-plasma-es6-en_US.vflset/base.js",
    "player-plasma-es6-tcc-en_US.vflset/base.js",
    "player-plasma-es6-tce-en_US.vflset/base.js",
    "player_embed.vflset/en_US/base.js",
    "player_embed_tcc.vflset/en_US/base.js",
    "player_embed_tce.vflset/en_US/base.js",
    "player_embed_es6.vflset/en_US/base.js",
    "player_embed_es6_tcc.vflset/en_US/base.js",
    "player_embed_es6_tce.vflset/en_US/base.js",
    "house_brand_player.vflset/en_US/base.js",
    "house_brand_player_es6.vflset/en_US/base.js",
];
/// `_PLAYER_JS_VARIANT_MAP_BY_STS_SUFFIX['001']` paths (8-digit STS players).
const SUFFIXED_PLAYER_VARIANTS: [&str; 8] = [
    "player_ias_tcl.vflset/en_US/base.js",
    "player_es6_tcl.vflset/en_US/base.js",
    "tv-player-ias-tcl.vflset/tv-player-ias-tcl.js",
    "tv-player-es6-tcl.vflset/tv-player-es6-tcl.js",
    "player-plasma-ias-phone-tcl-en_US.vflset/base.js",
    "player-plasma-es6-tcl-en_US.vflset/base.js",
    "player_embed_tcl.vflset/en_US/base.js",
    "player_embed_es6_tcl.vflset/en_US/base.js",
];
/// Upstream's default `player_js_variant` overrides for 8-digit STS players
/// (`_DEFAULT_PLAYER_JS_VARIANT_BY_STS_SUFFIX['001']` and
/// `_DEFAULT_PLAYER_JS_VARIANT_OVERRIDES`): `tcl`, except player `75013312`
/// (`tv_tcl`). 5-digit players keep this crate's `main` variant; upstream
/// solves those as `tv`, which this crate has not qualified.
const TCL_PLAYER_VARIANT: &str = "player_ias_tcl.vflset/en_US/base.js";
const TV_TCL_PLAYER_VARIANT: &str = "tv-player-ias-tcl.vflset/tv-player-ias-tcl.js";
const TV_TCL_PLAYER_IDS: [&str; 1] = ["75013312"];

/// Whether `_report_pot_format_skipped` only writes a debug message.
pub(super) fn is_default_client(client: &str) -> bool {
    DEFAULT_CLIENTS.contains(&client) || DEFAULT_AUTHED_CLIENTS.contains(&client)
}

/// `extract_ytcfg`: `ytcfg\.set\s*\(\s*({.+?})\s*\)\s*;`.
pub(super) fn extract_ytcfg(webpage: &str) -> Map<String, Value> {
    static YTCFG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)ytcfg\.set\s*\(\s*(\{.+?\})\s*\)\s*;").unwrap());
    YTCFG
        .captures(webpage)
        .and_then(|found| serde_json::from_str::<Value>(&found[1]).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// `_search_json(START, webpage, NAME, video_id, fatal=False)`.
fn search_initial(webpage: &str, start: &Regex, name: &str) -> Option<Value> {
    match super::super::search_json(start, webpage, false) {
        Some(Some(value)) => Some(value),
        Some(None) => {
            crate::screen::warning(&format!(
                "[youtube] Unable to extract {name} - Failed to parse JSON"
            ));
            None
        }
        None => {
            super::super::search_warning("youtube", name);
            None
        }
    }
}

/// The default `ytcfg` of a client (`_get_default_ytcfg`) as JSON.
fn default_ytcfg(client: &innertube::ClientConfig) -> Map<String, Value> {
    let mut ytcfg = Map::new();
    let context: Value = serde_json::from_str(client.context).unwrap_or(Value::Null);
    ytcfg.insert("INNERTUBE_CONTEXT".into(), context);
    ytcfg.insert(
        "INNERTUBE_CONTEXT_CLIENT_NAME".into(),
        client.client_name_id.into(),
    );
    ytcfg
}

/// `_ytcfg_get_safe`: a `ytcfg` value, else the client default's.
fn ytcfg_value<'a>(
    ytcfg: &'a Map<String, Value>,
    default: &'a Map<String, Value>,
    path: &[&str],
) -> Option<&'a Value> {
    let get = |map: &'a Map<String, Value>| {
        let mut value = map.get(path[0])?;
        for key in &path[1..] {
            value = value.get(*key)?;
        }
        Some(value).filter(|value| match value {
            Value::Null => false,
            Value::String(text) => !text.is_empty(),
            Value::Number(number) => number.as_f64() != Some(0.0),
            _ => true,
        })
    };
    get(ytcfg).or_else(|| get(default))
}

/// `_extract_player_url`: `PLAYER_JS_URL` (else a `jsUrl`) under
/// `_construct_player_url` with upstream's default variant overrides.
fn player_url(ytcfgs: &[&Map<String, Value>]) -> Option<String> {
    let found = ytcfgs
        .iter()
        .find_map(|ytcfg| ytcfg.get("PLAYER_JS_URL").and_then(Value::as_str))
        .or_else(|| {
            ytcfgs.iter().find_map(|ytcfg| {
                ytcfg
                    .get("WEB_PLAYER_CONTEXT_CONFIGS")?
                    .as_object()?
                    .values()
                    .find_map(|config| config.get("jsUrl")?.as_str())
            })
        })?;
    construct_player_url(found)
}

/// Which STS family (`_PLAYER_JS_VARIANT_MAP_BY_STS_SUFFIX` key) a player path
/// belongs to; `en_US` matches any locale, as in `_get_player_id_variant_and_path`.
fn sts_suffix(path: &str) -> Option<&'static str> {
    let matches = |known: &str| {
        known == path
            || known.split_once("en_US").is_some_and(|(head, tail)| {
                path.len() > head.len() + tail.len()
                    && path.starts_with(head)
                    && path.ends_with(tail)
                    && path[head.len()..path.len() - tail.len()]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
    };
    if SUFFIXED_PLAYER_VARIANTS.iter().any(|known| matches(known)) {
        Some("001")
    } else if UNSUFFIXED_PLAYER_VARIANTS
        .iter()
        .any(|known| matches(known))
    {
        Some("")
    } else {
        None
    }
}

/// `_construct_player_url(player_url=...)` with the default overrides. The
/// solved player must belong to the same STS family as the page's player:
/// YouTube encrypts stream URLs for the `signatureTimestamp` the request
/// sends, and `tcl` and `ias` players of one ID give different solutions.
/// An unknown variant keeps its actual URL.
fn construct_player_url(found: &str) -> Option<String> {
    static PLAYER_ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/s/player/(?P<id>[a-fA-F0-9]{8,})/").unwrap());
    let id = PLAYER_ID.captures(found)?["id"].to_owned();
    let base = Url::parse("https://www.youtube.com").ok()?;
    let path = found
        .split_once(&format!("/s/player/{id}/"))
        .map_or("", |(_, path)| path)
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let variant = match sts_suffix(path) {
        Some("001") if TV_TCL_PLAYER_IDS.contains(&id.as_str()) => TV_TCL_PLAYER_VARIANT,
        Some("001") => TCL_PLAYER_VARIANT,
        Some(_) => MAIN_PLAYER_VARIANT,
        None => path,
    };
    if variant.is_empty() {
        return None;
    }
    base.join(&format!("/s/player/{id}/{variant}"))
        .ok()
        .map(String::from)
}

/// `_extract_signature_timestamp`: `signatureTimestamp`/`sts` in the player JS.
fn player_signature_timestamp(code: &str) -> Option<i64> {
    static STS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:signatureTimestamp|sts)\s*:\s*(?P<sts>[0-9]{5,8})").unwrap()
    });
    STS.captures(code)?["sts"].parse().ok()
}

/// The STS sent with a player request. A configured STS is used only when it
/// belongs to the solved player's family (5 vs 8 digits); otherwise the value
/// is read from that player's JavaScript, which the solver needs anyway.
fn signature_timestamp(
    client: &Client,
    ytcfg: &Map<String, Value>,
    player_url: &str,
) -> Option<i64> {
    let configured = ytcfg
        .get("STS")
        .and_then(|sts| sts.as_i64().or_else(|| sts.as_str()?.parse().ok()))
        .filter(|sts| *sts > 0);
    let path = player_url.split("/s/player/").nth(1).unwrap_or_default();
    let digits = match sts_suffix(path.split_once('/').map_or("", |(_, path)| path)) {
        Some("001") => Some(8),
        Some(_) => Some(5),
        None => None,
    };
    if let Some(sts) = configured.filter(|sts| Some(sts.to_string().len()) == digits) {
        return Some(sts);
    }
    Url::parse(player_url)
        .ok()
        .and_then(|url| super::player_assets::get(client, &url).ok())
        .and_then(|code| player_signature_timestamp(&code))
        .or(configured)
}

/// `_extract_response(ep=ENDPOINT)` for the web client (tab pages).
#[allow(clippy::too_many_arguments)]
pub(super) fn innertube_api(
    client: &Client,
    endpoint: &str,
    extractor: &'static str,
    item_id: &str,
    ytcfg: &Map<String, Value>,
    visitor: Option<&str>,
    query: Map<String, Value>,
    note: &str,
) -> Result<Value> {
    let config = innertube::client(WEBPAGE_CLIENT).expect("the web client is defined");
    call_api(
        client, config, endpoint, extractor, item_id, ytcfg, visitor, query, note,
    )
}

/// `_extract_visitor_data` of one source.
pub(super) fn visitor_from(source: &Value) -> Option<String> {
    visitor_data(&[source])
}

/// `_extract_visitor_data`.
fn visitor_data(sources: &[&Value]) -> Option<String> {
    for source in sources {
        for path in [
            &["VISITOR_DATA"][..],
            &["INNERTUBE_CONTEXT", "client", "visitorData"][..],
            &["responseContext", "visitorData"][..],
        ] {
            let mut value = Some(*source);
            for key in path {
                value = value.and_then(|value| value.get(*key));
            }
            if let Some(Value::String(text)) = value {
                return Some(text.clone());
            }
        }
    }
    None
}

/// `_extract_context`: the client context with `hl`, `timeZone` and
/// `utcOffsetMinutes` enforced.
fn api_context(ytcfg: &Map<String, Value>, default: &Map<String, Value>) -> Value {
    let mut context = ytcfg
        .get("INNERTUBE_CONTEXT")
        .filter(|context| context.is_object())
        .or_else(|| default.get("INNERTUBE_CONTEXT"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    if let Some(client) = context.get_mut("client").and_then(Value::as_object_mut) {
        client.insert("hl".into(), "en".into());
        client.insert("timeZone".into(), "UTC".into());
        client.insert("utcOffsetMinutes".into(), 0.into());
    }
    context
}

/// `_extract_player_response` through `_call_api`: one POST to
/// `/youtubei/v1/player`.
#[allow(clippy::too_many_arguments)]
fn player_response(
    client: &Client,
    config: &innertube::ClientConfig,
    video_id: &str,
    webpage_ytcfg: &Map<String, Value>,
    player_ytcfg: &Map<String, Value>,
    player_url: Option<&str>,
    visitor: Option<&str>,
) -> Result<Value> {
    let mut query = Map::new();
    query.insert("videoId".into(), video_id.into());
    if let Some(params) = config.player_params {
        query.insert("params".into(), params.into());
    }
    // `_extract_signature_timestamp`, matched to the player that will be solved.
    let sts = player_url.and_then(|url| signature_timestamp(client, webpage_ytcfg, url));
    let mut playback = Map::new();
    playback.insert("html5Preference".into(), "HTML5_PREF_WANTS".into());
    if let Some(sts) = sts {
        playback.insert("signatureTimestamp".into(), sts.into());
    }
    query.insert(
        "playbackContext".into(),
        json!({"contentPlaybackContext": Value::Object(playback)}),
    );
    query.insert("contentCheckOk".into(), true.into());
    query.insert("racyCheckOk".into(), true.into());
    let note = format!(
        "Downloading {} player API JSON",
        config.name.replace('_', " ").trim()
    );
    call_api(
        client,
        config,
        "player",
        "youtube",
        video_id,
        player_ytcfg,
        visitor,
        query,
        &note,
    )
}

/// `_call_api`: one POST to `/youtubei/v1/ENDPOINT` with the client's
/// `generate_api_headers`.
#[allow(clippy::too_many_arguments)]
fn call_api(
    client: &Client,
    config: &innertube::ClientConfig,
    endpoint: &str,
    extractor: &'static str,
    item_id: &str,
    player_ytcfg: &Map<String, Value>,
    visitor: Option<&str>,
    query: Map<String, Value>,
    note: &str,
) -> Result<Value> {
    let default = default_ytcfg(config);
    let mut body = Map::new();
    body.insert("context".into(), api_context(player_ytcfg, &default));
    body.extend(query);
    let origin = format!("https://{}", config.host);
    let name_id = ytcfg_value(player_ytcfg, &default, &["INNERTUBE_CONTEXT_CLIENT_NAME"])
        .map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    let version = ytcfg_value(player_ytcfg, &default, &["INNERTUBE_CLIENT_VERSION"])
        .or_else(|| {
            ytcfg_value(
                player_ytcfg,
                &default,
                &["INNERTUBE_CONTEXT", "client", "clientVersion"],
            )
        })
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let user_agent = ytcfg_value(
        player_ytcfg,
        &default,
        &["INNERTUBE_CONTEXT", "client", "userAgent"],
    )
    .and_then(Value::as_str)
    .map(str::to_owned);
    let mut headers: Vec<(&str, String)> = vec![
        ("X-YouTube-Client-Name", name_id),
        ("X-YouTube-Client-Version", version),
        ("Origin", origin),
    ];
    if let Some(visitor) = visitor {
        headers.push(("X-Goog-Visitor-Id", visitor.to_owned()));
    }
    if let Some(user_agent) = user_agent {
        headers.push(("User-Agent", user_agent));
    }
    headers.push(("content-type", "application/json".into()));
    let url = Url::parse(&format!(
        "https://{}/youtubei/v1/{endpoint}?prettyPrint=false",
        config.host
    ))?;
    crate::screen::screen(&format!("[{extractor}] {item_id}: {note}"));
    let headers: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let body = serde_json::to_string(&Value::Object(body))
        .map_err(|error| Error::Reported(error.to_string()))?;
    let response =
        super::super::direct::post(client, &url, &headers, body).map_err(|error| match error {
            Error::Http(_) | Error::HttpRetryAfter { .. } => Error::ExtractorRequest {
                extractor,
                id: item_id.to_owned(),
                what: "API page",
                source: Box::new(error),
            },
            error => error,
        })?;
    let text = crate::http::bounded_text(response, 16 * 1024 * 1024)?;
    serde_json::from_str(&text).map_err(|error| {
        Error::Reported(format!(
            "[{extractor}] {item_id}: Failed to parse JSON  (caused by {error})"
        ))
    })
}

/// `_download_player_url`: the player version in the iframe API JS.
fn iframe_player_url(client: &Client, video_id: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"player\\?/([0-9a-fA-F]{8})\\?/").unwrap());
    crate::screen::screen(&format!("[youtube] {video_id}: Downloading iframe API JS"));
    let url = Url::parse("https://www.youtube.com/iframe_api").ok()?;
    let page = match super::super::direct::request(client, &url, None)
        .and_then(|response| crate::http::bounded_text(response, 16 * 1024 * 1024))
    {
        Ok(page) => page,
        Err(error) => {
            crate::screen::warning(&format!(
                "[youtube] {video_id}: Unable to download webpage: {}",
                crate::upstream_error_text(&error)
            ));
            return None;
        }
    };
    let Some(found) = VERSION.captures(&page) else {
        super::super::search_warning("youtube", "player version");
        return None;
    };
    construct_player_url(&format!("/s/player/{}/{MAIN_PLAYER_VARIANT}", &found[1]))
}

/// `_get_requested_clients` for an anonymous session.
fn requested_clients(js_available: bool) -> Vec<&'static str> {
    let defaults: &[&'static str] = if js_available {
        &DEFAULT_CLIENTS
    } else {
        &DEFAULT_JSLESS_CLIENTS
    };
    let mut requested: Vec<&'static str> = Vec::new();
    let mut excluded: Vec<String> = Vec::new();
    let arguments = crate::manifest_args::configuration_arg("youtube", "player_client", false)
        .unwrap_or_default();
    let mut allowed: Vec<&'static innertube::ClientConfig> = innertube::CLIENTS
        .iter()
        .filter(|client| !client.name.starts_with('_'))
        .collect();
    allowed.sort_by_key(|client| std::cmp::Reverse(client.priority));
    for argument in &arguments {
        match argument.as_str() {
            "default" => requested.extend(defaults),
            "all" => requested.extend(allowed.iter().map(|client| client.name)),
            name if name.starts_with('-') => excluded.push(name[1..].to_owned()),
            name => match innertube::client(name) {
                Some(client) => requested.push(client.name),
                None => crate::screen::warning(&format!(
                    "[youtube] Skipping unsupported client \"{name}\""
                )),
            },
        }
    }
    if requested.is_empty() && excluded.is_empty() && !js_available {
        crate::screen::warning_once(&format!(
            "[youtube] No supported JavaScript runtime could be found. Only deno is enabled by default; to use another runtime add  --js-runtimes RUNTIME[:PATH]  to your command/config. YouTube extraction without a JS runtime has been deprecated, and some formats may be missing. See  {EJS_WIKI_URL}  for details on installing one"
        ));
    }
    if requested.is_empty() {
        requested.extend(defaults);
    }
    requested.retain(|client| !excluded.iter().any(|excluded| excluded == client));
    let mut ordered = Vec::new();
    for client in requested {
        if !ordered.contains(&client) {
            ordered.push(client);
        }
    }
    ordered
}

/// Playback-only phase durations of the full acquisition, in milliseconds.
#[derive(Clone, Copy, Default)]
pub(super) struct Timings {
    /// The watch page download.
    pub webpage_ms: u64,
    /// Player-URL discovery plus every requested client's `/player` call.
    pub clients_ms: u64,
}

/// The quick path's rejection when its visionos response was answered but not
/// playable (bot check, sign-in, unavailable). Repeating visionos cannot help.
pub(super) const DIRECT_UNPLAYABLE: &str = "direct player response is not playable";

/// Drop clients that already failed for this video, but never all of them: a
/// JS-less configuration may have no other `/player` client to ask.
fn without_skipped(clients: Vec<&'static str>, skip: &[&str]) -> Vec<&'static str> {
    if clients
        .iter()
        .any(|client| !skip.contains(client) && *client != WEBPAGE_CLIENT)
    {
        clients
            .into_iter()
            .filter(|client| !skip.contains(client))
            .collect()
    } else {
        clients
    }
}

/// The acquisition result `_real_extract` continues with.
pub(super) struct Acquired {
    pub webpage: String,
    pub initial_data: Option<Value>,
    pub responses: Vec<streams::ClientResponse>,
    /// Every player response in upstream's order (the stripped initial one
    /// first), for metadata.
    pub player_responses: Vec<Value>,
    pub player_url: Option<String>,
    pub timings: Timings,
}

/// Extra native clients are a bounded, lazy recovery for playback only. Honor
/// an explicit extractor client list (including exclusions) without adding any.
pub(super) fn playback_fallback_clients() -> &'static [&'static str] {
    if crate::manifest_args::configuration_arg("youtube", "player_client", false).is_some() {
        &[]
    } else {
        &["web_embedded", "web_safari"]
    }
}

/// Reuse the watch page, visitor and player script URL. Only the candidate's
/// streaming response is parsed, so unrelated failed challenges from earlier
/// clients cannot poison recovery. Keep original metadata/captions intact.
pub(super) fn acquire_playback_fallback(
    client: &Client,
    video_id: &str,
    name: &str,
    acquired: &mut Acquired,
) -> Result<bool> {
    let config = innertube::client(name).expect("known playback fallback client");
    let ytcfg = extract_ytcfg(&acquired.webpage);
    let cfg_value = Value::Object(ytcfg.clone());
    let visitor_sources: Vec<_> = std::iter::once(&cfg_value)
        .chain(acquired.player_responses.iter())
        .collect();
    let visitor = visitor_data(&visitor_sources);
    let response = match player_response(
        client,
        config,
        video_id,
        &ytcfg,
        &Map::new(),
        acquired.player_url.as_deref(),
        visitor.as_deref(),
    ) {
        Ok(response) => response,
        Err(error) if rate_limited(&error) => return Err(error),
        Err(_) => return Ok(false),
    };
    if response
        .pointer("/videoDetails/videoId")
        .and_then(Value::as_str)
        != Some(video_id)
        || response
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
            != Some("OK")
    {
        return Ok(false);
    }
    acquired.player_responses.push(response.clone());
    acquired.responses = vec![streams::ClientResponse {
        client: config.name,
        response,
        player_token_provided: false,
        available_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64),
    }];
    Ok(true)
}

/// `_initial_extract` for an anonymous session. `skip` names clients that
/// already failed for this video (see [`without_skipped`]).
pub(super) fn acquire(
    client: &Client,
    video_id: &str,
    runtime: Option<&challenge::Runtime>,
    skip: &[&str],
) -> Result<Acquired> {
    let webpage_url = Url::parse(&format!(
        "https://www.youtube.com/watch?v={video_id}&bpctr=9999999999&has_verified=1"
    ))?;
    let webpage_at = std::time::Instant::now();
    let webpage = super::super::download_webpage(client, &webpage_url, "youtube", video_id)?;
    let webpage_ms = webpage_at.elapsed().as_millis() as u64;
    let web = innertube::client(WEBPAGE_CLIENT).expect("web client");
    let mut webpage_ytcfg = extract_ytcfg(&webpage);
    if webpage_ytcfg.is_empty() {
        webpage_ytcfg = default_ytcfg(web);
    }
    static INITIAL_DATA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:window\s*\[\s*["']ytInitialData["']\s*\]|ytInitialData)\s*="#).unwrap()
    });
    static INITIAL_PLAYER_RESPONSE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"ytInitialPlayerResponse\s*=").unwrap());
    let initial_data = search_initial(&webpage, &INITIAL_DATA, "yt initial data").filter(|data| {
        data.get("contents")
            .is_some_and(|contents| !contents.is_null())
    });
    let initial_pr = search_initial(
        &webpage,
        &INITIAL_PLAYER_RESPONSE,
        &format!("{WEBPAGE_CLIENT} client initial player response"),
    );
    let clients = without_skipped(requested_clients(runtime.is_some()), skip);
    let clients_at = std::time::Instant::now();

    let mut player_responses: Vec<Value> = Vec::new();
    let mut rejected_responses: Vec<Value> = Vec::new();
    let mut responses: Vec<streams::ClientResponse> = Vec::new();
    let valid = |response: &Value| {
        response
            .get("videoDetails")
            .and_then(|details| details.get("videoId"))
            .and_then(Value::as_str)
            == Some(video_id)
    };
    if let Some(initial) = initial_pr.as_ref().filter(|initial| valid(initial)) {
        let mut stripped = initial.clone();
        if let Some(object) = stripped.as_object_mut() {
            object.insert("streamingData".into(), Value::Null);
        }
        player_responses.push(stripped);
    } else if let Some(initial) = initial_pr.as_ref() {
        rejected_responses.push(initial.clone());
    }
    let mut player_url_found: Option<String> = None;
    let mut tried_iframe_fallback = false;
    let mut visitor: Option<String> = None;
    let mut skipped: Vec<(&'static str, String)> = Vec::new();
    let empty = Map::new();
    let webpage_ytcfg_value = Value::Object(webpage_ytcfg.clone());
    for name in clients {
        let Some(config) = innertube::client(name) else {
            continue;
        };
        let player_ytcfg = if name == WEBPAGE_CLIENT {
            &webpage_ytcfg
        } else {
            &empty
        };
        if player_url_found.is_none() {
            player_url_found = player_url(&[&webpage_ytcfg, player_ytcfg]);
        }
        if player_url_found.is_none() && !tried_iframe_fallback && config.require_js_player {
            player_url_found = iframe_player_url(client, video_id);
            tried_iframe_fallback = true;
        }
        let initial_value = initial_pr.clone().unwrap_or(Value::Null);
        if visitor.is_none() {
            visitor = visitor_data(&[
                &webpage_ytcfg_value,
                &initial_value,
                &Value::Object(player_ytcfg.clone()),
            ]);
        }
        let reused = (name == WEBPAGE_CLIENT)
            .then(|| initial_pr.clone())
            .flatten();
        let response = match reused {
            Some(response) => response,
            None => match player_response(
                client,
                config,
                video_id,
                if player_ytcfg.is_empty() {
                    &webpage_ytcfg
                } else {
                    player_ytcfg
                },
                player_ytcfg,
                player_url_found.as_deref(),
                visitor.as_deref(),
            ) {
                Ok(response) => response,
                Err(error) => {
                    // A server rate limit also applies to the full fallback;
                    // do not discard Retry-After and query more clients.
                    if rate_limited(&error) {
                        return Err(error);
                    }
                    crate::screen::warning(&crate::upstream_error_text(&error));
                    continue;
                }
            },
        };
        let id = response
            .get("videoDetails")
            .and_then(|details| details.get("videoId"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if id.as_deref() != Some(video_id) {
            // Denied videos often omit videoDetails completely. Keep just
            // enough evidence to distinguish access restrictions from bad IDs.
            if id.is_none() {
                rejected_responses.push(response);
            }
            skipped.push((name, id.unwrap_or_else(|| "None".into())));
            continue;
        }
        let status = response
            .get("playabilityStatus")
            .and_then(|status| status.get("status"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        player_responses.push(response.clone());
        responses.push(streams::ClientResponse {
            client: config.name,
            response,
            player_token_provided: false,
            available_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs() as i64),
        });
        if !matches!(
            status.as_deref(),
            Some("OK" | "LIVE_STREAM_OFFLINE" | "AGE_CHECK_REQUIRED" | "AGE_VERIFICATION_REQUIRED")
        ) {
            crate::screen::debug(&format!(
                "{video_id}: {name} player response playability status: {}",
                status.as_deref().unwrap_or("None")
            ));
        }
    }
    let clients_ms = clients_at.elapsed().as_millis() as u64;
    if player_responses.is_empty()
        && let Some(error) = super::playability_error(&rejected_responses)
    {
        return Err(error);
    }
    if !skipped.is_empty() {
        let clients: Vec<&str> = skipped.iter().map(|(client, _)| *client).collect();
        let mut ids: Vec<&str> = skipped.iter().map(|(_, id)| id.as_str()).collect();
        ids.dedup();
        crate::screen::warning(&format!(
            "[youtube] Skipping player responses from {} clients (got player responses for video \"{}\" instead of \"{video_id}\")",
            clients.join("/"),
            ids.join("/")
        ));
        if player_responses.is_empty() {
            return Err(Error::Reported(format!(
                "[youtube] {video_id}: All player responses are invalid. Your IP is likely being blocked by Youtube"
            )));
        }
    } else if player_responses.is_empty() {
        return Err(Error::Reported(format!(
            "[youtube] {video_id}: Failed to extract any player response; {}",
            crate::BUG_REPORTS_MESSAGE
        )));
    }
    Ok(Acquired {
        webpage,
        initial_data,
        responses,
        player_responses,
        player_url: player_url_found,
        timings: Timings {
            webpage_ms,
            clients_ms,
        },
    })
}

/// A single direct player call on the existing account/proxy-scoped HTTP client.
/// VisionOS does not need a watch page, signature timestamp or player JavaScript.
pub(super) fn acquire_visitor(client: &Client, video_id: &str) -> Result<String> {
    let config = innertube::client("visionos").expect("visionos client");
    let response = call_api(
        client,
        config,
        "visitor_id",
        "youtube",
        video_id,
        &Map::new(),
        None,
        Map::new(),
        "Preparing playback visitor context",
    )?;
    visitor_from(&response)
        .filter(|value| !value.is_empty() && value.len() <= 8192)
        .ok_or_else(|| super::unsupported("playback visitor context unavailable"))
}

pub(super) fn acquire_direct(client: &Client, video_id: &str, visitor: &str) -> Result<Acquired> {
    let config = innertube::client("visionos").expect("visionos client");
    let mut context = default_ytcfg(config);
    if let Some(client) = context
        .get_mut("INNERTUBE_CONTEXT")
        .and_then(|value| value.get_mut("client"))
        .and_then(Value::as_object_mut)
    {
        client.insert("visitorData".into(), visitor.into());
    }
    let response = player_response(
        client,
        config,
        video_id,
        &context,
        &context,
        None,
        Some(visitor),
    )?;
    direct_response(video_id, response)
}

fn direct_response(video_id: &str, response: Value) -> Result<Acquired> {
    if response
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .is_some_and(|status| status != "OK")
    {
        return Err(super::unsupported(DIRECT_UNPLAYABLE));
    }
    if response
        .pointer("/videoDetails/videoId")
        .and_then(Value::as_str)
        != Some(video_id)
        || response
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
            != Some("OK")
        || !response.get("streamingData").is_some_and(Value::is_object)
    {
        return Err(super::unsupported(
            "direct player response requires full acquisition",
        ));
    }
    Ok(Acquired {
        webpage: String::new(),
        initial_data: None,
        player_responses: vec![response.clone()],
        responses: vec![streams::ClientResponse {
            client: "visionos",
            response,
            player_token_provided: false,
            available_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs() as i64),
        }],
        player_url: None,
        timings: Timings::default(),
    })
}

pub(super) fn rate_limited(error: &Error) -> bool {
    match error {
        Error::Http(source) | Error::HttpRetryAfter { source, .. } => {
            source.status() == Some(reqwest::StatusCode::TOO_MANY_REQUESTS)
        }
        Error::ExtractorRequest { source, .. } | Error::Webpage { source, .. } => {
            rate_limited(source)
        }
        _ => false,
    }
}

#[cfg(test)]
mod direct_tests {
    use super::*;
    #[test]
    fn direct_response_rejects_wrong_id_restrictions_and_missing_streams() {
        let valid = json!({"videoDetails":{"videoId":"BaW_jenozKc"},
            "playabilityStatus":{"status":"OK"},"streamingData":{}});
        assert!(direct_response("BaW_jenozKc", valid.clone()).is_ok());
        assert!(direct_response("ABCDEFGHIJK", valid.clone()).is_err());
        for status in [
            "LOGIN_REQUIRED",
            "UNPLAYABLE",
            "ERROR",
            "LIVE_STREAM_OFFLINE",
        ] {
            let mut response = valid.clone();
            response["playabilityStatus"]["status"] = status.into();
            assert!(direct_response("BaW_jenozKc", response).is_err());
        }
        let mut response = valid;
        response["streamingData"] = Value::Null;
        assert!(direct_response("BaW_jenozKc", response).is_err());
    }

    #[test]
    fn unplayable_direct_answers_are_distinguished_and_skips_never_empty_the_clients() {
        let denied = json!({"playabilityStatus":{"status":"LOGIN_REQUIRED"}});
        assert!(matches!(
            direct_response("BaW_jenozKc", denied),
            Err(Error::UnsupportedYoutube(reason)) if reason == DIRECT_UNPLAYABLE
        ));
        let missing = json!({"videoDetails":{"videoId":"BaW_jenozKc"},
            "playabilityStatus":{"status":"OK"}});
        assert!(matches!(
            direct_response("BaW_jenozKc", missing),
            Err(Error::UnsupportedYoutube(reason)) if reason != DIRECT_UNPLAYABLE
        ));
        assert_eq!(
            without_skipped(DEFAULT_CLIENTS.to_vec(), &["visionos"]),
            ["tv_samsung", "web"]
        );
        assert_eq!(
            without_skipped(DEFAULT_JSLESS_CLIENTS.to_vec(), &["visionos"]),
            ["visionos"]
        );
        assert_eq!(
            without_skipped(vec!["visionos", "web"], &["visionos"]),
            ["visionos", "web"]
        );
    }
}

#[cfg(test)]
mod player_variant_tests {
    use super::*;

    #[test]
    fn page_player_variants_map_to_the_solved_variant_of_the_same_sts_family() {
        let url = |path: &str| construct_player_url(path).unwrap();
        assert_eq!(
            url("/s/player/32ecd6ef/player_es6_tcl.vflset/en_US/base.js"),
            "https://www.youtube.com/s/player/32ecd6ef/player_ias_tcl.vflset/en_US/base.js"
        );
        assert_eq!(
            url("/s/player/75013312/player_es6_tcl.vflset/en_US/base.js"),
            "https://www.youtube.com/s/player/75013312/tv-player-ias-tcl.vflset/tv-player-ias-tcl.js"
        );
        assert_eq!(
            url("/s/player/32ecd6ef/player-plasma-ias-phone-tcl-de_DE.vflset/base.js"),
            "https://www.youtube.com/s/player/32ecd6ef/player_ias_tcl.vflset/en_US/base.js"
        );
        assert_eq!(
            url("/s/player/12345678/player_es6.vflset/en_US/base.js"),
            "https://www.youtube.com/s/player/12345678/player_ias.vflset/en_US/base.js"
        );
        // Unknown variants are kept as served.
        assert_eq!(
            url("/s/player/12345678/player_new.vflset/en_US/base.js"),
            "https://www.youtube.com/s/player/12345678/player_new.vflset/en_US/base.js"
        );
        assert_eq!(construct_player_url("/s/player/12345678/"), None);
    }

    #[test]
    fn signature_timestamp_uses_a_configured_sts_only_for_the_same_family() {
        let client = Client::new();
        let ytcfg = |sts: i64| {
            let mut map = Map::new();
            map.insert("STS".into(), sts.into());
            map
        };
        let tcl = "https://www.youtube.com/s/player/32ecd6ef/player_ias_tcl.vflset/en_US/base.js";
        let ias = "https://www.youtube.com/s/player/12345678/player_ias.vflset/en_US/base.js";
        assert_eq!(
            signature_timestamp(&client, &ytcfg(20802001), tcl),
            Some(20802001)
        );
        assert_eq!(
            signature_timestamp(&client, &ytcfg(20522), ias),
            Some(20522)
        );
        assert_eq!(
            player_signature_timestamp("x={signatureTimestamp:20802001,y:1}"),
            Some(20802001)
        );
        assert_eq!(player_signature_timestamp("sts :20802"), Some(20802));
        assert_eq!(player_signature_timestamp("no timestamp"), None);
    }
}
