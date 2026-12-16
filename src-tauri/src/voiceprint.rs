//! Voiceprints: a speaker embedding (WeSpeaker CAM++, VoxCeleb, Apache-2.0)
//! turns a few seconds of someone's voice into a vector. The same person gives
//! close vectors across calls, so named people are recognised automatically
//! on later calls, and two different people (a man and a woman especially)
//! are never merged.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use ort::session::Session;
use ort::value::Tensor;
use realfft::{RealFftPlanner, RealToComplex};
use serde::{Deserialize, Serialize};

#[cfg_attr(not(test), allow(dead_code))]
pub const DIM: usize = 512;
const MELS: usize = 80;
const FRAME: usize = 400;
const SHIFT: usize = 160;
const NFFT: usize = 512;
/// Shortest clean speech worth a voiceprint.
pub const MIN_SAMPLES: usize = 16_000 * 2;
/// Most speech used per voiceprint (longer gives little).
pub const MAX_SAMPLES: usize = 16_000 * 12;

/// Kaldi log-mel filterbank (torchaudio.compliance.kaldi.fbank defaults: povey
/// window, DC removal, pre-emphasis 0.97, 20 Hz to Nyquist), mean-normalised.
pub struct Fbank {
    window: Vec<f32>,
    bins: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
}

impl Default for Fbank {
    fn default() -> Self {
        let window = (0..FRAME).map(|n| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / (FRAME - 1) as f64).cos()).powf(0.85) as f32).collect();
        let mel = |f: f64| 1127.0 * (1.0 + f / 700.0).ln();
        let (lo, hi) = (mel(20.0), mel(8_000.0));
        let delta = (hi - lo) / (MELS + 1) as f64;
        let half = NFFT / 2;
        let width = 16_000.0 / NFFT as f64;
        let mut bins = vec![0f32; MELS * half];
        for m in 0..MELS {
            let (l, c, r) = (lo + m as f64 * delta, lo + (m + 1) as f64 * delta, lo + (m + 2) as f64 * delta);
            for k in 0..half {
                let f = mel(width * k as f64);
                let w = ((f - l) / (c - l)).min((r - f) / (r - c)).max(0.0);
                bins[m * half + k] = w as f32;
            }
        }
        Self { window, bins, fft: RealFftPlanner::<f32>::new().plan_fft_forward(NFFT) }
    }
}

impl Fbank {
    /// `[frames][80]` for 16 kHz audio in [-1, 1].
    pub fn compute(&self, pcm: &[f32]) -> Vec<[f32; MELS]> {
        if pcm.len() < FRAME {
            return Vec::new();
        }
        let n = 1 + (pcm.len() - FRAME) / SHIFT;
        let half = NFFT / 2;
        let mut out = Vec::with_capacity(n);
        let mut spec = self.fft.make_output_vec();
        for i in 0..n {
            let mut x: Vec<f32> = pcm[i * SHIFT..i * SHIFT + FRAME].iter().map(|s| s * 32_768.0).collect();
            let mean = x.iter().sum::<f32>() / FRAME as f32;
            x.iter_mut().for_each(|v| *v -= mean);
            for j in (1..FRAME).rev() {
                x[j] -= 0.97 * x[j - 1];
            }
            x[0] -= 0.97 * x[0];
            let mut buf = vec![0f32; NFFT];
            for j in 0..FRAME {
                buf[j] = x[j] * self.window[j];
            }
            let _ = self.fft.process(&mut buf, &mut spec);
            let mut row = [0f32; MELS];
            for (m, r) in row.iter_mut().enumerate() {
                let w = &self.bins[m * half..(m + 1) * half];
                let e: f32 = (0..half).map(|k| w[k] * (spec[k].re * spec[k].re + spec[k].im * spec[k].im)).sum();
                *r = e.max(f32::EPSILON).ln();
            }
            out.push(row);
        }
        // Cepstral mean normalisation over the clip.
        let mut mean = [0f32; MELS];
        for r in &out {
            for (m, v) in r.iter().enumerate() {
                mean[m] += v;
            }
        }
        mean.iter_mut().for_each(|m| *m /= out.len() as f32);
        for r in out.iter_mut() {
            for (m, v) in r.iter_mut().enumerate() {
                *v -= mean[m];
            }
        }
        out
    }
}

