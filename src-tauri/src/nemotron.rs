//! Speaker separation with NVIDIA Nemotron 3 Diarization (Sept 2026), run in
//! true streaming mode: audio is fed continuously and the model keeps its own
//! speaker memory (the Arrival-Order Speaker Cache, AOSC) for the whole call,
//! so a person keeps their number however long they stay silent. Up to 8
//! speakers, a probability per speaker every 10 ms.
//!
//! The network is one ONNX streaming step (`[speaker cache | FIFO | chunk]` in,
//! speaker probabilities and the chunk's embeddings out). Around it: the
//! log-mel front end and the cache/FIFO bookkeeping, ported from the Apache-2.0
//! `transformers` implementation (`Nemotron3DiarizationSpeakerCache`,
//! `NemotronAsrStreamingFeatureExtractor`).

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use realfft::{RealFftPlanner, RealToComplex};

pub const SAMPLE_RATE: usize = 16_000;
pub const N_MELS: usize = 128;
const N_FFT: usize = 512;
const WIN: usize = 400;
const HOP: usize = 160;
const PREEMPHASIS: f32 = 0.97;
const LOG_GUARD: f32 = 5.960_464_5e-8; // 2^-24
pub const NUM_SPEAKERS: usize = 8;
const EMB: usize = 512;
/// Mel frames per encoder frame (80 ms).
const SUB: usize = 8;

/// Streaming schedule and speaker-cache policy (the checkpoint's streaming config).
#[derive(Clone, Copy, Debug)]
pub struct Schedule {
    /// Encoder frames (80 ms) per step, and look-ahead frames fed again at the next step.
    pub chunk: usize,
    pub right_context: usize,
    pub fifo_len: usize,
    pub update_period: usize,
    pub cache_len: usize,
}

impl Schedule {
    /// Live calls: 4 s steps with 0.32 s look-ahead and a short FIFO (7x real
    /// time on 4 CPU cores, same accuracy as 2 s steps on the AMI benchmark).
    pub fn live() -> Self {
        Schedule { chunk: 50, right_context: 4, fifo_len: 40, update_period: 40, cache_len: 264 }
    }
}

impl Default for Schedule {
    fn default() -> Self {
        // 2 s steps with 0.32 s look-ahead: speakers known ~2.5 s after speech.
        Schedule { chunk: 25, right_context: 4, fifo_len: 264, update_period: 222, cache_len: 264 }
    }
}

const SIL_FRAMES_PER_SPK: usize = 1;
const PRED_SCORE_THRESHOLD: f32 = 0.25;
const LATEST_BOOST: f32 = 0.05;
const STRONG_BOOST_RATE: f32 = 0.75;
const WEAK_BOOST_RATE: f32 = 1.5;
const MIN_POS_SCORES_RATE: f32 = 0.5;

// ---------------------------------------------------------------- front end

/// librosa's Slaney mel filterbank (norm="slaney", htk=False), `[N_MELS][N_FFT/2+1]`.
pub fn mel_filterbank() -> Vec<f32> {
    let n_bins = N_FFT / 2 + 1;
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    let hz_to_mel = |f: f64| if f >= min_log_hz { min_log_mel + (f / min_log_hz).ln() / logstep } else { f / f_sp };
    let mel_to_hz = |m: f64| if m >= min_log_mel { min_log_hz * ((m - min_log_mel) * logstep).exp() } else { m * f_sp };
    let fmax = SAMPLE_RATE as f64 / 2.0;
    let (mmin, mmax) = (hz_to_mel(0.0), hz_to_mel(fmax));
    let mel_f: Vec<f64> = (0..N_MELS + 2).map(|i| mel_to_hz(mmin + (mmax - mmin) * i as f64 / (N_MELS + 1) as f64)).collect();
    let fft_f: Vec<f64> = (0..n_bins).map(|i| fmax * i as f64 / (n_bins - 1) as f64).collect();
    let mut w = vec![0f32; N_MELS * n_bins];
    for m in 0..N_MELS {
        let (lo, c, hi) = (mel_f[m], mel_f[m + 1], mel_f[m + 2]);
        let enorm = 2.0 / (hi - lo);
        for (k, &f) in fft_f.iter().enumerate() {
            let lower = (f - lo) / (c - lo);
            let upper = (hi - f) / (hi - c);
            w[m * n_bins + k] = (lower.min(upper).max(0.0) * enorm) as f32;
        }
    }
    w
}

