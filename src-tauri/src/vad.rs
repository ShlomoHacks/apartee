//! Voice activity detection with Silero (transcribe.cpp). Used to confirm a
//! pause before a line is closed: the speech model sometimes outputs a word
//! late, so "no new word" alone would cut a sentence in two.

use std::path::Path;

use anyhow::{anyhow, Result};
use transcribe_cpp::{Backend, Model, ModelOptions, VadSession, VadSessionOptions};

pub const SAMPLE_RATE: usize = 16_000;

/// Frames at or above this probability count as voice (Silero's usual
/// end-of-speech threshold: generous, so a soft word is never cut).
const VOICE_PROB: f32 = 0.35;

/// Silero VAD scorer. One per audio stream (it keeps recurrent state).
pub struct SileroVad {
    session: VadSession,
    frame_samples: usize,
}

impl SileroVad {
    pub fn load(model_path: &Path) -> Result<Self> {
        let model = Model::load_with(model_path, &ModelOptions { backend: Backend::Cpu, ..Default::default() })
            .map_err(|e| anyhow!("load VAD model: {e}"))?;
        let info = model.vad_info().map_err(|e| anyhow!("not a VAD model: {e}"))?;
        if info.sample_rate as usize != SAMPLE_RATE || info.frame_samples <= 0 {
            return Err(anyhow!("unsupported VAD model: {} Hz, {} samples per frame", info.sample_rate, info.frame_samples));
        }
        let session = model
            .vad_session_with(&VadSessionOptions { n_threads: 1 })
            .map_err(|e| anyhow!("VAD session: {e}"))?;
        Ok(Self { session, frame_samples: info.frame_samples as usize })
    }

    /// Speech probability for each whole frame in `pcm` (length must be a multiple of the frame size).
    fn score(&mut self, pcm: &[f32]) -> Result<Vec<f32>> {
        let result = self.session.stream_feed(pcm).map_err(|e| anyhow!("VAD: {e}"))?;
        Ok(result.probs)
    }
}

/// Tracks when voice was last heard on a 16 kHz stream.
pub struct VoiceClock {
    vad: SileroVad,
    pending: Vec<f32>,
    /// Samples scored so far.
    scored: u64,
    /// End of the last voiced frame, in samples.
    last_voice: u64,
}

impl VoiceClock {
    pub fn new(vad: SileroVad) -> Self {
        Self { vad, pending: Vec::new(), scored: 0, last_voice: 0 }
    }

    pub fn push(&mut self, pcm: &[f32]) {
        self.pending.extend_from_slice(pcm);
        let frame = self.vad.frame_samples;
        let whole = self.pending.len() / frame * frame;
        if whole == 0 {
            return;
        }
        let block: Vec<f32> = self.pending.drain(..whole).collect();
        match self.vad.score(&block) {
            Ok(probs) => {
                for p in probs {
                    self.scored += frame as u64;
                    if p >= VOICE_PROB {
                        self.last_voice = self.scored;
                    }
                }
            }
            Err(e) => {
                // Without scores the audio counts as quiet: lines then end on word timing alone.
                log::error!("{e}");
                self.scored += whole as u64;
            }
        }
    }

    /// Audio dropped because the Mac fell behind: it counts as quiet, unscored.
    pub fn skip(&mut self, samples: u64) {
        self.pending.clear();
        self.scored += samples;
    }

    /// Time since voice was last heard, ms (up to the audio scored so far).
    pub fn quiet_ms(&self) -> u64 {
        (self.scored - self.last_voice) * 1000 / SAMPLE_RATE as u64
    }
}
