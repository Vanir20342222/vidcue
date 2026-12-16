//! Voice join watchdog (plan §1 "DAVE handling"), as a pure state machine.
//!
//! - A join that does not connect within `connect_timeout` (10 s), a runtime
//!   `DriverDisconnect` that the bot did not ask for, or close code 4017 (DAVE required)
//!   means: leave, wait `rejoin_delay` (1 s), join again. At most `max_attempts` (3) joins per
//!   episode, then the watchdog reports failure. A drop after a successful (re)join starts a
//!   new episode, but more than `max_attempts` drops within `recovery_window` (60 s) also give
//!   up, so a session that connects and then drops every time does not rejoin forever.
//! - Being removed from voice (kicked, channel deleted) or moved by a moderator is not a
//!   failure: the actor confirms it with the live connection state and feeds
//!   [`Input::Removed`] (go idle, no rejoin) or [`Input::Moved`] (follow the new channel).
//! - After a connect it waits `settle` before audio may start: songbird 0.6.1 exposes no
//!   DAVE/MLS-ready event, so a fixed settle (default 1500 ms) stands in for one.
//! - Membership changes in the bot's channel are recorded with the phase they happened in,
//!   the measurement point for songbird issue #310 (mode 3: silence after someone joins).
//!
//! The actor executes the returned [`Action`]s in order and feeds the results back; timers are
//! the actor's job, so these tests need no clock.

use std::collections::VecDeque;
use std::time::Duration;

use poise::serenity_prelude::ChannelId;
use serde::Serialize;

/// Diagnostics kept per guild (oldest dropped first).
pub const DIAG_CAPACITY: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub connect_timeout: Duration,
    pub rejoin_delay: Duration,
    pub max_attempts: u32,
    pub settle: Duration,
    /// Runtime drops are counted over this window; more than `max_attempts` of them give up.
    pub recovery_window: Duration,
    /// After a 4014/4022 close, how long the actor waits for the gateway to say whether the
    /// bot was removed (the two arrive on different connections in no fixed order).
    pub removal_grace: Duration,
}

impl Policy {
    pub fn new(settle: Duration) -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            rejoin_delay: Duration::from_secs(1),
            max_attempts: 3,
            settle,
            recovery_window: Duration::from_secs(60),
            removal_grace: Duration::from_secs(2),
        }
    }
}

/// Why a connection failed or ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "name", content = "code")]
pub enum Cause {
    /// No connect within the timeout.
    ConnectTimeout,
    /// Close code 4017: Discord requires DAVE and the handshake failed.
    DaveRequired,
    /// The voice websocket closed with another (or no) close code.
    WsClosed(Option<u16>),
    /// The bot left on purpose (leave, channel move). Never triggers a rejoin.
    Requested,
    Io,
    Protocol,
    Internal,
    /// The gateway could not send the voice state update (shard down).
    Gateway,
    /// Discord removed the bot from its channel (moderator disconnect, channel deleted).
    Removed,
}

impl Cause {
    pub fn describe(self) -> String {
        match self {
            Self::ConnectTimeout => "voice connect timed out".into(),
            Self::DaveRequired => "E2EE (DAVE) handshake failed (4017)".into(),
            Self::WsClosed(Some(code)) => format!("voice connection closed ({code})"),
            Self::WsClosed(None) => "voice connection closed".into(),
            Self::Requested => "left on request".into(),
            Self::Io => "network error".into(),
            Self::Protocol => "voice protocol error".into(),
            Self::Internal => "voice driver error".into(),
            Self::Gateway => "Discord gateway unavailable".into(),
            Self::Removed => "removed from the voice channel".into(),
        }
    }