/// Log-mel frames from a stream of 16 kHz audio, identical frame for frame to a
/// single `center=True` pass over the whole recording.
pub struct MelFrontend {
    prev_sample: Option<f32>,
    /// Pre-emphasised audio from absolute sample `base`.
    buf: Vec<f32>,
    base: usize,
    total: usize,
    next_frame: usize,
    window: Vec<f32>,
    fb: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
}

impl Default for MelFrontend {
    fn default() -> Self {
        // torch.hann_window(400, periodic=False), centred inside the 512-point frame.
        let mut window = vec![0f32; N_FFT];
        let off = (N_FFT - WIN) / 2;
        for n in 0..WIN {
            window[off + n] = (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / (WIN - 1) as f64).cos()) as f32;
        }
        Self {
            prev_sample: None,
            buf: Vec::new(),
            base: 0,
            total: 0,
            next_frame: 0,
            window,
            fb: mel_filterbank(),
            fft: RealFftPlanner::<f32>::new().plan_fft_forward(N_FFT),
        }
    }
}

impl MelFrontend {
    pub fn push(&mut self, pcm: &[f32]) -> Vec<[f32; N_MELS]> {
        for &x in pcm {
            let y = match self.prev_sample {
                Some(p) => x - PREEMPHASIS * p,
                None => x,
            };
            self.prev_sample = Some(x);
            self.buf.push(y);
        }
        self.total += pcm.len();
        let mut out = Vec::new();
        // Frame k covers samples [k*HOP - N_FFT/2, k*HOP + N_FFT/2).
        while self.next_frame * HOP + N_FFT / 2 <= self.total {
            out.push(self.frame(self.next_frame));
            self.next_frame += 1;
        }
        self.trim();
        out
    }

    /// The last frames of the recording (zero padding after the end).
    pub fn flush(&mut self) -> Vec<[f32; N_MELS]> {
        let mut out = Vec::new();
        let valid = self.total / HOP;
        while self.next_frame < valid {
            out.push(self.frame(self.next_frame));
            self.next_frame += 1;
        }
        out
    }

    fn sample(&self, abs: isize) -> f32 {
        if abs < self.base as isize {
            return 0.0;
        }
        self.buf.get(abs as usize - self.base).copied().unwrap_or(0.0)
    }

    fn frame(&self, k: usize) -> [f32; N_MELS] {
        let start = (k * HOP) as isize - (N_FFT / 2) as isize;
        let mut input: Vec<f32> = (0..N_FFT).map(|i| self.sample(start + i as isize) * self.window[i]).collect();
        let mut spec = self.fft.make_output_vec();
        let _ = self.fft.process(&mut input, &mut spec);
        let n_bins = N_FFT / 2 + 1;
        let power: Vec<f32> = spec.iter().map(|c| c.re * c.re + c.im * c.im).collect();
        let mut mel = [0f32; N_MELS];
        for (m, out) in mel.iter_mut().enumerate() {
            let row = &self.fb[m * n_bins..(m + 1) * n_bins];
            let e: f32 = row.iter().zip(&power).map(|(w, p)| w * p).sum();
            *out = (e + LOG_GUARD).ln();
        }
        mel
    }

    /// Keep only the audio the next frames still need.
    fn trim(&mut self) {
        let need_from = (self.next_frame * HOP).saturating_sub(N_FFT / 2);
        if need_from > self.base + 4 * N_FFT {
            let drop = need_from - self.base;
            self.buf.drain(..drop);
            self.base += drop;
        }
    }
}

// ---------------------------------------------------------------- streaming

/// The model plus its streaming state for one call.
pub struct Streamer {
    session: Session,
    s: Schedule,
    silence: Vec<f32>,
    cache: Vec<f32>,
    cache_probs: Vec<f32>,
    n_cache: usize,
    compressed: bool,
    fifo: Vec<f32>,
    n_fifo: usize,
    /// Mel frames not yet consumed (the next chunk starts at index 0).
    mel: Vec<[f32; N_MELS]>,
    /// 10 ms frames reported so far.
    reported: usize,
}

/// One ONNX Runtime environment for the process.
fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let env = ort::init().with_name("apartee").build().map_err(|e| anyhow!("ONNX Runtime: {e}"))?;
    Ok(ENV.get_or_init(|| env))
}

