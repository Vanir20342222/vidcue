//! Runtime configuration: plain settings from `DCBOT_*` environment variables, secrets
//! from systemd credentials (`$CREDENTIALS_DIRECTORY/<name>`).
//!
//! Secrets never live in the environment file and never appear in logs: [`Secret`]'s
//! `Debug` prints `<redacted>`.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use url::Url;

/// Credential names passed with `LoadCredential=` in `deploy/dcbot.service`.
pub const CRED_BOT_TOKEN: &str = "discord-bot-token";
pub const CRED_OAUTH_SECRET: &str = "discord-oauth-client-secret";
pub const CRED_SECRET_KEY: &str = "secret.key";

pub const DEFAULT_DB: &str = "/var/lib/dcbot/dcbot.db";

/// Non-secret settings. Safe to print with `{:?}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Public dashboard origin, without a trailing slash (e.g. `https://dcbot.example.org`).
    pub public_url: Url,
    pub bind: SocketAddr,
    /// Peers whose `X-Forwarded-For` header is believed (the TLS reverse proxy).
    pub trusted_proxies: Vec<IpAddr>,
    /// Discord application (client) id; also the id slash commands are registered under.
    pub discord_client_id: u64,
    pub guild_allowlist: Vec<u64>,
    pub owner_ids: Vec<u64>,
    pub db_path: PathBuf,
    pub library_dir: PathBuf,
    pub golive_ctl: PathBuf,
    pub golive_media: PathBuf,
    pub node: PathBuf,
    pub ytdlp: PathBuf,
    /// YouTube account cookies for yt-dlp (`DCBOT_YOUTUBE_COOKIES`, Netscape format).
    pub youtube_cookies: Option<PathBuf>,
    /// Resolve with external yt-dlp first (`DCBOT_YTDLP_FIRST=1`), e.g. with a PO token
    /// provider plugin installed next to it.
    pub ytdlp_first: bool,
    pub ffmpeg: PathBuf,
    pub encoder_threads_1080: u32,
    pub encoder_threads_2160: u32,
    /// Wait after the voice driver connects before audio starts (plan §1 DAVE handling):
    /// songbird 0.6.1 has no public DAVE-ready signal, so this settle delay stands in for one.
    pub voice_settle: Duration,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Parses settings through `lookup` so tests never touch the process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |key: &str| {
            lookup(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let required = |key: &str| get(key).with_context(|| format!("{key} is required"));
        let path = |key: &str, default: &str| PathBuf::from(get(key).unwrap_or(default.into()));
        let threads = |key: &str, default: u32| -> anyhow::Result<u32> {
            get(key).map_or(Ok(default), |v| {
                v.parse::<u32>()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .with_context(|| format!("{key} must be a thread count from 1 to 64"))
            })
        };

        let millis = |key: &str, default: u64, max: u64| -> anyhow::Result<Duration> {
            get(key).map_or(Ok(Duration::from_millis(default)), |v| {
                v.parse::<u64>()
                    .ok()
                    .filter(|n| *n <= max)
                    .map(Duration::from_millis)
                    .with_context(|| format!("{key} must be milliseconds from 0 to {max}"))
            })
        };

        let public_url = parse_public_url(&required("DCBOT_PUBLIC_URL")?)?;
        let bind = get("DCBOT_BIND")
            .unwrap_or("127.0.0.1:8080".into())
            .parse()
            .context("DCBOT_BIND must be an address:port such as 0.0.0.0:8080")?;
        let trusted_proxies = parse_list(get("DCBOT_TRUSTED_PROXIES").as_deref(), |item| {
            item.parse::<IpAddr>()
                .ok()
                .map(|ip| ip.to_canonical())
                .with_context(|| format!("DCBOT_TRUSTED_PROXIES: {item:?} is not an IP address"))
        })?;
        let discord_client_id = parse_snowflake(&required("DCBOT_DISCORD_CLIENT_ID")?)
            .context("DCBOT_DISCORD_CLIENT_ID")?;
        let guild_allowlist = parse_list(Some(&required("DCBOT_GUILD_ALLOWLIST")?), |item| {
            parse_snowflake(item).context("DCBOT_GUILD_ALLOWLIST")
        })?;
        ensure!(
            !guild_allowlist.is_empty(),
            "DCBOT_GUILD_ALLOWLIST needs at least one guild id"
        );
        let owner_ids = parse_list(get("DCBOT_OWNER_IDS").as_deref(), |item| {
            parse_snowflake(item).context("DCBOT_OWNER_IDS")
        })?;

        Ok(Self {
            public_url,
            bind,
            trusted_proxies,
            discord_client_id,
            guild_allowlist,
            owner_ids,
            db_path: path("DCBOT_DB", DEFAULT_DB),
            library_dir: path("DCBOT_LIBRARY", "/var/lib/dcbot/library"),
            golive_ctl: path("DCBOT_GOLIVE_CTL", "/run/dcbot-golive/ctl.sock"),
            golive_media: path("DCBOT_GOLIVE_MEDIA", "/run/dcbot-golive/media.sock"),
            // A bare name is looked up on PATH; the deployed env file sets the absolute path.
            node: path("DCBOT_NODE", "node"),
            ytdlp: path("DCBOT_YTDLP", "/usr/local/bin/yt-dlp"),
            youtube_cookies: std::env::var_os("DCBOT_YOUTUBE_COOKIES")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            ytdlp_first: std::env::var("DCBOT_YTDLP_FIRST")
                .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes")),
            ffmpeg: path("DCBOT_FFMPEG", "/usr/bin/ffmpeg"),
            encoder_threads_1080: threads("DCBOT_ENCODER_THREADS_1080", 12)?,
            encoder_threads_2160: threads("DCBOT_ENCODER_THREADS_2160", 18)?,
            voice_settle: millis("DCBOT_VOICE_SETTLE_MS", 1500, 10_000)?,
        })
    }

    /// Files offered by the DC2 `/play-file` command: `<DCBOT_LIBRARY>/global`.
    pub fn global_library(&self) -> PathBuf {
        self.library_dir.join("global")
    }

    pub fn guild_allowed(&self, guild_id: Option<u64>) -> bool {
        guild_id.is_some_and(|id| self.guild_allowlist.contains(&id))
    }

    /// The dashboard page for one guild: `<public_url>/g/<guild_id>`.
    pub fn dashboard_url(&self, guild_id: u64) -> String {
        format!(
            "{}/g/{guild_id}",
            self.public_url.as_str().trim_end_matches('/')
        )
    }
}