pub struct Embedder {
    session: Session,
    fbank: Fbank,
    input: String,
}

impl Embedder {
    pub fn load(model: &Path) -> Result<Self> {
        let session = crate::nemotron::load_session(model, 2)?;
        let input = session.inputs().first().map(|i| i.name().to_string()).ok_or_else(|| anyhow!("voiceprint model has no input"))?;
        Ok(Self { session, fbank: Fbank::default(), input })
    }

    /// A unit-length voiceprint for clean speech of one person (16 kHz).
    pub fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>> {
        let feats = self.fbank.compute(&pcm[..pcm.len().min(MAX_SAMPLES)]);
        if feats.len() < 50 {
            return Err(anyhow!("too little speech for a voiceprint"));
        }
        let data: Vec<f32> = feats.iter().flat_map(|r| r.iter().copied()).collect();
        let t = Tensor::from_array((vec![1i64, feats.len() as i64, MELS as i64], data)).map_err(|e| anyhow!("{e}"))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => t]).map_err(|e| anyhow!("voiceprint: {e}"))?;
        let (_, v) = outputs[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        Ok(normalize(v.to_vec()))
    }
}

/// Keep the speech of a clip: drop 30 ms frames much quieter than its loud parts.
pub fn speech_only(pcm: &[f32]) -> Vec<f32> {
    const F: usize = 480;
    let rms: Vec<f32> = pcm.chunks(F).map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let loud = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
    let floor = (loud * 0.12).max(1e-4);
    pcm.chunks(F).zip(&rms).filter(|(_, &r)| r >= floor).flat_map(|(c, _)| c.iter().copied()).collect()
}

/// Decode an audio file (m4a, mp3, wav, flac, ogg) to 16 kHz mono.
pub fn decode_file(bytes: Vec<u8>, extension: &str) -> Result<Vec<f32>> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|_| anyhow!("this audio format is not supported (use m4a, mp3 or wav)"))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| anyhow!("no audio in this file"))?;
    let track_id = track.id;
    let rate = track.codec_params.sample_rate.ok_or_else(|| anyhow!("unknown sample rate"))?;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|e| anyhow!("{e}"))?;
    let mut mono = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else { continue };
        let channels = decoded.spec().channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        buf.copy_interleaved_ref(decoded);
        mono.extend(buf.samples().chunks(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
        if mono.len() > rate as usize * 120 {
            break;
        }
    }
    let mut rs = crate::audio::resample::Resampler16k::new(rate)?;
    rs.push(&mono)
}

pub fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
    v
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A known person's voice: kept per prospect (their people) or for the whole
/// app (your own team, recognised on every call).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Voice {
    pub name: String,
    pub side: Option<crate::speakers::Side>,
    /// None: your team, on every call. Some: one prospect's person.
    pub project_id: Option<String>,
    pub embedding: Vec<f32>,
    /// How many calls the voiceprint was averaged over.
    pub samples: u32,
    pub updated_at: u64,
}

/// Voiceprints saved in `voiceprints.json` (on this Mac only).
pub struct Gallery {
    path: PathBuf,
    pub voices: Vec<Voice>,
}

/// Cosine above which two voiceprints are the same person. On the AMI meeting
/// (2-12 s clips) the same person scored 0.48 or more, different people 0.42 at
/// most, a man and a woman 0.22 at most.
pub const SAME_PERSON: f32 = 0.50;
/// Below this, two voiceprints are clearly different people (a different
/// person's median is 0.10 on AMI; the same person was never under 0.48).
pub const TOO_DIFFERENT: f32 = 0.30;
/// And by how much the best match must beat the next person.
pub const MARGIN: f32 = 0.08;

