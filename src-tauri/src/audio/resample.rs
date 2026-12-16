//! Resample any mono stream to 16 kHz for VAD and transcription.

use anyhow::{anyhow, Result};
use rubato::{FftFixedIn, Resampler};

pub const TARGET_RATE: u32 = 16_000;
const CHUNK: usize = 1024;

pub struct Resampler16k {
    inner: Option<FftFixedIn<f32>>,
    pending: Vec<f32>,
    input_rate: u32,
}

impl Resampler16k {
    pub fn new(input_rate: u32) -> Result<Self> {
        let inner = if input_rate == TARGET_RATE {
            None
        } else {
            Some(
                FftFixedIn::<f32>::new(input_rate as usize, TARGET_RATE as usize, CHUNK, 2, 1)
                    .map_err(|e| anyhow!("resampler {input_rate} Hz -> 16 kHz: {e}"))?,
            )
        };
        Ok(Self { inner, pending: Vec::new(), input_rate })
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    /// Feed samples at the input rate; returns whatever 16 kHz output is ready.
    pub fn push(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        let Some(rs) = self.inner.as_mut() else {
            return Ok(samples.to_vec());
        };
        self.pending.extend_from_slice(samples);
        let mut out = Vec::new();
        loop {
            let need = rs.input_frames_next();
            if self.pending.len() < need {
                break;
            }
            let block: Vec<f32> = self.pending.drain(..need).collect();
            let mut res = rs.process(&[block], None).map_err(|e| anyhow!("resample: {e}"))?;
            out.append(&mut res[0]);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_at_16k() {
        let mut r = Resampler16k::new(16_000).unwrap();
        assert_eq!(r.push(&[0.1, 0.2, 0.3]).unwrap(), vec![0.1, 0.2, 0.3]);
    }

    #[test]
    fn downsamples_48k_to_one_third_length() {
        let mut r = Resampler16k::new(48_000).unwrap();
        let input: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let mut out = Vec::new();
        for chunk in input.chunks(480) {
            out.extend(r.push(chunk).unwrap());
        }
        // Up to one block can still be buffered; the rest must come out at 1/3 length.
        assert!(out.len() > 15_000 && out.len() <= 16_000, "got {}", out.len());
    }
}
