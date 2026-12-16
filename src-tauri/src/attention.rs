//! "Needs attention" during a recording (build plan, cards 4.1 and 4.2): one
//! reason at a time, shown in amber in the copilot, the live screen and the
//! menu-bar icon, so the rep fixes it before the call goes on without help.
//!
//! - no call audio: the call audio has been digital silence (a missing
//!   permission) or has given no client line, for 20 s of recording;
//! - mic silent: in a call (not listen-only), the microphone has delivered
//!   digital silence for 6 s (a denied microphone).

use std::time::Instant;

use serde::Serialize;

use crate::audio::Speaker;
use crate::listen::AudioHealth;

const NO_CALL_AUDIO_MS: u64 = 20_000;
const MIC_SILENT_MS: u128 = 6_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoCallAudio,
    MicSilent,
}

#[derive(Debug)]
pub struct Attention {
    started: Instant,
    /// Listen-only recording: no microphone stream.
    listen_only: bool,
    me: Option<AudioHealth>,
    client: Option<AudioHealth>,
    /// When the call audio last reported: none for a while means it delivers nothing at all.
    client_at: Option<Instant>,
    client_line: bool,
    recording: bool,
}

impl Default for Attention {
    fn default() -> Self {
        Self { started: Instant::now(), listen_only: false, me: None, client: None, client_at: None, client_line: false, recording: false }
    }
}

impl Attention {
    /// A new recording starts: everything is fine until shown otherwise.
    pub fn start(&mut self, listen_only: bool) {
        *self = Self { listen_only, recording: true, ..Self::default() };
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Listen mode, then "Join" (audit B.11): the microphone is checked like on a call, with
    /// a fresh grace period; "Leave" turns that off again.
    pub fn mic_joined(&mut self, on: bool) {
        if !self.recording {
            return;
        }
        self.listen_only = !on;
        self.me = None;
        if on {
            self.started = Instant::now();
        }
    }

    pub fn health(&mut self, h: AudioHealth) {
        match h.speaker {
            Speaker::Me => self.me = Some(h),
            Speaker::Client => {
                self.client = Some(h);
                self.client_at = Some(Instant::now());
            }
        }
    }

    pub fn client_line(&mut self) {
        self.client_line = true;
    }

    /// The most important reason now, if any.
    pub fn reason(&self) -> Option<Reason> {
        if !self.recording {
            return None;
        }
        let elapsed = self.started.elapsed().as_millis() as u64;
        if let Some(c) = &self.client {
            if elapsed > NO_CALL_AUDIO_MS && (!c.has_signal || (!self.client_line && c.silent_ms > NO_CALL_AUDIO_MS)) {
                return Some(Reason::NoCallAudio);
            }
        }
        // No report at all from the call audio, or none for a while: it delivers nothing (pilot
        // audit MAC-5). Before, that case never warned: a calm copilot that never answered.
        let quiet = self.client_at.map_or(elapsed, |t| t.elapsed().as_millis() as u64);
        if elapsed > NO_CALL_AUDIO_MS && quiet > NO_CALL_AUDIO_MS {
            return Some(Reason::NoCallAudio);
        }
        if !self.listen_only && self.started.elapsed().as_millis() > MIC_SILENT_MS && self.me.as_ref().is_some_and(|m| !m.has_signal) {
            return Some(Reason::MicSilent);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(speaker: Speaker, has_signal: bool, silent_ms: u64) -> AudioHealth {
        AudioHealth { speaker, has_signal, silent_ms, device: None, level: 0.0, busy: false }
    }

    #[test]
    fn a_call_audio_that_reports_nothing_warns() {
        let mut a = Attention::default();
        a.start(true);
        assert_eq!(a.reason(), None);
        a.started -= std::time::Duration::from_secs(25);
        // Not one report since the start.
        assert_eq!(a.reason(), Some(Reason::NoCallAudio));
        a.health(h(Speaker::Client, true, 0));
        a.client_line();
        assert_eq!(a.reason(), None);
        // Reports stop for longer than the allowance.
        a.client_at = Some(Instant::now() - std::time::Duration::from_secs(25));
        assert_eq!(a.reason(), Some(Reason::NoCallAudio));
    }

    #[test]
    fn nothing_until_a_problem_lasts() {
        let mut a = Attention::default();
        assert_eq!(a.reason(), None);
        a.start(false);
        a.health(h(Speaker::Client, false, 0));
        assert_eq!(a.reason(), None); // too early to tell
        a.started -= std::time::Duration::from_secs(25);
        assert_eq!(a.reason(), Some(Reason::NoCallAudio));
        a.health(h(Speaker::Client, true, 21_000));
        assert_eq!(a.reason(), Some(Reason::NoCallAudio)); // sound, but no client line yet
        a.client_line();
        assert_eq!(a.reason(), None);
        a.health(h(Speaker::Me, false, 0));
        assert_eq!(a.reason(), Some(Reason::MicSilent));
        a.health(h(Speaker::Me, true, 0));
        assert_eq!(a.reason(), None);
        a.stop();
        assert_eq!(a.reason(), None);
    }

    #[test]
    fn listen_only_has_no_microphone() {
        let mut a = Attention::default();
        a.start(true);
        a.started -= std::time::Duration::from_secs(10);
        a.health(h(Speaker::Me, false, 0));
        assert_eq!(a.reason(), None);
    }
}