fn parse_public_url(raw: &str) -> anyhow::Result<Url> {
    let url = Url::parse(raw).context("DCBOT_PUBLIC_URL must be an absolute URL")?;
    ensure!(
        matches!(url.scheme(), "https" | "http"),
        "DCBOT_PUBLIC_URL must use https (or http for local development)"
    );
    ensure!(
        url.host_str().is_some()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "DCBOT_PUBLIC_URL must be a plain origin such as https://dcbot.example.org"
    );
    Ok(url)
}

/// Snowflakes are stored as SQLite INTEGER, so they must also fit in i64.
fn parse_snowflake(raw: &str) -> anyhow::Result<u64> {
    match raw.parse::<i64>() {
        Ok(id) if id > 0 => Ok(id.unsigned_abs()),
        _ => bail!("{raw:?} is not a Discord id (a positive 63-bit integer)"),
    }
}

/// Splits on commas and whitespace; an absent value is an empty list.
fn parse_list<T: PartialEq>(
    raw: Option<&str>,
    parse: impl Fn(&str) -> anyhow::Result<T>,
) -> anyhow::Result<Vec<T>> {
    let mut out = Vec::new();
    for item in raw
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let value = parse(item)?;
        if !out.contains(&value) {
            out.push(value);
        }
    }
    Ok(out)
}

/// A secret string. `Debug` and `Display` never show the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Secrets loaded from the credentials directory. Missing files are `None`; callers decide
/// which ones they need.
#[derive(Clone, Debug, Default)]
pub struct Secrets {
    pub bot_token: Option<Secret>,
    pub oauth_client_secret: Option<Secret>,
    pub secret_key: Option<Secret>,
}

impl Secrets {
    pub fn load() -> anyhow::Result<Self> {
        match credentials_dir(|key| std::env::var(key).ok()) {
            Some(dir) => Self::load_from(&dir),
            None => Ok(Self::default()),
        }
    }

