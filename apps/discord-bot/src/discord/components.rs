//! Long-lived component ids (plan §3): `v1:<area>:<guild>:<gen>:<action>`. The generation
//! ties a button to one now-playing message or one `/search` result set; a stale one gets
//! an ephemeral "outdated" reply.

use std::fmt;

/// Discord's custom_id limit.
const MAX_LEN: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// The now-playing message.
    NowPlaying,
    /// `/search` results.
    Search,
    /// `/queue` pages.
    Queue,
}

impl Area {
    fn code(self) -> &'static str {
        match self {
            Self::NowPlaying => "np",
            Self::Search => "s",
            Self::Queue => "q",
        }
    }

    fn parse(code: &str) -> Option<Self> {
        Some(match code {
            "np" => Self::NowPlaying,
            "s" => Self::Search,
            "q" => Self::Queue,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomId {
    pub area: Area,
    pub guild: u64,
    pub generation: u64,
    pub action: String,
}

impl CustomId {
    pub fn new(area: Area, guild: u64, generation: u64, action: &str) -> Self {
        Self {
            area,
            guild,
            generation,
            action: action.to_owned(),
        }
    }

    /// Parses an id this bot made; anything else (other versions, other bots) is `None`.
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > MAX_LEN {
            return None;
        }
        let mut parts = raw.splitn(5, ':');
        if parts.next()? != "v1" {
            return None;
        }
        let area = Area::parse(parts.next()?)?;
        let guild = parts.next()?.parse().ok()?;
        let generation = parts.next()?.parse().ok()?;
        let action = parts.next()?;
        let valid = !action.is_empty()
            && action
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        valid.then(|| Self::new(area, guild, generation, action))
    }
}

impl fmt::Display for CustomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "v1:{}:{}:{}:{}",
            self.area.code(),
            self.guild,
            self.generation,
            self.action
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUILD: u64 = 100000000000000001;

    #[test]
    fn round_trips() {
        for area in [Area::NowPlaying, Area::Search, Area::Queue] {
            let id = CustomId::new(area, GUILD, 42, "play-next");
            let text = id.to_string();
            assert!(text.len() <= MAX_LEN);
            assert_eq!(CustomId::parse(&text), Some(id));
        }
        assert_eq!(
            CustomId::new(Area::NowPlaying, GUILD, u64::MAX, "pause").to_string(),
            "v1:np:100000000000000001:18446744073709551615:pause"
        );
    }

    #[test]
    fn rejects_foreign_and_malformed_ids() {
        for bad in [
            "",
            "v2:np:1:1:pause",
            "v1:xx:1:1:pause",
            "v1:np:abc:1:pause",
            "v1:np:1:-1:pause",
            "v1:np:1:1:",
            "v1:np:1:1:pa:use",
            "v1:np:1:1",
            "v1:np:1:1:pause<script>",
            "something-else",
        ] {
            assert_eq!(CustomId::parse(bad), None, "{bad:?}");
        }
        assert_eq!(
            CustomId::parse(&format!("v1:np:1:1:{}", "a".repeat(100))),
            None
        );
    }
}
