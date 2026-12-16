//! Text normalisation for matching: NFKC, case folding, and removal of the decorations
//! that differ between catalogs ("feat.", "- Remastered 2011", "(Official Video)", "- Topic").
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

/// Words that mark a different recording of the same song. Matched on word boundaries.
pub const RENDITION_WORDS: [&str; 12] = [
    "live",
    "remix",
    "cover",
    "karaoke",
    "instrumental",
    "acoustic",
    "sped up",
    "slowed",
    "nightcore",
    "8d",
    "edit",
    "version",
];

static RENDITION: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    RENDITION_WORDS
        .iter()
        .map(|word| {
            let pattern = word.replace(' ', r"[\s\-+]*");
            (*word, Regex::new(&format!(r"\b{pattern}\b")).unwrap())
        })
        .collect()
});
/// Bracketed or dash-suffixed text that only decorates a title.
static FEAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+(feat\.?|ft\.?|featuring)\s+[^()\[\]]*").unwrap());
static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(\[【][^)\]】]*[)\]】]").unwrap());
static DASH_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+[-–—]\s+[^-–—]*\b(remaster(ed)?|version|edit|live|mix|mono|stereo|acoustic|demo|instrumental|from|bonus|single|radio|deluxe|recorded|sessions?|take|anniversary)\b.*$").unwrap()
});
static ARTIST_SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*(,|&|/|\bx\b|\bfeat\.?|\bft\.?|\bfeaturing\b|\bwith\b|;|\band\b)\s*")
        .unwrap()
});
static CHANNEL_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\s*-\s*topic$|vevo$|\s+official$)").unwrap());
static DURATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(\d+):)?(\d{1,2}):(\d{2})$").unwrap());

/// NFKC, lower case, "&" as "and", punctuation removed, spaces collapsed.
pub fn fold(text: &str) -> String {
    let text: String = text.nfkc().collect::<String>().to_lowercase();
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str(" and "),
            '\'' | '’' | '‘' | '`' | '´' => {}
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The core of a title: featured artists, bracketed parts and version suffixes removed.
pub fn title_core(title: &str) -> String {
    let raw: String = title.nfkc().collect();
    let title = BRACKETS.replace_all(&raw, " ");
    let title = FEAT.replace_all(&title, " ");
    let title = DASH_SUFFIX.replace(&title, "");
    let core = fold(&title);
    if core.is_empty() { fold(&raw) } else { core }
}

/// Version labels that name the usual release, not another recording: "Radio Edit" is
/// the version most uploads carry without saying so. Lengths still have to agree.
static NEUTRAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b((original|single|album|clean|explicit|main|short)\s+)?radio\s+(edit|version|mix|cut)\b|\b(single|album|original|remaster(ed)?|explicit|clean|main|mono|stereo|\d{4})\s+(version|edit)\b").unwrap()
});

/// Rendition words in the raw title (brackets included).
pub fn renditions(title: &str) -> BTreeSet<&'static str> {
    let folded = fold(title);
    let folded = NEUTRAL.replace_all(&folded, " ");
    RENDITION
        .iter()
        .filter(|(_, re)| re.is_match(&folded))
        .map(|(word, _)| *word)
        .collect()
}

/// Channel or artist name without "- Topic", "VEVO" or "Official".
pub fn strip_channel(name: &str) -> String {
    let name: String = name.nfkc().collect();
    CHANNEL_SUFFIX.replace(name.trim(), "").trim().to_owned()
}