    pub fn load_from(dir: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            bot_token: read_credential(dir, CRED_BOT_TOKEN)?,
            oauth_client_secret: read_credential(dir, CRED_OAUTH_SECRET)?,
            secret_key: read_credential(dir, CRED_SECRET_KEY)?,
        })
    }

    pub fn require_bot_token(&self) -> anyhow::Result<&Secret> {
        self.bot_token.as_ref().with_context(|| {
            format!(
                "missing credential {CRED_BOT_TOKEN}: pass it with LoadCredential= \
                 (or put it in $DCBOT_CREDENTIALS_DIR for development)"
            )
        })
    }
}

/// systemd's `$CREDENTIALS_DIRECTORY` wins; `DCBOT_CREDENTIALS_DIR` is the development fallback.
pub fn credentials_dir(lookup: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ["CREDENTIALS_DIRECTORY", "DCBOT_CREDENTIALS_DIR"]
        .into_iter()
        .find_map(|key| lookup(key).filter(|v| !v.trim().is_empty()))
        .map(PathBuf::from)
}

fn read_credential(dir: &Path, name: &str) -> anyhow::Result<Option<Secret>> {
    let path = dir.join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let value = text.trim();
            ensure!(!value.is_empty(), "credential {name} is empty");
            Ok(Some(Secret::new(value)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        // The error names the file, never its contents.
        Err(err) => Err(err).with_context(|| format!("read credential {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const GUILD_A: u64 = 100000000000000001;
    const GUILD_B: u64 = 100000000000000002;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    fn minimal() -> Vec<(&'static str, &'static str)> {
        vec![
            ("DCBOT_PUBLIC_URL", "https://dcbot.example.org"),
            ("DCBOT_DISCORD_CLIENT_ID", "100000000000000009"),
            ("DCBOT_GUILD_ALLOWLIST", "100000000000000001"),
        ]
    }

    fn with(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
        let mut pairs = minimal();
        pairs.retain(|(k, _)| !extra.iter().any(|(e, _)| e == k));
        pairs.extend_from_slice(extra);
        pairs
    }

    #[test]
    fn minimal_config_uses_safe_defaults() {
        let config = Config::from_lookup(env(&minimal())).unwrap();
        assert_eq!(config.bind, "127.0.0.1:8080".parse().unwrap());
        assert!(config.trusted_proxies.is_empty());
        assert!(config.owner_ids.is_empty());
        assert_eq!(config.guild_allowlist, vec![GUILD_A]);
        assert_eq!(config.db_path, PathBuf::from(DEFAULT_DB));
        assert_eq!(config.encoder_threads_1080, 12);
        assert_eq!(config.encoder_threads_2160, 18);
        assert_eq!(config.voice_settle, Duration::from_millis(1500));
        assert_eq!(config.ffmpeg, PathBuf::from("/usr/bin/ffmpeg"));
        assert_eq!(config.node, PathBuf::from("node"), "found on PATH");
        assert_eq!(
            config.global_library(),
            PathBuf::from("/var/lib/dcbot/library/global")
        );
        let zero = Config::from_lookup(env(&with(&[("DCBOT_VOICE_SETTLE_MS", "0")]))).unwrap();
        assert_eq!(zero.voice_settle, Duration::ZERO);
    }

    #[test]
    fn lists_accept_commas_and_whitespace_and_drop_duplicates() {
        let config = Config::from_lookup(env(&with(&[
            (
                "DCBOT_GUILD_ALLOWLIST",
                " 100000000000000001, 100000000000000002\n100000000000000001 ",
            ),
            ("DCBOT_OWNER_IDS", "100000000000000003"),
            (
                "DCBOT_TRUSTED_PROXIES",
                "192.0.2.5, ::ffff:192.0.2.6 2001:db8::1",
            ),
            ("DCBOT_BIND", "0.0.0.0:8080"),
        ])))
        .unwrap();
        assert_eq!(config.guild_allowlist, vec![GUILD_A, GUILD_B]);
        assert_eq!(config.owner_ids, vec![100000000000000003]);
        let proxies: Vec<IpAddr> = ["192.0.2.5", "192.0.2.6", "2001:db8::1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(config.trusted_proxies, proxies, "mapped IPv4 is canonical");
        assert!(config.guild_allowed(Some(GUILD_B)));
        assert!(!config.guild_allowed(Some(100000000000000004)));
        assert!(!config.guild_allowed(None), "DMs are never allowed");
    }

    #[test]
    fn missing_or_invalid_required_values_are_named() {
        for key in [
            "DCBOT_PUBLIC_URL",
            "DCBOT_DISCORD_CLIENT_ID",
            "DCBOT_GUILD_ALLOWLIST",
        ] {
            let mut pairs = minimal();
            pairs.retain(|(k, _)| *k != key);
            let err = Config::from_lookup(env(&pairs)).unwrap_err();
            assert!(format!("{err:#}").contains(key), "{key}: {err:#}");
        }
        let bad = [
            ("DCBOT_GUILD_ALLOWLIST", "100000000000000001,abc"),
            ("DCBOT_GUILD_ALLOWLIST", " , "),
            ("DCBOT_GUILD_ALLOWLIST", "0"),
            ("DCBOT_OWNER_IDS", "-1"),
            ("DCBOT_TRUSTED_PROXIES", "proxy.example.org"),
            ("DCBOT_PUBLIC_URL", "dcbot.example.org"),
            ("DCBOT_PUBLIC_URL", "ftp://dcbot.example.org"),
            ("DCBOT_PUBLIC_URL", "https://dcbot.example.org/?next=x"),
            ("DCBOT_PUBLIC_URL", "https://dcbot.example.org/sub"),
            ("DCBOT_DISCORD_CLIENT_ID", "18446744073709551615"),
            ("DCBOT_GUILD_ALLOWLIST", "9223372036854775808"),
            ("DCBOT_BIND", "8080"),
            ("DCBOT_ENCODER_THREADS_2160", "0"),
            ("DCBOT_VOICE_SETTLE_MS", "10001"),
            ("DCBOT_VOICE_SETTLE_MS", "1.5s"),
        ];
        for pair in bad {
            assert!(
                Config::from_lookup(env(&with(&[pair]))).is_err(),
                "accepted {pair:?}"
            );
        }
    }

    #[test]
    fn dashboard_url_has_one_slash() {
        for base in ["https://dcbot.example.org", "https://dcbot.example.org/"] {
            let config = Config::from_lookup(env(&with(&[("DCBOT_PUBLIC_URL", base)]))).unwrap();
            assert_eq!(
                config.dashboard_url(GUILD_A),
                "https://dcbot.example.org/g/100000000000000001"
            );
        }
    }

    #[test]
    fn credentials_dir_prefers_systemd() {
        let both = env(&[
            ("CREDENTIALS_DIRECTORY", "/run/credentials/dcbot.service"),
            ("DCBOT_CREDENTIALS_DIR", "/tmp/dev-creds"),
        ]);
        assert_eq!(
            credentials_dir(both),
            Some(PathBuf::from("/run/credentials/dcbot.service"))
        );
        let dev = env(&[("DCBOT_CREDENTIALS_DIR", "/tmp/dev-creds")]);
        assert_eq!(credentials_dir(dev), Some(PathBuf::from("/tmp/dev-creds")));
        assert_eq!(credentials_dir(env(&[])), None);
    }

    #[test]
    fn secrets_load_trimmed_and_never_print() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CRED_BOT_TOKEN), "test-token\n").unwrap();
        std::fs::write(dir.path().join(CRED_SECRET_KEY), "test-key-value").unwrap();
        let secrets = Secrets::load_from(dir.path()).unwrap();
        assert_eq!(secrets.require_bot_token().unwrap().expose(), "test-token");
        assert!(secrets.oauth_client_secret.is_none());

        let printed = format!("{secrets:?} {}", secrets.bot_token.as_ref().unwrap());
        assert!(!printed.contains("test-token"), "{printed}");
        assert!(!printed.contains("test-key-value"), "{printed}");
        assert!(printed.contains("<redacted>"));

        std::fs::write(dir.path().join(CRED_OAUTH_SECRET), " \n").unwrap();
        assert!(
            Secrets::load_from(dir.path()).is_err(),
            "empty file rejected"
        );
    }

    #[test]
    fn missing_bot_token_says_where_to_put_it() {
        let err = Secrets::default().require_bot_token().unwrap_err();
        assert!(err.to_string().contains(CRED_BOT_TOKEN));
    }
}