/// Speaker separation and voiceprints are optional work: on a busy Mac the call
/// app (Zoom, Meet in the browser) and the transcription get the CPU first.
/// Utility is below what apps get by default, and above background work.
pub fn yield_to_call() {
    #[cfg(target_os = "macos")]
    {
        const QOS_CLASS_UTILITY: u32 = 0x11;
        extern "C" {
            fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
        }
        // SAFETY: only changes the calling thread's scheduling class.
        unsafe {
            pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
        }
    }
}

/// ONNX Runtime's worker threads, at the same lower priority as the thread
/// running the model (a new thread doesn't inherit it on macOS).
struct YieldingThreads;

impl ort::environment::ThreadManager for YieldingThreads {
    type Thread = std::thread::JoinHandle<()>;

    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<Self::Thread> {
        std::thread::Builder::new()
            .name("speakers-onnx".into())
            .spawn(move || {
                yield_to_call();
                work();
            })
            .map_err(|e| ort::Error::new(e.to_string()))
    }

    fn join(thread: Self::Thread) -> ort::Result<()> {
        let _ = thread.join();
        Ok(())
    }
}

/// Load the ONNX step graph (CPU; the cache keeps the per-step input around 550 frames).
/// Its threads sleep between steps instead of spinning on the CPU (a step comes
/// every half second or so: waking up costs microseconds) and yield to the call.
pub fn load_session(model: &Path, threads: usize) -> Result<Session> {
    Session::builder(environment()?)
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_op_spinning(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_thread_manager(YieldingThreads)
        .map_err(|e| anyhow!("{e}"))?
        .commit_from_file(model)
        .map_err(|e| anyhow!("load speaker model: {e}"))
}

/// The learned silence embedding stored in the model's metadata.
pub fn silence_embedding(session: &Session) -> Result<Vec<f32>> {
    use base64::Engine;
    let meta = session.metadata().map_err(|e| anyhow!("{e}"))?;
    let b64 = meta.custom("vernacula.diar.learnable_sil_emb_f32le_b64").ok_or_else(|| anyhow!("model has no silence embedding"))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).context("silence embedding")?;
    let v: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    if v.len() != EMB {
        bail!("silence embedding has {} values", v.len());
    }
    Ok(v)
}

impl Streamer {
    pub fn new(session: Session, silence: Vec<f32>, s: Schedule) -> Self {
        Self {
            session,
            s,
            silence,
            cache: Vec::new(),
            cache_probs: Vec::new(),
            n_cache: 0,
            compressed: false,
            fifo: Vec::new(),
            n_fifo: 0,
            mel: Vec::new(),
            reported: 0,
        }
    }

    /// Start a new call: forget the previous speakers.
    pub fn reset(&mut self) {
        self.cache.clear();
        self.cache_probs.clear();
        self.n_cache = 0;
        self.compressed = false;
        self.fifo.clear();
        self.n_fifo = 0;
        self.mel.clear();
        self.reported = 0;
    }

    /// Feed log-mel frames; returns speaker probabilities for the 10 ms frames now final.
    pub fn push(&mut self, frames: &[[f32; N_MELS]]) -> Result<Vec<[f32; NUM_SPEAKERS]>> {
        self.mel.extend_from_slice(frames);
        let step_mel = (self.s.chunk + self.s.right_context) * SUB;
        let mut out = Vec::new();
        while self.mel.len() >= step_mel {
            out.extend(self.step(step_mel, self.s.chunk, false)?);
        }
        Ok(out)
    }

    /// End of the call: score what is left.
    pub fn finish(&mut self) -> Result<Vec<[f32; NUM_SPEAKERS]>> {
        if self.mel.is_empty() {
            return Ok(Vec::new());
        }
        let n = self.mel.len();
        self.step(n, n.div_ceil(SUB), true)
    }