/// Split an artist credit on `, & / x feat. ft. with and`, folded.
pub fn split_artists(credit: &str) -> Vec<String> {
    let credit: String = credit.nfkc().collect();
    ARTIST_SPLIT
        .split(&credit)
        .map(fold)
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn tokens(text: &str) -> BTreeSet<String> {
    fold(text)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Sørensen–Dice coefficient of two token sets.
pub fn token_set(a: &str, b: &str) -> f64 {
    let (a, b) = (tokens(a), tokens(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    2.0 * a.intersection(&b).count() as f64 / (a.len() + b.len()) as f64
}

/// Best of token-set and Jaro-Winkler similarity on folded text.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (fa, fb) = (fold(a), fold(b));
    if fa.is_empty() || fb.is_empty() {
        return 0.0;
    }
    if fa == fb || fa.replace(' ', "") == fb.replace(' ', "") {
        return 1.0;
    }
    token_set(&fa, &fb).max(strsim::jaro_winkler(&fa, &fb))
}

/// Parse "3:21" or "1:02:03" into seconds.
pub fn clock_seconds(text: &str) -> Option<u64> {
    let caps = DURATION.captures(text.trim())?;
    let hours: u64 = caps.get(1).map_or(Some(0), |h| h.as_str().parse().ok())?;
    let minutes: u64 = caps[2].parse().ok()?;
    let seconds: u64 = caps[3].parse().ok()?;
    (seconds < 60).then_some(hours * 3600 + minutes * 60 + seconds)
}

/// Parse an ISO 8601 duration such as `PT3M21S` (Tidal) into milliseconds.
pub fn iso8601_ms(text: &str) -> Option<u64> {
    let rest = text.strip_prefix("PT")?;
    let (mut total, mut number) = (0f64, String::new());
    for c in rest.chars() {
        match c {
            '0'..='9' | '.' => number.push(c),
            'H' | 'M' | 'S' => {
                let value: f64 = number.parse().ok()?;
                number.clear();
                total += value
                    * match c {
                        'H' => 3600.0,
                        'M' => 60.0,
                        _ => 1.0,
                    };
            }
            _ => return None,
        }
    }
    number.is_empty().then_some((total * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_decorations_but_keep_their_words() {
        for (raw, core) in [
            ("Fixture Song - Remastered 2011", "fixture song"),
            ("Fixture Song - 2011 Remaster", "fixture song"),
            ("Fixture Song (Remastered 2009)", "fixture song"),
            ("Fixture Song (feat. Guest Singer)", "fixture song"),
            ("Fixture Song feat. Guest Singer", "fixture song"),
            ("Fixture Song [Official Music Video]", "fixture song"),
            ("Fixture Song (Live at Fixture Hall)", "fixture song"),
            ("Fixture Song - Radio Edit", "fixture song"),
            ("Ｆｉｘｔｕｒｅ　Ｓｏｎｇ", "fixture song"),
            ("Rock & Roll", "rock and roll"),
            ("Don’t Stop", "dont stop"),
            ("Part One - Part Two", "part one part two"),
            ("(Intro)", "intro"),
        ] {
            assert_eq!(title_core(raw), core, "{raw}");
        }
    }

    #[test]
    fn release_labels_are_not_other_renditions() {
        assert!(renditions("Cooler Than Me (Radio Edit)").is_empty());
        assert!(renditions("For You (Original Radio Edit)").is_empty());
        assert!(renditions("Song - Single Version").is_empty());
        assert!(renditions("Song (2011 Version)").is_empty());
        assert_eq!(
            renditions("Waves (Robin Schulz Remix Radio Edit)")
                .into_iter()
                .collect::<Vec<_>>(),
            ["remix"]
        );
        assert_eq!(
            renditions("Song (Acoustic Version)")
                .into_iter()
                .collect::<Vec<_>>(),
            ["acoustic", "version"]
        );
    }

    #[test]
    fn rendition_words_respect_word_boundaries() {
        assert!(renditions("Fixture Song (Live)").contains("live"));
        assert!(renditions("Fixture Song - Sped Up").contains("sped up"));
        assert!(renditions("Fixture Song (sped-up)").contains("sped up"));
        assert!(renditions("Alive").is_empty());
        assert!(renditions("Deluxe Edition").is_empty());
        assert!(renditions("Undercover Lover").is_empty());
        assert!(renditions("Fixture Song (8D Audio)").contains("8d"));
    }

    #[test]
    fn artists_and_channels_split_and_strip() {
        assert_eq!(
            split_artists("Alpha, Beta & Gamma feat. Delta"),
            ["alpha", "beta", "gamma", "delta"]
        );
        assert_eq!(split_artists("Alpha x Beta"), ["alpha", "beta"]);
        assert_eq!(strip_channel("Fixture Artist - Topic"), "Fixture Artist");
        assert_eq!(strip_channel("FixtureArtistVEVO"), "FixtureArtist");
        assert!(similarity("FixtureArtist", "Fixture Artist") >= 0.999);
    }

    #[test]
    fn durations_parse() {
        assert_eq!(clock_seconds("3:21"), Some(201));
        assert_eq!(clock_seconds("1:02:03"), Some(3723));
        assert_eq!(clock_seconds("3:75"), None);
        assert_eq!(clock_seconds("Album"), None);
        assert_eq!(iso8601_ms("PT3M21S"), Some(201_000));
        assert_eq!(iso8601_ms("PT1H2M3.5S"), Some(3_723_500));
        assert_eq!(iso8601_ms("P1D"), None);
    }
}