    /// Close codes Discord uses when the bot was disconnected on purpose (4014: kicked, channel
    /// deleted, or the gateway session ended; 4022: call terminated). Only a rejoin if the bot
    /// is still in a channel after the gateway caught up.
    pub fn may_mean_removed(self) -> bool {
        matches!(self, Self::WsClosed(Some(4014 | 4022)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// A user or the soak asks to be in `channel`.
    Join(ChannelId),
    /// A user asks to leave.
    Leave,
    /// The backend's join returned connected.
    Connected,
    /// The backend's join failed or timed out.
    ConnectFailed(Cause),
    /// The driver dropped an established connection.
    Disconnected(Cause),
    /// The driver resumed on its own (diagnostic only).
    Reconnected,
    /// The last [`Action::Wait`] finished.
    WaitElapsed,
    /// Someone joined (`true`) or left the bot's channel.
    Membership { joined: bool },
    /// The bot is no longer in voice at Discord (confirmed by the caller): go idle, no rejoin.
    Removed(Cause),
    /// A moderator moved the bot; the connection followed (confirmed by the caller).
    Moved(ChannelId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Join {
        channel: ChannelId,
        attempt: u32,
        timeout: Duration,
    },
    Leave,
    Wait(Duration),
    /// Audio may start.
    Ready,
    /// Give up and tell the user.
    Failed {
        attempts: u32,
        cause: Cause,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "phase")]
pub enum Phase {
    Idle,
    Connecting {
        attempt: u32,
    },
    Settling {
        attempt: u32,
    },
    Ready,
    /// Waiting to rejoin after `attempt` failed joins (0 = after a runtime disconnect).
    Backoff {
        attempt: u32,
        cause: Cause,
    },
    Failed {
        cause: Cause,
    },
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting { .. } => "connecting",
            Self::Settling { .. } => "settling",
            Self::Ready => "ready",
            Self::Backoff { .. } => "backoff",
            Self::Failed { .. } => "failed",
        }
    }
}

/// One timestamped diagnostic record. `at_ms` is supplied by the caller.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiagEntry {
    pub at_ms: u64,
    /// Phase when the input arrived.
    pub phase: &'static str,
    pub event: DiagEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum DiagEvent {
    JoinAttempt { attempt: u32 },
    Connected { attempt: u32 },
    ConnectFailed { attempt: u32, cause: Cause },
    Disconnected { cause: Cause },
    Reconnected,
    Ready,
    GaveUp { attempts: u32, cause: Cause },
    MemberJoined,
    MemberLeft,
    Left,
    Removed { cause: Cause },
    Moved,
}

#[derive(Debug)]
pub struct Watchdog {
    policy: Policy,
    channel: Option<ChannelId>,
    phase: Phase,
    /// Joins beyond the first since the last user `Join` (initial retries plus recoveries).
    rejoins: u32,
    /// Between a runtime drop and the next Ready or give-up.
    recovering: bool,
    /// Times of runtime drops within `recovery_window`.
    drops: VecDeque<u64>,
    diag: VecDeque<DiagEntry>,
}

impl Watchdog {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            channel: None,
            phase: Phase::Idle,
            rejoins: 0,
            recovering: false,
            drops: VecDeque::new(),
            diag: VecDeque::new(),
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    pub fn channel(&self) -> Option<ChannelId> {
        self.channel
    }

    pub fn rejoins(&self) -> u32 {
        self.rejoins
    }

    /// True while recovering or after giving up: `/healthz` shows voice as degraded.
    pub fn degraded(&self) -> bool {
        match self.phase {
            Phase::Backoff { .. } | Phase::Failed { .. } => true,
            Phase::Connecting { attempt } | Phase::Settling { attempt } => {
                attempt > 1 || self.recovering
            }
            Phase::Idle | Phase::Ready => false,
        }
    }

    #[cfg(test)]
    pub fn diagnostics(&self) -> impl Iterator<Item = &DiagEntry> {
        self.diag.iter()
    }

    /// Removes and returns the recorded diagnostics (one soak cycle's worth).
    pub fn take_diagnostics(&mut self) -> Vec<DiagEntry> {
        self.diag.drain(..).collect()
    }

    fn record(&mut self, at_ms: u64, phase: Phase, event: DiagEvent) {
        if self.diag.len() == DIAG_CAPACITY {
            self.diag.pop_front();
        }
        self.diag.push_back(DiagEntry {
            at_ms,
            phase: phase.name(),
            event,
        });
    }

    fn join(&mut self, at_ms: u64, channel: ChannelId, attempt: u32) -> Vec<Action> {
        let before = self.phase;
        self.phase = Phase::Connecting { attempt };
        if attempt > 1 || matches!(before, Phase::Backoff { attempt: 0, .. }) {
            self.rejoins += 1;
        }
        self.record(at_ms, before, DiagEvent::JoinAttempt { attempt });
        vec![Action::Join {
            channel,
            attempt,
            timeout: self.policy.connect_timeout,
        }]
    }

    /// Stop trying: the channel is forgotten, so nothing reports the bot as still in it.
    fn give_up(&mut self, at_ms: u64, attempts: u32, cause: Cause) -> Vec<Action> {
        let before = self.phase;
        self.phase = Phase::Failed { cause };
        self.channel = None;
        self.recovering = false;
        self.drops.clear();
        self.record(at_ms, before, DiagEvent::GaveUp { attempts, cause });
        vec![Action::Leave, Action::Failed { attempts, cause }]
    }

    /// Back to idle: no channel, no recovery state.
    fn reset(&mut self) {
        self.channel = None;
        self.phase = Phase::Idle;
        self.recovering = false;
        self.drops.clear();
    }

    fn ready(&mut self, at_ms: u64, before: Phase) -> Vec<Action> {
        self.phase = Phase::Ready;
        self.recovering = false;
        self.record(at_ms, before, DiagEvent::Ready);
        vec![Action::Ready]
    }

    /// Leave, then either wait and rejoin or give up.
    fn fail(&mut self, at_ms: u64, failed_attempt: u32, cause: Cause) -> Vec<Action> {
        if failed_attempt >= self.policy.max_attempts {
            self.give_up(at_ms, failed_attempt, cause)
        } else {
            self.phase = Phase::Backoff {
                attempt: failed_attempt,
                cause,
            };
            vec![Action::Leave, Action::Wait(self.policy.rejoin_delay)]
        }
    }

    /// Feeds one input; returns the actions to run in order.
    pub fn on(&mut self, input: Input, at_ms: u64) -> Vec<Action> {
        let phase = self.phase;
        match (input, phase) {
            (Input::Join(channel), _) => {
                self.channel = Some(channel);
                self.rejoins = 0;
                self.recovering = false;
                self.drops.clear();
                self.join(at_ms, channel, 1)
            }
            (Input::Leave, _) => {
                self.reset();
                self.record(at_ms, phase, DiagEvent::Left);
                vec![Action::Leave]
            }
            (Input::Removed(cause), _) => {
                self.reset();
                self.record(at_ms, phase, DiagEvent::Removed { cause });
                vec![Action::Leave]
            }
            (Input::Moved(channel), Phase::Ready | Phase::Settling { .. }) => {
                if self.channel != Some(channel) {
                    self.channel = Some(channel);
                    self.record(at_ms, phase, DiagEvent::Moved);
                }
                vec![]
            }
            (Input::Moved(_), _) => vec![],
            (Input::Connected, Phase::Connecting { attempt }) => {
                self.record(at_ms, phase, DiagEvent::Connected { attempt });
                if self.policy.settle.is_zero() {
                    self.ready(at_ms, phase)
                } else {
                    self.phase = Phase::Settling { attempt };
                    vec![Action::Wait(self.policy.settle)]
                }
            }
            (Input::ConnectFailed(cause), Phase::Connecting { attempt }) => {
                self.record(at_ms, phase, DiagEvent::ConnectFailed { attempt, cause });
                self.fail(at_ms, attempt, cause)
            }
            (Input::Disconnected(cause), _) => {
                self.record(at_ms, phase, DiagEvent::Disconnected { cause });
                match phase {
                    _ if cause == Cause::Requested => vec![],
                    // A dropped session starts a new episode of up to `max_attempts` joins,
                    // unless it keeps dropping: more than `max_attempts` drops in the window
                    // give up.
                    Phase::Ready | Phase::Settling { .. } => {
                        let window = u64::try_from(self.policy.recovery_window.as_millis())
                            .unwrap_or(u64::MAX);
                        self.drops.retain(|&t| at_ms.saturating_sub(t) < window);
                        self.drops.push_back(at_ms);
                        let drops = u32::try_from(self.drops.len()).unwrap_or(u32::MAX);
                        if drops > self.policy.max_attempts {
                            self.give_up(at_ms, drops, cause)
                        } else {
                            self.recovering = true;
                            self.fail(at_ms, 0, cause)
                        }
                    }
                    _ => vec![],
                }
            }
            (Input::Reconnected, _) => {
                self.record(at_ms, phase, DiagEvent::Reconnected);
                vec![]
            }
            (Input::WaitElapsed, Phase::Settling { .. }) => self.ready(at_ms, phase),
            (Input::WaitElapsed, Phase::Backoff { attempt, .. }) => match self.channel {
                Some(channel) => self.join(at_ms, channel, attempt + 1),
                None => {
                    self.reset();
                    vec![]
                }
            },
            (Input::Membership { joined }, _) => {
                let event = if joined {
                    DiagEvent::MemberJoined
                } else {
                    DiagEvent::MemberLeft
                };
                self.record(at_ms, phase, event);
                vec![]
            }
            // Late or duplicate results (a connect after a timeout, a stray timer) change nothing.
            (Input::Connected | Input::ConnectFailed(_) | Input::WaitElapsed, _) => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CH: ChannelId = ChannelId::new(100000000000000011);

    fn dog() -> Watchdog {
        Watchdog::new(Policy::new(Duration::from_millis(1500)))
    }

    fn join(attempt: u32) -> Action {
        Action::Join {
            channel: CH,
            attempt,
            timeout: Duration::from_secs(10),
        }
    }

    const BACKOFF: [Action; 2] = [Action::Leave, Action::Wait(Duration::from_secs(1))];

    #[test]
    fn policy_defaults_match_the_plan() {
        let p = Policy::new(Duration::from_millis(1500));
        assert_eq!(p.connect_timeout, Duration::from_secs(10));
        assert_eq!(p.rejoin_delay, Duration::from_secs(1));
        assert_eq!(p.max_attempts, 3);
    }

    #[test]
    fn happy_path_settles_before_ready() {
        let mut w = dog();
        assert_eq!(w.on(Input::Join(CH), 0), [join(1)]);
        assert_eq!(w.phase(), Phase::Connecting { attempt: 1 });
        assert_eq!(
            w.on(Input::Connected, 800),
            [Action::Wait(Duration::from_millis(1500))]
        );
        assert_eq!(w.phase(), Phase::Settling { attempt: 1 });
        assert!(!w.degraded());
        assert_eq!(w.on(Input::WaitElapsed, 2300), [Action::Ready]);
        assert_eq!(w.phase(), Phase::Ready);
        assert_eq!(w.rejoins(), 0);
        assert_eq!(w.channel(), Some(CH));
    }

    #[test]
    fn zero_settle_is_ready_at_once() {
        let mut w = Watchdog::new(Policy::new(Duration::ZERO));
        w.on(Input::Join(CH), 0);
        assert_eq!(w.on(Input::Connected, 1), [Action::Ready]);
    }

    #[test]
    fn timeout_then_4017_then_success_uses_three_attempts() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        assert_eq!(
            w.on(Input::ConnectFailed(Cause::ConnectTimeout), 10_000),
            BACKOFF
        );
        assert!(w.degraded());
        assert_eq!(w.on(Input::WaitElapsed, 11_000), [join(2)]);
        assert_eq!(
            w.on(Input::ConnectFailed(Cause::DaveRequired), 11_500),
            BACKOFF
        );
        assert_eq!(w.on(Input::WaitElapsed, 12_500), [join(3)]);
        w.on(Input::Connected, 13_000);
        assert_eq!(w.on(Input::WaitElapsed, 14_500), [Action::Ready]);
        assert_eq!(w.rejoins(), 2);
        assert!(!w.degraded());
    }

    #[test]
    fn third_failure_gives_up() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        for attempt in 1..=2 {
            assert_eq!(w.on(Input::ConnectFailed(Cause::DaveRequired), 0), BACKOFF);
            assert_eq!(w.on(Input::WaitElapsed, 0), [join(attempt + 1)]);
        }
        assert_eq!(
            w.on(Input::ConnectFailed(Cause::DaveRequired), 0),
            [
                Action::Leave,
                Action::Failed {
                    attempts: 3,
                    cause: Cause::DaveRequired
                }
            ]
        );
        assert_eq!(
            w.phase(),
            Phase::Failed {
                cause: Cause::DaveRequired
            }
        );
        assert!(w.degraded());
        // A stray timer after giving up does nothing; a new join starts over.
        assert!(w.on(Input::WaitElapsed, 0).is_empty());
        assert_eq!(w.on(Input::Join(CH), 0), [join(1)]);
        assert_eq!(w.rejoins(), 0);
    }

    #[test]
    fn runtime_disconnect_rejoins_with_a_fresh_budget() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 0);
        w.on(Input::WaitElapsed, 0);
        assert_eq!(
            w.on(Input::Disconnected(Cause::DaveRequired), 60_000),
            BACKOFF
        );
        assert_eq!(
            w.phase(),
            Phase::Backoff {
                attempt: 0,
                cause: Cause::DaveRequired
            }
        );
        assert_eq!(w.on(Input::WaitElapsed, 61_000), [join(1)]);
        assert_eq!(w.rejoins(), 1, "a recovery join counts as a rejoin");
        assert!(w.degraded(), "still recovering during the first rejoin");
        w.on(Input::Connected, 61_500);
        assert!(w.degraded(), "and while it settles");
        w.on(Input::WaitElapsed, 63_000);
        assert!(!w.degraded());
        w.on(Input::Disconnected(Cause::DaveRequired), 64_000);
        w.on(Input::WaitElapsed, 65_000);
        for attempt in 1..=2 {
            assert_eq!(w.on(Input::ConnectFailed(Cause::Io), 0), BACKOFF);
            assert_eq!(w.on(Input::WaitElapsed, 0), [join(attempt + 1)]);
        }
        let last = w.on(Input::ConnectFailed(Cause::Io), 0);
        assert_eq!(
            last[1],
            Action::Failed {
                attempts: 3,
                cause: Cause::Io
            }
        );
        assert_eq!(w.rejoins(), 4);
        assert_eq!(w.channel(), None, "giving up forgets the channel");
        assert!(w.degraded());
    }

