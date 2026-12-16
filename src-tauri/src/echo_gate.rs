//! Acoustic echo gate. Without a headset the microphone re-hears the call
//! played by the speakers. That echo is a delayed, quieter copy of the system
//! audio, so its loudness envelope follows the system audio's envelope closely.
//! Mic segments whose envelope correlates strongly with the system audio at the
//! same moment are dropped before they reach the transcript.
//!
//! The salesperson's own voice does not follow the client's syllables, so it
//! passes, even while both talk. The text-level filter (`echo.rs`) stays as a
//! backstop for anything that gets through.

use std::collections::VecDeque;

/// Envelope resolution: one value per 10 ms at 16 kHz.
pub const FRAME: usize = 160;
const FRAMES_PER_MS: f64 = 1.0 / 10.0;
/// Echo arrives after the system audio by speaker-to-mic and buffering delay.
const MAX_LAG_FRAMES: usize = 40; // 400 ms either way (the two streams' clocks differ slightly)
/// Correlation of log envelopes above which a mic segment is echo.
const ECHO_CORRELATION: f32 = 0.6;
/// System audio quieter than this (RMS) is silence: no echo is possible.
const SYSTEM_SILENCE_RMS: f32 = 0.004;
/// Envelope history kept for the system stream (about 2 minutes).
const KEEP_FRAMES: usize = 12_000;

fn log_rms(frame: &[f32]) -> f32 {
    let e = frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32;
    (e.sqrt() + 1e-4).log10()
}

/// Log-RMS envelope of 16 kHz audio, one value per 10 ms.
pub fn envelope(pcm: &[f32]) -> Vec<f32> {
    pcm.chunks_exact(FRAME).map(log_rms).collect()
}

/// Rolling envelope of the system (Client) stream, indexed from stream start.
#[derive(Default)]
pub struct EnvelopeTrack {
    first_frame: u64,
    frames: VecDeque<f32>,
    rms: VecDeque<f32>,
    pending: Vec<f32>,
}

impl EnvelopeTrack {
    pub fn push(&mut self, pcm_16k: &[f32]) {
        self.pending.extend_from_slice(pcm_16k);
        let whole = self.pending.len() / FRAME * FRAME;
        for frame in self.pending[..whole].chunks_exact(FRAME) {
            self.frames.push_back(log_rms(frame));
            let e = frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32;
            self.rms.push_back(e.sqrt());
        }
        self.pending.drain(..whole);
        while self.frames.len() > KEEP_FRAMES {
            self.frames.pop_front();
            self.rms.pop_front();
            self.first_frame += 1;
        }
    }

    /// Audio dropped because the Mac fell behind: silence, so positions stay on the call's clock.
    pub fn skip(&mut self, samples: u64) {
        let total = self.pending.len() as u64 + samples;
        let mut frames = (total / FRAME as u64) as usize;
        self.pending = vec![0.0; (total % FRAME as u64) as usize];
        if frames > KEEP_FRAMES {
            self.first_frame += (self.frames.len() + frames - KEEP_FRAMES) as u64;
            self.frames.clear();
            self.rms.clear();
            frames = KEEP_FRAMES;
        }
        let silent = log_rms(&[0.0; FRAME]);
        for _ in 0..frames {
            self.frames.push_back(silent);
            self.rms.push_back(0.0);
        }
        while self.frames.len() > KEEP_FRAMES {
            self.frames.pop_front();
            self.rms.pop_front();
            self.first_frame += 1;
        }
    }

    /// Envelope and peak RMS between two stream positions (ms), clipped to what is kept.
    fn window(&self, start_ms: u64, end_ms: u64) -> (Vec<f32>, f32) {
        let from = ((start_ms as f64 * FRAMES_PER_MS) as u64).max(self.first_frame);
        let to = ((end_ms as f64 * FRAMES_PER_MS) as u64).min(self.first_frame + self.frames.len() as u64);
        if to <= from {
            return (Vec::new(), 0.0);
        }
        let (a, b) = ((from - self.first_frame) as usize, (to - self.first_frame) as usize);
        let env: Vec<f32> = self.frames.range(a..b).copied().collect();
        let peak = self.rms.range(a..b).copied().fold(0.0, f32::max);
        (env, peak)
    }
}

fn pearson(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n < 10 {
        return 0.0;
    }
    let (a, b) = (&a[..n], &b[..n]);
    let ma = a.iter().sum::<f32>() / n as f32;
    let mb = b.iter().sum::<f32>() / n as f32;
    let (mut cov, mut va, mut vb) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        let (x, y) = (a[i] - ma, b[i] - mb);
        cov += x * y;
        va += x * x;
        vb += y * y;
    }
    if va <= 1e-6 || vb <= 1e-6 {
        return 0.0;
    }
    cov / (va.sqrt() * vb.sqrt())
}

