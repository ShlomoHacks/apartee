//! Audio capture: the microphone (Me) and system audio (Client) as two
//! separate mono streams. Each source sends chunks of f32 samples at its own
//! sample rate; `Resampler16k` brings them to the 16 kHz the models expect.

pub mod devices;
pub mod mic;
pub mod resample;
#[cfg(target_os = "macos")]
pub mod system_tap;

/// A chunk of mono samples and the rate they were captured at.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    /// When it was captured: how far behind the transcription is.
    pub captured: std::time::Instant,
}

impl AudioChunk {
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> Self {
        Self { samples, sample_rate, captured: std::time::Instant::now() }
    }

    /// Its length in 16 kHz samples (the models' clock).
    pub fn samples_16k(&self) -> u64 {
        self.samples.len() as u64 * 16_000 / self.sample_rate.max(1) as u64
    }
}

/// Who is speaking. Two separate streams, so no diarization is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    /// Microphone: the salesperson.
    Me,
    /// System audio: the client, as heard through Google Meet.
    Client,
}

/// Downmix interleaved frames to mono by averaging channels.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(downmix(&[0.1, 0.2], 1), vec![0.1, 0.2]);
    }

    #[test]
    fn speaker_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&Speaker::Client).unwrap(), "\"client\"");
    }
}