    #[test]
    fn drops_right_after_each_rejoin_give_up() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 0);
        w.on(Input::WaitElapsed, 0);
        let mut t = 10_000;
        for _ in 0..3 {
            assert_eq!(w.on(Input::Disconnected(Cause::DaveRequired), t), BACKOFF);
            assert_eq!(w.on(Input::WaitElapsed, t + 1_000), [join(1)]);
            w.on(Input::Connected, t + 1_500);
            assert_eq!(w.on(Input::WaitElapsed, t + 3_000), [Action::Ready]);
            t += 5_000;
        }
        assert_eq!(
            w.on(Input::Disconnected(Cause::DaveRequired), t),
            [
                Action::Leave,
                Action::Failed {
                    attempts: 4,
                    cause: Cause::DaveRequired
                }
            ]
        );
        assert!(w.degraded());
        assert_eq!(w.channel(), None);
    }

    #[test]
    fn drops_spread_beyond_the_window_keep_rejoining() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 0);
        w.on(Input::WaitElapsed, 0);
        for i in 0..6u64 {
            let t = (i + 1) * 30_000;
            assert_eq!(w.on(Input::Disconnected(Cause::Io), t), BACKOFF, "drop {i}");
            w.on(Input::WaitElapsed, t + 1_000);
            w.on(Input::Connected, t + 1_500);
            w.on(Input::WaitElapsed, t + 3_000);
        }
        assert_eq!(w.phase(), Phase::Ready);
    }

    #[test]
    fn removal_goes_idle_and_a_move_follows_the_channel() {
        let other = ChannelId::new(100000000000000012);
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 0);
        w.on(Input::WaitElapsed, 0);
        assert!(w.on(Input::Moved(other), 10).is_empty());
        assert_eq!(w.channel(), Some(other));
        assert_eq!(w.phase(), Phase::Ready);
        assert_eq!(
            w.on(Input::Removed(Cause::WsClosed(Some(4014))), 20),
            [Action::Leave]
        );
        assert_eq!(w.phase(), Phase::Idle);
        assert_eq!(w.channel(), None);
        assert!(!w.degraded());
        // A move while not connected changes nothing.
        assert!(w.on(Input::Moved(other), 30).is_empty());
        assert_eq!(w.channel(), None);
        let events: Vec<&DiagEvent> = w.diagnostics().map(|d| &d.event).collect();
        assert!(events.contains(&&DiagEvent::Moved));
        assert!(events.contains(&&DiagEvent::Removed {
            cause: Cause::WsClosed(Some(4014))
        }));
    }

    #[test]
    fn requested_disconnects_and_late_results_are_ignored() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 0);
        w.on(Input::WaitElapsed, 0);
        assert!(w.on(Input::Disconnected(Cause::Requested), 0).is_empty());
        assert!(w.on(Input::Connected, 0).is_empty());
        assert!(w.on(Input::ConnectFailed(Cause::Io), 0).is_empty());
        assert!(w.on(Input::Reconnected, 0).is_empty());
        assert_eq!(w.phase(), Phase::Ready);
        // While idle, a stale disconnect from the old session does not rejoin.
        assert_eq!(w.on(Input::Leave, 0), [Action::Leave]);
        assert!(w.on(Input::Disconnected(Cause::DaveRequired), 0).is_empty());
        assert_eq!(w.phase(), Phase::Idle);
        assert_eq!(w.channel(), None);
    }

    #[test]
    fn leave_during_backoff_stops_the_rejoin() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::ConnectFailed(Cause::ConnectTimeout), 0);
        w.on(Input::Leave, 0);
        assert!(w.on(Input::WaitElapsed, 0).is_empty());
        assert_eq!(w.phase(), Phase::Idle);
    }

    #[test]
    fn membership_changes_are_recorded_with_their_phase() {
        let mut w = dog();
        w.on(Input::Join(CH), 0);
        w.on(Input::Connected, 400);
        w.on(Input::Membership { joined: true }, 900);
        w.on(Input::WaitElapsed, 1900);
        w.on(Input::Membership { joined: true }, 5000);
        w.on(Input::Membership { joined: false }, 7000);
        let diag = w.take_diagnostics();
        let members: Vec<(&str, u64, &DiagEvent)> = diag
            .iter()
            .filter(|d| matches!(d.event, DiagEvent::MemberJoined | DiagEvent::MemberLeft))
            .map(|d| (d.phase, d.at_ms, &d.event))
            .collect();
        assert_eq!(
            members,
            [
                ("settling", 900, &DiagEvent::MemberJoined),
                ("ready", 5000, &DiagEvent::MemberJoined),
                ("ready", 7000, &DiagEvent::MemberLeft)
            ]
        );
        assert_eq!(diag[0].event, DiagEvent::JoinAttempt { attempt: 1 });
        assert!(w.take_diagnostics().is_empty(), "drained");
    }

    #[test]
    fn diagnostics_are_bounded_and_serialize() {
        let mut w = dog();
        for i in 0..(DIAG_CAPACITY as u64 + 10) {
            w.on(Input::Membership { joined: true }, i);
        }
        assert_eq!(w.diagnostics().count(), DIAG_CAPACITY);
        assert_eq!(w.diagnostics().next().unwrap().at_ms, 10);
        let entry = DiagEntry {
            at_ms: 3,
            phase: "connecting",
            event: DiagEvent::ConnectFailed {
                attempt: 1,
                cause: Cause::DaveRequired,
            },
        };
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            serde_json::json!({"at_ms":3,"phase":"connecting","event":{"kind":"connect_failed","attempt":1,"cause":{"name":"dave_required"}}})
        );
        let ws = serde_json::to_value(Cause::WsClosed(Some(4014))).unwrap();
        assert_eq!(ws, serde_json::json!({"name":"ws_closed","code":4014}));
    }
}
