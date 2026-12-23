//! Keeps the server's idea of our microphone, sound and away state equal to ours.
//!
//! The server refuses commands that come too quickly. The library assumes that every change succeeds,
//! so a refused one has to be sent again, or others would not hear someone who seems unmuted.

use std::time::{Duration, Instant};

/// Quick clicks within this time are sent as one change.
const PAUSE: Duration = Duration::from_millis(300);
const LONGEST_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub muted: bool,
    pub deaf: bool,
    /// None until the user changes it.
    pub away: Option<bool>,
}

#[derive(Default)]
pub struct Sync {
    waiting: Option<(u16, Status)>,
    /// None if we do not know what the server has.
    confirmed: Option<Status>,
    not_before: Option<Instant>,
    refusals: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotOurs,
    Accepted,
    /// The first refusal in a row; the user should know that others see the old state.
    Refused,
    RefusedAgain,
}

impl Sync {
    pub fn due(&self, want: Status, now: Instant) -> bool {
        self.waiting.is_none() && self.confirmed != Some(want) && self.not_before.is_none_or(|t| now >= t)
    }

    pub fn sent(&mut self, handle: u16, status: Status, now: Instant) {
        self.waiting = Some((handle, status));
        self.not_before = Some(now + PAUSE);
    }

    pub fn answer(&mut self, handle: u16, accepted: bool, now: Instant) -> Outcome {
        let Some((_, status)) = self.waiting.take_if(|w| w.0 == handle) else { return Outcome::NotOurs };
        if accepted {
            self.confirmed = Some(status);
            self.refusals = 0;
            return Outcome::Accepted;
        }
        // The library already believes in the refused change, so even going back has to be sent.
        self.confirmed = None;
        let wait = Duration::from_secs(1 << self.refusals.min(3)).min(LONGEST_WAIT);
        self.not_before = Some(now + wait);
        self.refusals += 1;
        if self.refusals == 1 { Outcome::Refused } else { Outcome::RefusedAgain }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(muted: bool) -> Status {
        Status { muted, deaf: false, away: None }
    }

    /// Clicks quickly, with a server that refuses everything above a limit of commands per second.
    fn spam(clicks: u32, every_ms: u64, limit: usize) -> (Status, Option<Status>, usize, u32) {
        let start = Instant::now();
        let (mut sync, mut want, mut server) = (Sync::default(), status(false), None);
        let (mut accepted, mut sent, mut refused): (Vec<u64>, usize, u32) = (Vec::new(), 0, 0);
        let mut answers: Vec<(u64, u16, bool)> = Vec::new();
        for ms in 0..60_000u64 {
            let now = start + Duration::from_millis(ms);
            if ms % every_ms == 0 && ms / every_ms < clicks as u64 {
                want.muted = !want.muted;
            }
            answers.retain(|&(at, handle, ok)| {
                if at == ms {
                    sync.answer(handle, ok, now);
                }
                at != ms
            });
            if sync.due(want, now) {
                let ok = accepted.iter().filter(|t| ms - **t < 1000).count() < limit;
                if ok {
                    accepted.push(ms);
                    server = Some(want);
                } else {
                    refused += 1;
                }
                sync.sent(sent as u16, want, now);
                answers.push((ms + 40, sent as u16, ok));
                sent += 1;
            }
        }
        (want, server, sent, refused)
    }

    #[test]
    fn server_ends_up_with_the_last_choice() {
        for clicks in [1, 2, 7, 40, 41] {
            for limit in [1, 2, 100] {
                let (want, server, sent, refused) = spam(clicks, 60, limit);
                assert_eq!(server, Some(want), "{clicks} clicks, limit {limit}");
                assert!(sent <= 12, "{sent} commands for {clicks} clicks");
                assert!(limit == 100 && refused == 0 || limit < 100);
            }
        }
        assert!(spam(41, 60, 1).3 > 0);
    }

    #[test]
    fn going_back_after_a_refusal_is_sent_too() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let mut s = Sync::default();
        s.sent(1, status(false), now);
        assert_eq!(s.answer(9, true, now), Outcome::NotOurs);
        assert!(!s.due(status(true), later));
        assert_eq!(s.answer(1, true, now), Outcome::Accepted);
        assert!(!s.due(status(false), later) && s.due(status(true), later));
        s.sent(2, status(true), later);
        assert_eq!(s.answer(2, false, later), Outcome::Refused);
        assert!(!s.due(status(false), later) && s.due(status(false), later + Duration::from_secs(1)));
        s.sent(3, status(false), later);
        assert_eq!(s.answer(3, false, later), Outcome::RefusedAgain);
    }
}
