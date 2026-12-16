//! `/seek` positions (`1:23`, `1:02:03`, `83`, `+30`, `-10`) and the `m:ss` display format.

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekTarget {
    Absolute(Duration),
    /// Seconds forward (positive) or back (negative) from the current position.
    Relative(i64),
}

impl SeekTarget {
    /// The new position, clamped to the start (never below zero).
    pub fn apply(self, current: Duration) -> Duration {
        match self {
            Self::Absolute(at) => at,
            Self::Relative(secs) if secs >= 0 => current + Duration::from_secs(secs.unsigned_abs()),
            Self::Relative(secs) => {
                current.saturating_sub(Duration::from_secs(secs.unsigned_abs()))
            }
        }
    }
}

/// Parses a seek position; at most 24 h. `None` for anything else.
pub fn parse(raw: &str) -> Option<SeekTarget> {
    let text = raw.trim();
    let (sign, body) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (0, text),
    };
    let secs = clock_seconds(body.trim())?;
    if secs > 86_400 {
        return None;
    }
    Some(match sign {
        0 => SeekTarget::Absolute(Duration::from_secs(secs)),
        s => SeekTarget::Relative(s * i64::try_from(secs).ok()?),
    })
}

/// `83`, `1:23` or `1:02:03`. Minutes and seconds after the first field must be below 60.
fn clock_seconds(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut total = 0u64;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: u64 = part.parse().ok()?;
        if i > 0 && value >= 60 {
            return None;
        }
        total = total.checked_mul(60)?.checked_add(value)?;
    }
    Some(total)
}

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn format(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(s: u64) -> Option<SeekTarget> {
        Some(SeekTarget::Absolute(Duration::from_secs(s)))
    }

    #[test]
    fn parses_the_documented_forms() {
        assert_eq!(parse("1:23"), abs(83));
        assert_eq!(parse("83"), abs(83));
        assert_eq!(parse(" 1:02:03 "), abs(3723));
        assert_eq!(parse("0"), abs(0));
        assert_eq!(parse("+30"), Some(SeekTarget::Relative(30)));
        assert_eq!(parse("-10"), Some(SeekTarget::Relative(-10)));
        assert_eq!(parse("-1:30"), Some(SeekTarget::Relative(-90)));
    }

    #[test]
    fn rejects_malformed_values() {
        for bad in [
            "", "+", "abc", "1:60", "1:2:3:4", "1::2", ":30", "1.5", "1e3", "--5", "+-5", "90000",
            "9999999",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn relative_seeks_clamp_at_zero() {
        let at = Duration::from_secs(5);
        assert_eq!(SeekTarget::Relative(-10).apply(at), Duration::ZERO);
        assert_eq!(SeekTarget::Relative(30).apply(at), Duration::from_secs(35));
        assert_eq!(abs(7).unwrap().apply(at), Duration::from_secs(7));
    }

    #[test]
    fn formats_minutes_and_hours() {
        assert_eq!(format(Duration::from_secs(83)), "1:23");
        assert_eq!(format(Duration::from_secs(5)), "0:05");
        assert_eq!(format(Duration::from_secs(3723)), "1:02:03");
    }
}