    fn step(&mut self, n_mel: usize, chunk_enc: usize, last: bool) -> Result<Vec<[f32; NUM_SPEAKERS]>> {
        // Chunk (with look-ahead), zero-padded to a multiple of 8 and no further.
        let padded = n_mel.div_ceil(SUB) * SUB;
        let mut chunk = Vec::with_capacity(padded * N_MELS);
        for f in &self.mel[..n_mel] {
            chunk.extend_from_slice(f);
        }
        chunk.resize(padded * N_MELS, 0.0);
        let cache = if self.n_cache > 0 { self.cache[..self.n_cache * EMB].to_vec() } else { Vec::new() };
        let fifo = if self.n_fifo > 0 { self.fifo[..self.n_fifo * EMB].to_vec() } else { Vec::new() };

        let t = |shape: Vec<i64>, data: Vec<f32>| Tensor::from_array((shape, data)).map_err(|e| anyhow!("{e}"));
        let l = |v: usize| Tensor::from_array((vec![1i64], vec![v as i64])).map_err(|e| anyhow!("{e}"));
        let inputs = ort::inputs![
            "chunk" => t(vec![1, padded as i64, N_MELS as i64], chunk)?,
            "chunk_lengths" => l(n_mel)?,
            "spkcache" => t(vec![1, self.n_cache as i64, EMB as i64], cache)?,
            "spkcache_lengths" => l(self.n_cache)?,
            "fifo" => t(vec![1, self.n_fifo as i64, EMB as i64], fifo)?,
            "fifo_lengths" => l(self.n_fifo)?,
        ];
        let outputs = self.session.run(inputs).map_err(|e| anyhow!("speaker step: {e}"))?;
        let (_, preds) = outputs["spkcache_fifo_chunk_preds"].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let (_, embs) = outputs["chunk_pre_encode_embs"].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let (_, hr) = outputs["spkcache_fifo_chunk_preds_hr"].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let (preds, embs, hr) = (preds.to_vec(), embs.to_vec(), hr.to_vec());
        drop(outputs);

        // Report the chunk's 10 ms probabilities (not the cache, FIFO or look-ahead).
        let prefix = self.n_cache + self.n_fifo;
        let report = if last { n_mel } else { chunk_enc * SUB };
        let mut out = Vec::with_capacity(report);
        for i in 0..report {
            let row = (prefix * SUB + i) * NUM_SPEAKERS;
            let mut p = [0f32; NUM_SPEAKERS];
            if row + NUM_SPEAKERS <= hr.len() {
                p.copy_from_slice(&hr[row..row + NUM_SPEAKERS]);
            }
            out.push(p);
        }
        self.reported += report;

        self.update(&preds, &embs, chunk_enc);
        let consumed = if last { n_mel } else { chunk_enc * SUB };
        self.mel.drain(..consumed.min(self.mel.len()));
        Ok(out)
    }

    /// `Nemotron3DiarizationSpeakerCache.update`: push the chunk to the FIFO,
    /// moving its oldest frames to the speaker cache when it overflows.
    fn update(&mut self, preds: &[f32], embs: &[f32], chunk_enc: usize) {
        let (nc, nf) = (self.n_cache, self.n_fifo);
        let chunk_start = nc + nf;
        let chunk_enc = chunk_enc.min(embs.len() / EMB);
        let prob_row = |i: usize| -> &[f32] { &preds[i * NUM_SPEAKERS..(i + 1) * NUM_SPEAKERS] };

        let mut fifo_embeds: Vec<f32> = self.fifo[..nf * EMB].to_vec();
        fifo_embeds.extend_from_slice(&embs[..chunk_enc * EMB]);
        let n_fifo_all = nf + chunk_enc;
        let popped = if n_fifo_all <= self.s.fifo_len { 0 } else { self.s.update_period.max(n_fifo_all - self.s.fifo_len).min(n_fifo_all) };

        if popped > 0 {
            let mut fifo_probs: Vec<f32> = Vec::with_capacity(n_fifo_all * NUM_SPEAKERS);
            for i in nc..nc + nf {
                fifo_probs.extend_from_slice(prob_row(i));
            }
            for i in chunk_start..chunk_start + chunk_enc {
                fifo_probs.extend_from_slice(prob_row(i));
            }
            let mut cache_probs: Vec<f32> = if self.compressed {
                self.cache_probs[..nc * NUM_SPEAKERS].to_vec()
            } else {
                (0..nc).flat_map(|i| prob_row(i).to_vec()).collect()
            };
            let mut cache_embeds: Vec<f32> = self.cache[..nc * EMB].to_vec();
            cache_embeds.extend_from_slice(&fifo_embeds[..popped * EMB]);
            cache_probs.extend_from_slice(&fifo_probs[..popped * NUM_SPEAKERS]);
            fifo_embeds.drain(..popped * EMB);

            let n_new = nc + popped;
            if n_new > self.s.cache_len {
                let (e, p) = self.compress(&cache_embeds, &cache_probs, n_new);
                cache_embeds = e;
                cache_probs = p;
                self.compressed = true;
            }
            self.n_cache = cache_embeds.len() / EMB;
            self.cache = cache_embeds;
            self.cache_probs = cache_probs;
        }
        self.n_fifo = fifo_embeds.len() / EMB;
        self.fifo = fifo_embeds;
    }

