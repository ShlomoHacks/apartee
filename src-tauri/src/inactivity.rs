//! "Are you still there?" A recording left running after the call ends keeps
//! counting call-hours (and, with voices around, AI). After ten minutes with
//! no sign of life (no transcript line, no shortcut, no button), the app asks;
//! with no answer in 40 seconds it stops and saves the recording. Speech or a
//! "Continue" during the countdown cancels it.

/// Ten quiet minutes before asking.
pub const QUIET_MS: u64 = 10 * 60_000;
/// How long the question waits for an answer.
pub const COUNTDOWN_MS: u64 = 40_000;

/// What the watch says to do after a tick.
#[derive(Debug, PartialEq)]
pub enum Step {
    Nothing,
    /// Ask "Are you still there?": the recording stops at `ends_at` (ms).
    Ask { ends_at: u64 },
    /// No answer: stop the recording.
    End,
}

/// The live recording's activity clock.
#[derive(Debug)]
pub struct Watch {
    quiet_ms: u64,
    countdown_ms: u64,
    last_activity: u64,
    /// When the question was asked, while it waits for an answer.
    asked_at: Option<u64>,
}

impl Watch {
    pub fn new(now: u64) -> Self {
        let (quiet_ms, countdown_ms) = durations();
        Self { quiet_ms, countdown_ms, last_activity: now, asked_at: None }
    }

    #[cfg(test)]
    fn with(now: u64, quiet_ms: u64, countdown_ms: u64) -> Self {
        Self { quiet_ms, countdown_ms, last_activity: now, asked_at: None }
    }

    /// Someone spoke or used the app. True when this answered an open question
    /// (the caller then hides it).
    pub fn activity(&mut self, now: u64) -> bool {
        self.last_activity = self.last_activity.max(now);
        self.asked_at.take().is_some()
    }

    /// When the open question ends the recording (ms), if one is open.
    pub fn ends_at(&self) -> Option<u64> {
        self.asked_at.map(|a| a + self.countdown_ms)
    }

    /// Called about once a second while recording.
    pub fn tick(&mut self, now: u64) -> Step {
        match self.asked_at {
            Some(a) if now >= a + self.countdown_ms => {
                self.asked_at = None;
                Step::End
            }
            Some(_) => Step::Nothing,
            None if now.saturating_sub(self.last_activity) >= self.quiet_ms => {
                self.asked_at = Some(now);
                Step::Ask { ends_at: now + self.countdown_ms }
            }
            None => Step::Nothing,
        }
    }
}

/// Development builds accept `APARTEE_QUIET_SECS` and `APARTEE_COUNTDOWN_SECS`, to try it without waiting.
fn durations() -> (u64, u64) {
    #[cfg(debug_assertions)]
    {
        let secs = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok()).filter(|s| *s > 0).map(|s| s * 1000);
        (secs("APARTEE_QUIET_SECS").unwrap_or(QUIET_MS), secs("APARTEE_COUNTDOWN_SECS").unwrap_or(COUNTDOWN_MS))
    }
    #[cfg(not(debug_assertions))]
    (QUIET_MS, COUNTDOWN_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: u64 = 600_000;
    const C: u64 = 40_000;

    #[test]
    fn asks_after_ten_quiet_minutes_then_ends() {
        let mut w = Watch::with(0, Q, C);
        assert_eq!(w.tick(Q - 1), Step::Nothing);
        assert_eq!(w.tick(Q), Step::Ask { ends_at: Q + C });
        assert_eq!(w.ends_at(), Some(Q + C));
        assert_eq!(w.tick(Q + C - 1), Step::Nothing);
        assert_eq!(w.tick(Q + C), Step::End);
        assert_eq!(w.ends_at(), None);
    }

    #[test]
    fn speech_resets_the_clock() {
        let mut w = Watch::with(0, Q, C);
        assert!(!w.activity(Q - 10));
        assert_eq!(w.tick(Q), Step::Nothing);
        assert_eq!(w.tick(2 * Q - 10), Step::Ask { ends_at: 2 * Q - 10 + C });
    }

    #[test]
    fn an_answer_cancels_the_countdown() {
        let mut w = Watch::with(0, Q, C);
        assert_eq!(w.tick(Q), Step::Ask { ends_at: Q + C });
        assert!(w.activity(Q + 5_000));
        assert_eq!(w.tick(Q + C), Step::Nothing);
        // And it asks again after another ten quiet minutes.
        assert_eq!(w.tick(Q + 5_000 + Q), Step::Ask { ends_at: Q + 5_000 + Q + C });
    }

    #[test]
    fn a_late_line_never_moves_the_clock_back() {
        let mut w = Watch::with(1_000, Q, C);
        w.activity(500);
        assert_eq!(w.tick(Q + 999), Step::Nothing);
        assert_eq!(w.tick(Q + 1_000), Step::Ask { ends_at: Q + 1_000 + C });
    }
}
