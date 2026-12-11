//! Vote-skip arithmetic (plan §3 `/skip`, `/voteskip`). Pure; the actor keeps the voter set.

use std::collections::HashSet;

/// Votes needed with `listeners` humans in the bot's channel: `ceil(listeners * ratio)`, at
/// least `min`, but never more than there are listeners (and at least one).
pub fn needed(listeners: usize, ratio: f64, min: u32) -> usize {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let by_ratio = (listeners as f64 * ratio).ceil() as usize;
    by_ratio.max(min as usize).min(listeners.max(1)).max(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipDecision {
    /// Skip now: a DJ, the requester, or the vote reached its threshold.
    Skip,
    /// Counted; not enough yet.
    Counted { have: usize, need: usize },
    /// This user already voted for this track.
    AlreadyVoted { have: usize, need: usize },
}

/// One `/skip` or `/voteskip` press. `force` is the DJ / own-track shortcut (`/skip` only).
/// `listeners` must be the current listeners, so voters who left are dropped from the count.
pub fn decide(
    voters: &mut HashSet<u64>,
    user: u64,
    force: bool,
    listeners: &HashSet<u64>,
    ratio: f64,
    min: u32,
) -> SkipDecision {
    if force {
        return SkipDecision::Skip;
    }
    voters.retain(|v| listeners.contains(v));
    let need = needed(listeners.len(), ratio, min);
    let fresh = voters.insert(user);
    let have = voters.len();
    if have >= need {
        SkipDecision::Skip
    } else if fresh {
        SkipDecision::Counted { have, need }
    } else {
        SkipDecision::AlreadyVoted { have, need }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needed_table() {
        // (listeners, ratio, min) -> needed
        let table = [
            (0, 0.5, 1, 1),
            (1, 0.5, 1, 1),
            (2, 0.5, 1, 1),
            (3, 0.5, 1, 2),
            (4, 0.5, 1, 2),
            (5, 0.5, 1, 3),
            (3, 1.0, 1, 3),
            (10, 0.1, 3, 3),
            (2, 0.1, 3, 2),
            (6, 0.34, 1, 3),
            (4, f64::NAN, 1, 2),
            (4, 7.0, 1, 4),
        ];
        for (listeners, ratio, min, want) in table {
            assert_eq!(
                needed(listeners, ratio, min),
                want,
                "{listeners} {ratio} {min}"
            );
        }
    }

    fn set(ids: &[u64]) -> HashSet<u64> {
        ids.iter().copied().collect()
    }

    #[test]
    fn three_listeners_need_two_votes() {
        let listeners = set(&[1, 2, 3]);
        let mut voters = HashSet::new();
        assert_eq!(
            decide(&mut voters, 1, false, &listeners, 0.5, 1),
            SkipDecision::Counted { have: 1, need: 2 }
        );
        assert_eq!(
            decide(&mut voters, 1, false, &listeners, 0.5, 1),
            SkipDecision::AlreadyVoted { have: 1, need: 2 }
        );
        assert_eq!(
            decide(&mut voters, 2, false, &listeners, 0.5, 1),
            SkipDecision::Skip
        );
    }

    #[test]
    fn force_skips_and_departed_voters_do_not_count() {
        let mut voters = set(&[7, 8]);
        assert_eq!(
            decide(&mut voters, 1, true, &set(&[1]), 1.0, 1),
            SkipDecision::Skip
        );
        // 7 and 8 left the channel: only 1's vote counts against 3 listeners at ratio 1.0.
        let listeners = set(&[1, 2, 3]);
        assert_eq!(
            decide(&mut voters, 1, false, &listeners, 1.0, 1),
            SkipDecision::Counted { have: 1, need: 3 }
        );
        assert_eq!(voters, set(&[1]));
    }
}