    /// `_compress`: keep the `cache_len` most informative frames, grouped by
    /// speaker and in time order, with one learned-silence slot per speaker.
    fn compress(&self, embeds: &[f32], probs: &[f32], n: usize) -> (Vec<f32>, Vec<f32>) {
        let l = self.s.cache_len;
        let budget = (l / NUM_SPEAKERS) as f32 - SIL_FRAMES_PER_SPK as f32;
        let min_pos = (budget * MIN_POS_SCORES_RATE).floor() as usize;
        let n_strong = (budget * STRONG_BOOST_RATE).floor() as usize;
        let n_weak = (budget * WEAK_BOOST_RATE).floor() as usize;
        let ln_half = 0.5f32.ln();

        // scores[t][s]
        let mut scores = vec![f32::NEG_INFINITY; n * NUM_SPEAKERS];
        for t in 0..n {
            let p = &probs[t * NUM_SPEAKERS..(t + 1) * NUM_SPEAKERS];
            let log_c: Vec<f32> = p.iter().map(|&x| (1.0 - x).max(PRED_SCORE_THRESHOLD).ln()).collect();
            let sum_c: f32 = log_c.iter().sum();
            for s in 0..NUM_SPEAKERS {
                if p[s] > 0.5 {
                    scores[t * NUM_SPEAKERS + s] = p[s].max(PRED_SCORE_THRESHOLD).ln() - log_c[s] + sum_c - ln_half;
                }
            }
        }
        for s in 0..NUM_SPEAKERS {
            let positives = (0..n).filter(|&t| scores[t * NUM_SPEAKERS + s] > 0.0).count();
            if positives >= min_pos {
                for t in 0..n {
                    let v = &mut scores[t * NUM_SPEAKERS + s];
                    // speech (finite) but not positive: overlapped speech, excluded
                    if v.is_finite() && *v <= 0.0 {
                        *v = f32::NEG_INFINITY;
                    }
                }
            }
        }
        for t in l..n {
            for s in 0..NUM_SPEAKERS {
                scores[t * NUM_SPEAKERS + s] += LATEST_BOOST;
            }
        }
        let boost = |scores: &mut Vec<f32>, k: usize, b: f32| {
            for s in 0..NUM_SPEAKERS {
                let mut idx: Vec<usize> = (0..n).collect();
                idx.sort_by(|&a, &c| scores[c * NUM_SPEAKERS + s].total_cmp(&scores[a * NUM_SPEAKERS + s]).then(a.cmp(&c)));
                for &t in idx.iter().take(k.min(n)) {
                    scores[t * NUM_SPEAKERS + s] += b;
                }
            }
        };
        boost(&mut scores, n_strong, -2.0 * ln_half);
        boost(&mut scores, n_weak, -ln_half);

        // Flatten per speaker (n frames + silence slots), take the top `l`.
        let scored = n + SIL_FRAMES_PER_SPK;
        let mut flat: Vec<(f32, usize)> = Vec::with_capacity(scored * NUM_SPEAKERS);
        for s in 0..NUM_SPEAKERS {
            for t in 0..scored {
                let v = if t < n { scores[t * NUM_SPEAKERS + s] } else { f32::INFINITY };
                flat.push((v, s * scored + t));
            }
        }
        flat.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let sentinel = scored * NUM_SPEAKERS;
        let mut picked: Vec<usize> = flat.iter().take(l).map(|&(v, i)| if v == f32::NEG_INFINITY { sentinel } else { i }).collect();
        picked.sort_unstable();

        let mut out_e = Vec::with_capacity(l * EMB);
        let mut out_p = Vec::with_capacity(l * NUM_SPEAKERS);
        for idx in picked {
            let frame = if idx == sentinel { n } else { (idx % scored).min(n) };
            if frame == n {
                out_e.extend_from_slice(&self.silence);
                out_p.extend_from_slice(&[0.0; NUM_SPEAKERS]);
            } else {
                out_e.extend_from_slice(&embeds[frame * EMB..(frame + 1) * EMB]);
                out_p.extend_from_slice(&probs[frame * NUM_SPEAKERS..(frame + 1) * NUM_SPEAKERS]);
            }
        }
        (out_e, out_p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filterbank_matches_librosa() {
        // The reference exported by another ONNX packaging of this model (librosa, slaney).
        let Ok(path) = std::env::var("APARTEE_N3D_FILTERBANK") else { return };
        let bytes = std::fs::read(path).unwrap();
        let reference: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let ours = mel_filterbank();
        assert_eq!(ours.len(), reference.len());
        let max = ours.iter().zip(&reference).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(max < 1e-6, "max difference {max}");
    }

    #[test]
    fn streaming_frames_match_one_pass() {
        let pcm: Vec<f32> = (0..16_000 * 3).map(|i| ((i as f32) * 0.013).sin() * 0.3).collect();
        let mut one = MelFrontend::default();
        let mut a = one.push(&pcm);
        a.extend(one.flush());
        let mut streamed = MelFrontend::default();
        let mut b = Vec::new();
        for c in pcm.chunks(777) {
            b.extend(streamed.push(c));
        }
        b.extend(streamed.flush());
        assert_eq!(a.len(), 300, "floor(L / hop) frames");
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.iter().zip(y).all(|(p, q)| (p - q).abs() < 1e-5)));
    }
}

