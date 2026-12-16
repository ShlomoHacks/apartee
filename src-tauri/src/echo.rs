//! Echo filter. Without a headset, the client's voice played by the speakers
//! is picked up again by the microphone and transcribed a second time as "Me".
//! Me lines are held briefly and dropped when most of their words already
//! appear in Client lines spoken at the same time.
//!
//! This is text-level suppression, not acoustic echo cancellation: real speech
//! from the salesperson shares few words with the client's, so it passes.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::audio::Speaker;
use crate::listen::TranscriptLine;

/// How long a Me line waits for the matching Client line before it is shown.
/// Most echo is dropped before transcription (`echo_gate.rs`), so this is a short backstop.
pub const HOLD: Duration = Duration::from_millis(2_500);
/// Client lines this close in time (ms) are compared with a Me line.
const TIME_SLACK_MS: u64 = 4_000;
/// Share of a Me line's words found in the Client lines to call it an echo.
const ECHO_RATIO: f32 = 0.6;
const KEEP_CLIENT_MS: u64 = 60_000;

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

fn overlaps(me: &TranscriptLine, client: &TranscriptLine) -> bool {
    client.start_ms <= me.end_ms + TIME_SLACK_MS && client.end_ms + TIME_SLACK_MS >= me.start_ms
}

/// True when `me` looks like the microphone re-hearing these client lines.
pub fn is_echo<'a>(me: &TranscriptLine, clients: impl IntoIterator<Item = &'a TranscriptLine>) -> bool {
    let me_words = words(&me.text);
    if me_words.is_empty() {
        return false;
    }
    let client_words: HashSet<String> = clients
        .into_iter()
        .filter(|c| overlaps(me, c))
        .flat_map(|c| words(&c.text))
        .collect();
    if client_words.is_empty() {
        return false;
    }
    let found = me_words.iter().filter(|w| client_words.contains(*w)).count();
    if me_words.len() < 3 {
        return found == me_words.len();
    }
    found as f32 / me_words.len() as f32 >= ECHO_RATIO
}

#[derive(Default)]
pub struct EchoFilter {
    clients: VecDeque<TranscriptLine>,
    held: VecDeque<(TranscriptLine, Instant)>,
}

impl EchoFilter {
    /// Feed a new line; returns the lines to show now.
    pub fn push(&mut self, line: TranscriptLine, now: Instant) -> Vec<TranscriptLine> {
        let mut out = Vec::new();
        match line.speaker {
            Speaker::Client => {
                let newest = line.end_ms;
                self.clients.push_back(line.clone());
                while self.clients.front().map(|c| newest.saturating_sub(c.end_ms) > KEEP_CLIENT_MS).unwrap_or(false) {
                    self.clients.pop_front();
                }
                let clients = &self.clients;
                self.held.retain(|(me, _)| {
                    let echo = is_echo(me, clients.iter());
                    if echo {
                        log::debug!("echo dropped: {}", me.text);
                    }
                    !echo
                });
                out.push(line);
            }
            Speaker::Me => {
                if is_echo(&line, self.clients.iter()) {
                    log::debug!("echo dropped: {}", line.text);
                } else {
                    self.held.push_back((line, now + HOLD));
                }
            }
        }
        out.extend(self.release(now));
        out
    }

    /// Me lines whose hold time is over.
    pub fn release(&mut self, now: Instant) -> Vec<TranscriptLine> {
        let mut out = Vec::new();
        while self.held.front().map(|(_, until)| *until <= now).unwrap_or(false) {
            out.push(self.held.pop_front().unwrap().0);
        }
        out
    }

    /// End of session: everything still held.
    pub fn flush(&mut self) -> Vec<TranscriptLine> {
        self.held.drain(..).map(|(l, _)| l).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(speaker: Speaker, start_ms: u64, end_ms: u64, text: &str) -> TranscriptLine {
        TranscriptLine { id: start_ms, speaker, text: text.into(), start_ms, end_ms, latency_ms: 0, partial: false, voice: None, voice_pending: false, voice_update: false, voice_fixed: false, voice_shares: Vec::new() }
    }

    // The real transcript from the first test: same audio, cut at different points.
    const CLIENT_1: &str = "is crazy right now because on the one hand, it seems like we are doubling our output of Garbo AI slop every single day, but on the other hand, there has been a genuine influx of great free open source software from genuinely good developers that are";
    const ME_1: &str = "The Mac app scene is crazy right now because on the one hand, it seems like we are doubling our output of Garbo AI slob every single day, but on the other hand, there has been a genuine influx of great free open source software from genuinely";

    #[test]
    fn mic_echo_of_the_client_is_dropped_whichever_arrives_first() {
        let t0 = Instant::now();
        // Me first, then Client.
        let mut f = EchoFilter::default();
        assert!(f.push(line(Speaker::Me, 1_000, 15_000, ME_1), t0).is_empty());
        let out = f.push(line(Speaker::Client, 0, 15_500, CLIENT_1), t0 + Duration::from_millis(500));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].speaker, Speaker::Client);
        assert!(f.release(t0 + HOLD * 2).is_empty());

        // Client first, then Me.
        let mut f = EchoFilter::default();
        f.push(line(Speaker::Client, 0, 15_500, CLIENT_1), t0);
        assert!(f.push(line(Speaker::Me, 1_000, 15_000, ME_1), t0).is_empty());
        assert!(f.flush().is_empty());
    }

    #[test]
    fn real_salesperson_speech_passes_even_during_client_speech() {
        let t0 = Instant::now();
        let mut f = EchoFilter::default();
        f.push(line(Speaker::Client, 0, 5_000, "How much does the Pro plan cost per agent?"), t0);
        assert!(f.push(line(Speaker::Me, 4_000, 7_000, "Great question, let me pull up our pricing page."), t0).is_empty());
        let out = f.release(t0 + HOLD);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].speaker, Speaker::Me);
    }

    #[test]
    fn same_words_far_apart_in_time_are_not_echo() {
        let me = line(Speaker::Me, 60_000, 62_000, "Does it integrate with Salesforce");
        let client = line(Speaker::Client, 0, 2_000, "Does it integrate with Salesforce");
        assert!(!is_echo(&me, [&client]));
    }

    #[test]
    fn short_me_line_is_echo_only_if_every_word_matches() {
        let client = line(Speaker::Client, 0, 2_000, "Okay, sounds good to me");
        assert!(is_echo(&line(Speaker::Me, 0, 1_000, "sounds good"), [&client]));
        assert!(!is_echo(&line(Speaker::Me, 0, 1_000, "yes exactly"), [&client]));
    }

    #[test]
    fn flush_returns_held_lines_at_the_end() {
        let mut f = EchoFilter::default();
        f.push(line(Speaker::Me, 0, 1_000, "Let me share my screen."), Instant::now());
        assert_eq!(f.flush().len(), 1);
    }
}