/// Best correlation of `mic` against `system` over every lag in the window.
/// `system` starts `MAX_LAG_FRAMES` before `mic` and ends that much after.
pub fn best_correlation(mic: &[f32], system: &[f32]) -> f32 {
    if system.len() < mic.len() {
        return pearson(mic, system);
    }
    (0..=system.len() - mic.len()).map(|lag| pearson(mic, &system[lag..lag + mic.len()])).fold(f32::MIN, f32::max)
}

/// Decide whether a mic segment (16 kHz PCM spanning `start_ms..end_ms`) is echo.
pub fn is_echo(track: &EnvelopeTrack, mic_pcm: &[f32], start_ms: u64, end_ms: u64) -> bool {
    let lag_ms = MAX_LAG_FRAMES as u64 * 10;
    let (system, peak) = track.window(start_ms.saturating_sub(lag_ms), end_ms + lag_ms);
    if peak < SYSTEM_SILENCE_RMS {
        return false; // the call was silent: this can only be the salesperson
    }
    let mic = envelope(mic_pcm);
    let c = best_correlation(&mic, &system);
    log::info!("echo gate: correlation {c:.2} over {} frames -> {}", mic.len(), if c >= ECHO_CORRELATION { "echo, dropped" } else { "kept" });
    c >= ECHO_CORRELATION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_audio_keeps_positions_on_the_call_clock() {
        let mut t = EnvelopeTrack::default();
        t.push(&[0.1; 1_000]);
        t.skip(5_000);
        // 6000 samples in: 37 whole frames, 80 samples pending.
        assert_eq!(t.first_frame + t.frames.len() as u64, 37);
        assert_eq!(t.pending.len(), 80);
        // A gap longer than the history: only the kept frames remain, still on the clock.
        t.skip(16_000 * 200);
        assert_eq!(t.frames.len(), KEEP_FRAMES);
        assert_eq!(t.first_frame + t.frames.len() as u64, (6_000 + 16_000 * 200) / FRAME as u64);
    }

    /// Deterministic noise.
    fn rng(seed: &mut u64) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % 10_000) as f32 / 5_000.0 - 1.0
    }

    /// Speech-like test signal: noise in bursts (syllables) with pauses.
    fn speech(seconds: f32, seed: u64) -> Vec<f32> {
        let mut s = seed;
        let n = (seconds * 16_000.0) as usize;
        let mut out = Vec::with_capacity(n);
        let mut amp = 0.0f32;
        for i in 0..n {
            if i % 1_600 == 0 {
                // new 100 ms "syllable": loud, quiet or silent
                let r = rng(&mut s);
                amp = if r > 0.3 { 0.3 } else if r > -0.4 { 0.08 } else { 0.0 };
            }
            out.push(amp * rng(&mut s));
        }
        out
    }

    fn track_of(pcm: &[f32]) -> EnvelopeTrack {
        let mut t = EnvelopeTrack::default();
        for c in pcm.chunks(480) {
            t.push(c);
        }
        t
    }

    #[test]
    fn delayed_quieter_copy_of_the_call_is_echo() {
        let system = speech(6.0, 7);
        let track = track_of(&system);
        // Mic hears the speakers 90 ms later, at 25% volume, plus room noise.
        let delay = 1_440;
        let mut seed = 99;
        let mic: Vec<f32> = (0..16_000 * 4)
            .map(|i| 0.25 * system[16_000 + i - delay] + 0.004 * rng(&mut seed))
            .collect();
        assert!(is_echo(&track, &mic, 1_000, 5_000));
    }

    #[test]
    fn salesperson_speaking_over_the_call_is_not_echo() {
        let system = speech(6.0, 7);
        let track = track_of(&system);
        let me = speech(4.0, 12345);
        // Own voice, loud, with a little echo underneath.
        let mic: Vec<f32> = (0..16_000 * 4).map(|i| me[i] + 0.08 * system[16_000 + i - 1_440]).collect();
        assert!(!is_echo(&track, &mic, 1_000, 5_000));
    }

    #[test]
    fn mic_speech_while_the_call_is_silent_is_never_echo() {
        let track = track_of(&vec![0.0; 16_000 * 6]);
        let me = speech(4.0, 5);
        assert!(!is_echo(&track, &me, 1_000, 5_000));
    }

    #[test]
    fn track_keeps_a_bounded_history() {
        let mut t = EnvelopeTrack::default();
        t.push(&vec![0.1; FRAME * (KEEP_FRAMES + 500)]);
        assert_eq!(t.frames.len(), KEEP_FRAMES);
        assert_eq!(t.first_frame, 500);
        // A window older than what is kept comes back empty, not wrong.
        assert!(t.window(0, 1_000).0.is_empty());
    }
}