/// Speaker labels per 10 ms frame (0 = nobody, else slot + 1), from probabilities.
pub fn labels(probs: &[[f32; NUM_SPEAKERS]]) -> Vec<u8> {
    probs
        .iter()
        .map(|p| {
            let (i, v) = p.iter().enumerate().fold((0, 0f32), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
            if v >= 0.5 { i as u8 + 1 } else { 0 }
        })
        .collect()
}

/// Nemotron 3 on the AMI benchmark meeting, streamed like a live call:
///   APARTEE_N3D=<model.onnx> APARTEE_AMI=<dir> [APARTEE_AMI_ID=ES2004a] [APARTEE_N3D_CHUNK=25]
#[cfg(test)]
#[test]
#[ignore]
fn nemotron_benchmark() {
    use crate::speakers::bench::*;
    let model = std::path::PathBuf::from(std::env::var("APARTEE_N3D").unwrap());
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_AMI").unwrap());
    let id = std::env::var("APARTEE_AMI_ID").unwrap_or_else(|_| "ES2004a".into());
    let pcm = read_wav16(&dir.join(format!("{id}.wav")));
    let turns = read_rttm(&dir.join(format!("{id}.rttm")));
    let clean = clean_turns(&turns);
    let chunk: usize = std::env::var("APARTEE_N3D_CHUNK").ok().and_then(|c| c.parse().ok()).unwrap_or(25);
    let env = |k: &str, d: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let s = Schedule { chunk, fifo_len: env("APARTEE_N3D_FIFO", 264), update_period: env("APARTEE_N3D_PERIOD", 222), ..Schedule::default() };
    let session = load_session(&model, 4).unwrap();
    let silence = silence_embedding(&session).unwrap();
    let mut st = Streamer::new(session, silence, s);
    let mut fe = MelFrontend::default();
    let t = std::time::Instant::now();
    let mut probs = Vec::new();
    for c in pcm.chunks(1_600) {
        let mel = fe.push(c);
        probs.extend(st.push(&mel).unwrap());
    }
    let tail = fe.flush();
    probs.extend(st.push(&tail).unwrap());
    probs.extend(st.finish().unwrap());
    let secs = pcm.len() as f64 / 16_000.0;
    eprintln!("fifo {} period {} · chunk {:.2} s: {:.1} s of audio in {:.1?} ({:.1}x real time)", s.fifo_len, s.update_period, chunk as f64 * 0.08, secs, t.elapsed(), secs / t.elapsed().as_secs_f64());
    let lab = labels(&probs);
    let dominant = |a: u64, b: u64| -> Option<u8> {
        let (fa, fb) = ((a / 10) as usize, ((b / 10) as usize).min(lab.len()));
        if fb <= fa {
            return None;
        }
        let mut c = [0usize; NUM_SPEAKERS + 1];
        for &v in &lab[fa..fb] {
            c[v as usize] += 1;
        }
        let (v, n) = c.iter().enumerate().skip(1).max_by_key(|(_, n)| **n)?;
        (*n * 4 >= fb - fa).then_some(v as u8)
    };
    score(&format!("Nemotron 3 streaming {:.1}s", chunk as f64 * 0.08), &clean, |t| dominant(t.start_ms, t.end_ms));
}