impl Gallery {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("voiceprints.json");
        let voices: Vec<Voice> = crate::vault::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut g = Self { path, voices };
        // Prospects' voices saved by earlier versions are deleted: only your team's are kept.
        let before = g.voices.len();
        g.voices.retain(|v| v.project_id.is_none());
        if g.voices.len() < before {
            match g.save() {
                Ok(()) => log::info!("deleted {} saved prospect voiceprints", before - g.voices.len()),
                Err(e) => log::warn!("prospect voiceprints not deleted: {e:#}"),
            }
        }
        g
    }

    pub fn save(&self) -> Result<()> {
        crate::vault::write(&self.path, serde_json::to_vec(&self.voices)?)?;
        Ok(())
    }

    /// The known person this voiceprint belongs to: your team, or this prospect's people.
    pub fn recognise(&self, embedding: &[f32], project_id: &str) -> Option<&Voice> {
        let mut scored: Vec<(f32, &Voice)> = self
            .voices
            .iter()
            .filter(|v| v.project_id.is_none() || v.project_id.as_deref() == Some(project_id))
            .map(|v| (cosine(&v.embedding, embedding), v))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (best, voice) = *scored.first()?;
        let second = scored.iter().skip(1).find(|(_, v)| v.name != voice.name).map(|s| s.0).unwrap_or(-1.0);
        (best >= SAME_PERSON && best - second >= MARGIN).then_some(voice)
    }

    /// The saved voice for this name: your team's, or this prospect's person.
    pub fn named(&self, name: &str, project_id: Option<&str>) -> Option<&Voice> {
        let key = name.trim().to_lowercase();
        self.voices
            .iter()
            .filter(|v| v.name.trim().to_lowercase() == key)
            .find(|v| v.project_id.is_none() || (project_id.is_some() && v.project_id.as_deref() == project_id))
    }

    /// Your team's saved voices.
    pub fn team(&self) -> Vec<&Voice> {
        let mut t: Vec<&Voice> = self.voices.iter().filter(|v| v.project_id.is_none()).collect();
        t.sort_by_key(|v| v.name.to_lowercase());
        t
    }

    /// Save a teammate's voice from a dedicated recording (replaces their previous one).
    pub fn enrol(&mut self, name: &str, embedding: &[f32]) {
        let key = name.trim().to_lowercase();
        self.voices.retain(|v| !(v.project_id.is_none() && v.name.trim().to_lowercase() == key));
        self.voices.push(Voice {
            name: name.trim().to_string(),
            side: Some(crate::speakers::Side::Team),
            project_id: None,
            embedding: embedding.to_vec(),
            samples: 3,
            updated_at: crate::store::now_ms(),
        });
    }

    pub fn forget_team(&mut self, name: &str) {
        let key = name.trim().to_lowercase();
        self.voices.retain(|v| !(v.project_id.is_none() && v.name.trim().to_lowercase() == key));
    }

    /// Remember (or refine) a named person's voice. Team members are kept for every call.
    /// A voice clearly unlike the one saved under that name is not mixed in (returns false).
    /// Remember a voice named on a call, for the next calls. Only your team's: a
    /// prospect's voiceprint is never saved (biometric data of someone who didn't
    /// install Apartee), so `project_id` no longer scopes anything.
    pub fn remember(&mut self, name: &str, side: Option<crate::speakers::Side>, _project_id: &str, embedding: &[f32]) -> bool {
        if side != Some(crate::speakers::Side::Team) {
            return false;
        }
        let scope: Option<String> = None;
        let key = name.trim().to_lowercase();
        if let Some(v) = self.voices.iter_mut().find(|v| v.name.trim().to_lowercase() == key && v.project_id == scope) {
            if cosine(&v.embedding, embedding) < TOO_DIFFERENT {
                log::warn!("not updating the voiceprint of {name:?}: this voice sounds like someone else");
                return false;
            }
            let n = v.samples.min(9) as f32;
            v.embedding = normalize(v.embedding.iter().zip(embedding).map(|(a, b)| (a * n + b) / (n + 1.0)).collect());
            v.samples += 1;
            v.side = side;
            v.updated_at = crate::store::now_ms();
            true
        } else {
            self.voices.push(Voice {
                name: name.trim().to_string(),
                side,
                project_id: scope,
                embedding: embedding.to_vec(),
                samples: 1,
                updated_at: crate::store::now_ms(),
            });
            true
        }
    }

    pub fn forget_project(&mut self, project_id: &str) {
        self.voices.retain(|v| v.project_id.as_deref() != Some(project_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_recognises_with_a_margin() {
        let dir = std::env::temp_dir().join("apartee-voices-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = Gallery::load(&dir);
        let a = normalize((0..DIM).map(|i| if i % 2 == 0 { 1.0 } else { 0.1 }).collect());
        let b = normalize((0..DIM).map(|i| if i % 2 == 1 { 1.0 } else { 0.1 }).collect());
        g.remember("Marc", Some(crate::speakers::Side::Team), "p1", &a);
        assert!(!g.remember("Jane", Some(crate::speakers::Side::Client), "p1", &b), "a prospect's voice is never saved");
        assert!(!g.remember("Sam", None, "p1", &b), "nor a voice with no side");
        assert!(!g.remember("Marc", Some(crate::speakers::Side::Team), "p1", &b), "a different voice is not mixed into Marc's");
        assert_eq!(g.named("marc", None).map(|v| v.samples), Some(1));
        g.enrol("Lea", &b);
        assert_eq!(g.team().len(), 2);
        g.forget_team("Lea");
        assert_eq!(g.team().len(), 1);
        assert_eq!(g.recognise(&a, "p2").map(|v| v.name.as_str()), Some("Marc"), "team is known on every call");
        assert_eq!(g.recognise(&b, "p1"), None, "prospects are never recognised");
        g.save().unwrap();
        assert_eq!(Gallery::load(&dir).voices.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prospect_voices_saved_before_are_deleted_on_load() {
        let dir = std::env::temp_dir().join(format!("apartee-voices-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let e = normalize((0..DIM).map(|i| (i % 3) as f32).collect());
        let voice = |name: &str, project: Option<&str>| Voice { name: name.into(), side: None, project_id: project.map(String::from), embedding: e.clone(), samples: 1, updated_at: 0 };
        let old = Gallery { path: dir.join("voiceprints.json"), voices: vec![voice("Marc", None), voice("Jane", Some("p1"))] };
        old.save().unwrap();
        let g = Gallery::load(&dir);
        assert_eq!(g.voices.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), vec!["Marc"]);
        assert_eq!(Gallery::load(&dir).voices.len(), 1, "the file itself was rewritten");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fbank_shape() {
        let pcm: Vec<f32> = (0..16_000).map(|i| ((i as f32) * 0.05).sin() * 0.1).collect();
        let f = Fbank::default().compute(&pcm);
        assert_eq!(f.len(), 1 + (16_000 - 400) / 160);
    }
}

/// Same-person vs different-person similarity on the AMI meeting (calibrates SAME_PERSON):
///   APARTEE_CAMPP=<model.onnx> APARTEE_AMI=<dir> [APARTEE_AMI_ID=ES2004a]
#[cfg(test)]
#[test]
#[ignore]
fn voiceprint_calibration() {
    use crate::speakers::bench::*;
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_AMI").unwrap());
    let id = std::env::var("APARTEE_AMI_ID").unwrap_or_else(|_| "ES2004a".into());
    let pcm = read_wav16(&dir.join(format!("{id}.wav")));
    let turns = read_rttm(&dir.join(format!("{id}.rttm")));
    let clean: Vec<_> = clean_turns(&turns).into_iter().filter(|t| t.end_ms - t.start_ms >= 2_000).collect();
    let mut m = Embedder::load(Path::new(&std::env::var("APARTEE_CAMPP").unwrap())).unwrap();
    let t0 = std::time::Instant::now();
    let embs: Vec<(String, Vec<f32>)> = clean
        .iter()
        .map(|t| (t.who.clone(), m.embed(&pcm[(t.start_ms * 16) as usize..(t.end_ms * 16) as usize]).unwrap()))
        .collect();
    eprintln!("{} clips embedded in {:?}", embs.len(), t0.elapsed());
    let (mut same, mut diff, mut cross_gender) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..embs.len() {
        for j in i + 1..embs.len() {
            let c = cosine(&embs[i].1, &embs[j].1);
            if embs[i].0 == embs[j].0 {
                same.push(c)
            } else {
                diff.push(c);
                if embs[i].0.chars().next() != embs[j].0.chars().next() {
                    cross_gender.push(c);
                }
            }
        }
    }
    let stats = |v: &mut Vec<f32>| {
        v.sort_by(|a, b| a.total_cmp(b));
        if v.is_empty() {
            return "none".to_string();
        }
        format!("n={} min {:.2} p10 {:.2} median {:.2} p90 {:.2} max {:.2}", v.len(), v[0], v[v.len() / 10], v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1])
    };
    eprintln!("same person:        {}", stats(&mut same));
    eprintln!("different people:   {}", stats(&mut diff));
    eprintln!("man vs woman:       {}", stats(&mut cross_gender));
    let wrong_same = same.iter().filter(|&&c| c < SAME_PERSON).count();
    let wrong_diff = diff.iter().filter(|&&c| c >= SAME_PERSON).count();
    eprintln!("at {SAME_PERSON}: same person missed {wrong_same}/{}, different people merged {wrong_diff}/{}", same.len(), diff.len());
}

/// Enrol people from voice memos (m4a), then recognise them on the rest of the
/// meeting. People without a memo must stay unrecognised.
///   APARTEE_CAMPP=<model.onnx> APARTEE_AMI=<dir> APARTEE_ENROL=<dir of NAME.m4a>
#[cfg(test)]
#[test]
#[ignore]
fn enrolment_benchmark() {
    use crate::speakers::bench::*;
    let ami = std::path::PathBuf::from(std::env::var("APARTEE_AMI").unwrap());
    let memos = std::path::PathBuf::from(std::env::var("APARTEE_ENROL").unwrap());
    let mut m = Embedder::load(Path::new(&std::env::var("APARTEE_CAMPP").unwrap())).unwrap();
    let dir = std::env::temp_dir().join("apartee-enrol-bench");
    let _ = std::fs::create_dir_all(&dir);
    let mut g = Gallery::load(&dir);
    g.voices.clear();
    for e in std::fs::read_dir(&memos).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("m4a") {
            continue;
        }
        let pcm = decode_file(std::fs::read(&p).unwrap(), "m4a").unwrap();
        let speech = speech_only(&pcm);
        if speech.len() < MIN_SAMPLES * 2 {
            eprintln!("{}: too little speech ({:.1} s), not enrolled", p.display(), speech.len() as f64 / 16_000.0);
            continue;
        }
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        g.enrol(&name, &m.embed(&speech).unwrap());
        eprintln!("enrolled {name} from {:.1} s of speech", speech.len() as f64 / 16_000.0);
    }
    let pcm = read_wav16(&ami.join("ES2004a.wav"));
    let turns = read_rttm(&ami.join("ES2004a.rttm"));
    let (mut right, mut wrong, mut none, mut stranger_named) = (0, 0, 0, 0);
    for t in clean_turns(&turns).into_iter().filter(|t| t.start_ms > 300_000 && t.end_ms - t.start_ms >= 2_000) {
        let emb = m.embed(&pcm[(t.start_ms * 16) as usize..(t.end_ms * 16) as usize]).unwrap();
        let got = g.recognise(&emb, "any").map(|v| v.name.clone());
        let enrolled = g.voices.iter().any(|v| v.name == t.who);
        match (got, enrolled) {
            (Some(n), true) if n == t.who => right += 1,
            (Some(_), true) => wrong += 1,
            (None, true) => none += 1,
            (Some(_), false) => stranger_named += 1,
            (None, false) => {}
        }
    }
    eprintln!("enrolled people: {right} recognised, {wrong} confused, {none} missed · not enrolled but named: {stranger_named}");
}
