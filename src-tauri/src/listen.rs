//! A listening session: capture Me (mic) and Client (system audio) separately,
//! transcribe each live with its own Nemotron stream, cut the words into lines
//! at pauses and hand every line (and live drafts of Client lines) to a callback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde::Serialize;

use crate::asr::{self, LineCutter, Piece};
use crate::audio::mic::MicCapture;
use crate::audio::resample::Resampler16k;
use crate::audio::{AudioChunk, Speaker};
use crate::echo::EchoFilter;
use crate::echo_gate::{self, EnvelopeTrack};
use crate::speakers::{self, SharedDiarizer, SharedTimeline, SpeakerTimeline, VoiceLabeler};
use transcribe_cpp::{Model, Stream};

use crate::vad::{SileroVad, VoiceClock};

/// One transcribed line, sent to the UI.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct TranscriptLine {
    pub id: u64,
    pub speaker: Speaker,
    pub text: String,
    /// Position in the call, ms since listening started.
    pub start_ms: u64,
    pub end_ms: u64,
    /// Time from the end of speech to the text being ready.
    pub latency_ms: u64,
    /// A live draft of a sentence still being spoken. The final line later
    /// replaces it (same `id`).
    pub partial: bool,
    /// Which voice on the call audio said it (1, 2, 3…), when speakers are separated.
    #[serde(default)]
    pub voice: Option<u8>,
    /// Shown before its speaker is known; an update with `voice_update` follows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice_pending: bool,
    /// This emission updates an already shown line with its speaker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice_update: bool,
    /// The speaker was changed by the context check (what was said, not the audio).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice_fixed: bool,
    /// Voices heard during the line and their share of it, strongest first
    /// (for the context check). Never sent or saved.
    #[serde(skip)]
    pub voice_shares: Vec<(u8, f32)>,
}

/// The speech model, loaded twice: one live stream per copy, one copy per side.
#[derive(Clone)]
pub struct SpeechModels {
    pub client: Model,
    pub me: Model,
}

pub type Asr = Arc<Mutex<Option<SpeechModels>>>;

/// Periodic report on one audio stream, so the UI can spot a permission
/// problem (a denied microphone delivers exact digital silence) or missing call audio.
#[derive(Debug, Clone, Serialize)]
pub struct AudioHealth {
    pub speaker: Speaker,
    /// Any non-zero sample since the stream started.
    pub has_signal: bool,
    /// Time since the last audible sound, ms.
    pub silent_ms: u64,
    /// Microphone in use (Me stream only; it can change mid-call).
    pub device: Option<String>,
    /// Loudness since the last report, 0 to 1 (a log scale), for the level bars (card 4.1).
    #[serde(default)]
    pub level: f32,
    /// The Mac fell behind on this side recently and audio was skipped ("Your Mac is busy").
    #[serde(default)]
    pub busy: bool,
}

/// RMS to a 0–1 level bar: about -55 dB is empty, -10 dB is full.
pub fn level_of(rms: f32) -> f32 {
    ((20.0 * rms.max(1e-9).log10() + 55.0) / 45.0).clamp(0.0, 1.0)
}

pub type HealthFn = Arc<dyn Fn(AudioHealth) + Send + Sync>;

/// Often enough for live level bars (card 4.1).
const HEALTH_EVERY: Duration = Duration::from_millis(200);
const AUDIBLE_RMS: f32 = 0.003;

/// Shared by the capture threads of one session.
#[derive(Clone)]
struct StreamCtx {
    paused: Arc<AtomicBool>,
    health: HealthFn,
    mic_name: Option<Arc<Mutex<String>>>,
    /// Client stream only: 16 kHz audio for speaker separation.
    diarize_feed: Option<Sender<speakers::Feed>>,
    /// Speaker separation gets the call audio (false on a 1-on-1 call until it's turned on:
    /// the audio is held back and counted, then passed on as one gap).
    separating: Arc<AtomicBool>,
}

/// Further behind than this, a side's transcription drops the audio waiting for
/// it and carries on from now. Without a limit, a Mac that can't keep up (a
/// long call next to Zoom on 16 GB) piles up audio until macOS swaps and the
/// whole machine freezes; help 15 s late is too late to be useful anyway.
const MAX_BEHIND: Duration = Duration::from_secs(15);
/// When dropping, audio younger than this is kept.
const KEEP_FRESH: Duration = Duration::from_secs(2);
/// How long "Your Mac is busy" stays up after audio was skipped.
const BUSY_SHOWN: Duration = Duration::from_secs(20);

/// The next chunk to transcribe, and how many 16 kHz samples were dropped
/// before it (when the stream fell more than `MAX_BEHIND` behind). None when capture stopped.
fn next_chunk(audio: &Receiver<AudioChunk>, speaker: Speaker) -> Option<(AudioChunk, u64)> {
    let chunk = audio.recv().ok()?;
    let behind = chunk.captured.elapsed();
    if behind <= MAX_BEHIND {
        return Some((chunk, 0));
    }
    // Drop until the audio is fresh again (what is queued first, then what arrives).
    let mut dropped = 0;
    let mut next = chunk;
    while next.captured.elapsed() > KEEP_FRESH {
        dropped += next.samples_16k();
        next = audio.recv().ok()?;
    }
    crate::perf::skipped(behind, dropped);
    log::warn!(
        "{speaker:?} transcription fell {:.0} s behind: skipped {:.1} s of audio",
        behind.as_secs_f32(),
        dropped as f32 / 16_000.0
    );
    Some((next, dropped))
}

/// Recent audio kept per side, for the echo check of a finished Me line.
const RING_SAMPLES: usize = 16_000 * 40;

pub struct ListenSession {
    /// The microphone while it is on (Call mode, or after joining from Listen mode).
    mic: Option<MicCapture>,
    mic_thread: Option<JoinHandle<()>>,
    /// Kept open for the whole session so the mic can be turned on mid-recording.
    me_lines: Option<Sender<TranscriptLine>>,
    me_ctx: StreamCtx,
    mic_name: Arc<Mutex<String>>,
    envelope: Arc<Mutex<EnvelopeTrack>>,
    me_model: Model,
    language: String,
    vad_model: std::path::PathBuf,
    paused: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    system: Option<crate::audio::system_tap::SystemCapture>,
    threads: Vec<JoinHandle<()>>,
    /// Who spoke when on the call audio, when speakers are separated.
    timeline: Option<SharedTimeline>,
    /// Each voice's voiceprint so far.
    voiceprints: speakers::SharedVoiceprints,
    /// Shared with the Client stream: speaker separation gets the call audio.
    separating: Arc<AtomicBool>,
}

pub struct ListenConfig {
    /// False in listen-only mode: the microphone starts off (it can be turned on later).
    pub use_mic: bool,
    pub mic_device: Option<String>,
    pub language: String,
    pub vad_model: std::path::PathBuf,
    /// Separate the voices on the call audio (the model must be loaded).
    pub diarizer: Option<SharedDiarizer>,
    /// False for a 1-on-1 call: you on the microphone, one person on the call audio, so the
    /// channel already says who spoke. Separation can still be turned on during the call.
    pub separate_now: bool,
    /// A voice's voiceprint was (re)computed.
    pub on_voiceprint: Option<speakers::VoiceprintFn>,
    /// A voice turned out to be the same person as another (from, to).
    pub on_same_voice: Option<speakers::SameVoiceFn>,
}

impl ListenSession {
    pub fn start<F>(cfg: ListenConfig, asr: Asr, on_line: F, on_health: HealthFn) -> Result<Self>
    where
        F: Fn(TranscriptLine) + Send + 'static,
    {
        let models = asr
            .lock()
            .ok()
            .and_then(|a| a.clone())
            .ok_or_else(|| anyhow!("speech recognition is still loading"))?;
        let paused = Arc::new(AtomicBool::new(false));
        let mic_name = Arc::new(Mutex::new(String::new()));
        let separating = Arc::new(AtomicBool::new(cfg.separate_now));
        let ctx = StreamCtx { paused: paused.clone(), health: on_health, mic_name: None, diarize_feed: None, separating: separating.clone() };
        let (lines_tx, lines_rx) = mpsc::channel::<TranscriptLine>();
        // System audio envelope, written by the Client stream, read by the Me stream's echo gate.
        let envelope: Arc<Mutex<EnvelopeTrack>> = Arc::new(Mutex::new(EnvelopeTrack::default()));
        let mut threads = Vec::new();

        let voiceprints: speakers::SharedVoiceprints = Arc::new(Mutex::new(HashMap::new()));
        // Speaker separation on the call audio.
        // Started even if the model is still loading: the worker waits for it (audit A.5 made
        // it load on demand; it used to be loaded at launch).
        let (timeline, diarize_feed) = match &cfg.diarizer {
            Some(d) => {
                let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
                // A 1-on-1 call: no separation (nor its model) until it's turned on.
                timeline.lock().unwrap_or_else(|p| p.into_inner()).off = !cfg.separate_now;
                let (tx, rx) = mpsc::channel::<speakers::Feed>();
                let on_vp = cfg.on_voiceprint.clone().unwrap_or_else(|| Arc::new(|_| {}));
                let on_same = cfg.on_same_voice.clone().unwrap_or_else(|| Arc::new(|_, _| {}));
                threads.push(speakers::spawn(d.clone(), timeline.clone(), voiceprints.clone(), on_vp, on_same, rx)?);
                (Some(timeline), Some(tx))
            }
            _ => (None, None),
        };

        let me_ctx = StreamCtx { mic_name: Some(mic_name.clone()), ..ctx.clone() };
        let mut session = Self {
            mic: None,
            mic_thread: None,
            me_lines: Some(lines_tx.clone()),
            me_ctx,
            mic_name,
            envelope: envelope.clone(),
            me_model: models.me.clone(),
            language: cfg.language.clone(),
            vad_model: cfg.vad_model.clone(),
            paused,
            #[cfg(target_os = "macos")]
            system: None,
            threads: Vec::new(),
            timeline: timeline.clone(),
            voiceprints: voiceprints.clone(),
            separating,
        };

        // Me: microphone (Call mode starts with it on)
        if cfg.use_mic {
            session.join_mic(cfg.mic_device.clone())?;
        }

        // Client: system audio
        #[cfg(target_os = "macos")]
        {
            let (sys_tx, sys_rx) = mpsc::channel::<AudioChunk>();
            let client_ctx = StreamCtx { diarize_feed, ..ctx.clone() };
            threads.push(spawn_stream(
                Speaker::Client,
                sys_rx,
                models.client.clone(),
                cfg.language.clone(),
                &cfg.vad_model,
                lines_tx,
                true,
                envelope,
                client_ctx,
            )?);
            match crate::audio::system_tap::SystemCapture::start(sys_tx) {
                Ok(s) => session.system = Some(s),
                Err(e) => {
                    session.leave_mic();
                    return Err(e.context("system audio capture"));
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            drop(lines_tx);
            drop(diarize_feed);
        }

        let labeler = timeline.map(VoiceLabeler::new);
        threads.push(
            std::thread::Builder::new()
                .name("lines".into())
                .spawn(move || line_worker(lines_rx, labeler, on_line))?,
        );
        session.threads = threads;
        Ok(session)
    }

    /// Turn the microphone on (joining the conversation from Listen mode).
    pub fn join_mic(&mut self, device: Option<String>) -> Result<()> {
        if self.mic.is_some() {
            return Ok(());
        }
        let lines = self.me_lines.clone().ok_or_else(|| anyhow!("recording is stopping"))?;
        let (mic_tx, mic_rx) = mpsc::channel::<AudioChunk>();
        // No drafts for Me: Me lines are held by the echo filter anyway.
        let thread = spawn_stream(
            Speaker::Me,
            mic_rx,
            self.me_model.clone(),
            self.language.clone(),
            &self.vad_model,
            lines,
            false,
            self.envelope.clone(),
            self.me_ctx.clone(),
        )?;
        match MicCapture::start(device, mic_tx, self.mic_name.clone()) {
            Ok(m) => {
                self.mic = Some(m);
                self.mic_thread = Some(thread);
                Ok(())
            }
            Err(e) => {
                let _ = thread.join();
                Err(e)
            }
        }
    }

    /// Turn the microphone off again (back to listening). The last sentence is kept.
    pub fn leave_mic(&mut self) {
        let (mic, thread) = self.take_mic();
        stop_mic(mic, thread);
    }

    /// Take the microphone out of the session without stopping it, so the caller can
    /// stop it after letting go of the session lock (audit A.4: stopping waits for the
    /// last sentence, and the mic thread's health updates need that lock).
    pub fn take_mic(&mut self) -> (Option<MicCapture>, Option<std::thread::JoinHandle<()>>) {
        (self.mic.take(), self.mic_thread.take())
    }

    pub fn mic_on(&self) -> bool {
        self.mic.is_some()
    }

    /// Every voice's voiceprint so far.
    pub fn all_voiceprints(&self) -> HashMap<u8, Vec<f32>> {
        self.voiceprints.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// A voice's voiceprint in this call, once enough clean speech was heard.
    pub fn voiceprint(&self, voice: u8) -> Option<Vec<f32>> {
        self.voiceprints.lock().ok()?.get(&voice).cloned()
    }

    /// Two voices are the same person: later lines of `from` are labelled `to`.
    pub fn merge_voices(&self, from: u8, to: u8) {
        if let Some(t) = &self.timeline {
            if let Ok(mut t) = t.lock() {
                t.merge(from, to);
            }
        }
    }

    pub fn separates_speakers(&self) -> bool {
        self.timeline.as_ref().is_some_and(|t| !t.lock().unwrap_or_else(|p| p.into_inner()).off)
    }

    /// A 1-on-1 call whose voices could still be separated (turned on with `separate_now`).
    pub fn separation_held(&self) -> bool {
        self.timeline.as_ref().is_some_and(|t| t.lock().unwrap_or_else(|p| p.into_inner()).off)
    }

    /// Someone else joined the 1-on-1 call: voices are separated from now on (what came before
    /// stays as it was). True when it was off.
    pub fn separate_now(&self) -> bool {
        let Some(t) = &self.timeline else { return false };
        let mut t = t.lock().unwrap_or_else(|p| p.into_inner());
        if !t.off {
            return false;
        }
        t.off = false;
        self.separating.store(true, Ordering::Release);
        true
    }

    /// Pause or resume: while paused, audio is discarded (nothing is transcribed).
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    /// Stop capture, transcribe what is left, and wait for the workers.
    pub fn stop(mut self) {
        // Speaker separation finishes now rather than after its backlog (speakers::finish_backlog).
        if let Some(t) = &self.timeline {
            t.lock().unwrap_or_else(|p| p.into_inner()).finishing = true;
        }
        stage("stopping the microphone");
        self.leave_mic();
        // Closing the Me line channel lets the line worker finish.
        self.me_lines.take();
        #[cfg(target_os = "macos")]
        if let Some(s) = self.system.take() {
            stage("stopping the call audio");
            s.stop();
        }
        // Which worker held the Stop, in the log when it's slow (the stop line in lib.rs).
        let mut slow = Vec::new();
        for t in self.threads.drain(..) {
            let started = std::time::Instant::now();
            let name = t.thread().name().unwrap_or("worker").to_string();
            stage(&format!("waiting for {name}"));
            let _ = t.join();
            let ms = started.elapsed().as_millis();
            if ms >= 200 {
                slow.push(format!("{name} {ms} ms"));
            }
        }
        if !slow.is_empty() {
            log::info!("stop: waited for {}", slow.join(", "));
        }
        stage("done");
    }
}

/// What one capture chunk turned into.
enum Prep {
    Audio(Vec<f32>),
    /// The pause button was just pressed.
    Paused,
    Skip,
}

/// Per-side audio front end: pause, health reports, resampling, call-audio taps.
struct Front {
    speaker: Speaker,
    ctx: StreamCtx,
    envelope: Arc<Mutex<EnvelopeTrack>>,
    resampler: Option<Resampler16k>,
    has_signal: bool,
    last_sound: Instant,
    last_health: Instant,
    /// Loudest chunk since the last report.
    peak_rms: f32,
    was_paused: bool,
    /// Reported as busy until then (audio was skipped).
    busy_until: Option<Instant>,
    /// Call audio not sent to speaker separation (a 1-on-1 call), in 16 kHz samples.
    held: u64,
}

impl Front {
    fn new(speaker: Speaker, envelope: Arc<Mutex<EnvelopeTrack>>, ctx: StreamCtx) -> Self {
        Self {
            speaker,
            ctx,
            envelope,
            resampler: None,
            has_signal: false,
            last_sound: Instant::now(),
            last_health: Instant::now(),
            peak_rms: 0.0,
            was_paused: false,
            busy_until: None,
            held: 0,
        }
    }

    fn prep(&mut self, chunk: AudioChunk) -> Prep {
        let speaker = self.speaker;
        if self.ctx.paused.load(Ordering::Acquire) {
            // Audio is dropped until resumed.
            self.last_sound = Instant::now();
            let first = !self.was_paused;
            self.was_paused = true;
            return if first { Prep::Paused } else { Prep::Skip };
        }
        self.was_paused = false;
        if !self.has_signal && chunk.samples.iter().any(|s| *s != 0.0) {
            self.has_signal = true;
        }
        let rms = (chunk.samples.iter().map(|s| s * s).sum::<f32>() / chunk.samples.len().max(1) as f32).sqrt();
        if rms > AUDIBLE_RMS {
            self.last_sound = Instant::now();
        }
        self.peak_rms = self.peak_rms.max(rms);
        if self.last_health.elapsed() >= HEALTH_EVERY {
            self.last_health = Instant::now();
            (self.ctx.health)(AudioHealth {
                speaker,
                has_signal: self.has_signal,
                silent_ms: self.last_sound.elapsed().as_millis() as u64,
                device: self.ctx.mic_name.as_ref().and_then(|m| m.lock().ok().map(|n| n.clone())),
                level: level_of(self.peak_rms),
                busy: self.busy_until.is_some_and(|t| Instant::now() < t),
            });
            self.peak_rms = 0.0;
        }
        if self.resampler.as_ref().map(|r| r.input_rate()) != Some(chunk.sample_rate) {
            match Resampler16k::new(chunk.sample_rate) {
                Ok(r) => self.resampler = Some(r),
                Err(e) => {
                    log::error!("{speaker:?}: {e}");
                    return Prep::Skip;
                }
            }
        }
        let pcm = match self.resampler.as_mut().unwrap().push(&chunk.samples) {
            Ok(p) => p,
            Err(e) => {
                log::error!("{speaker:?}: {e}");
                return Prep::Skip;
            }
        };
        if speaker == Speaker::Client {
            if let Ok(mut t) = self.envelope.lock() {
                t.push(&pcm);
            }
            if let Some(feed) = &self.ctx.diarize_feed {
                if self.ctx.separating.load(Ordering::Acquire) {
                    // Turned on mid-call: what was held back first, as a gap (the clock stays right).
                    if self.held > 0 {
                        let _ = feed.send(speakers::Feed::Gap(std::mem::take(&mut self.held)));
                    }
                    let _ = feed.send(speakers::Feed::Audio(pcm.clone(), Some(chunk.captured)));
                } else {
                    self.held += pcm.len() as u64;
                }
            }
        }
        if pcm.is_empty() {
            Prep::Skip
        } else {
            Prep::Audio(pcm)
        }
    }

    /// `samples` (16 kHz) were dropped because the Mac fell behind: the call
    /// audio's other users skip them too, so every clock stays on the call's
    /// time. False while paused (paused audio doesn't count).
    fn skip(&mut self, samples: u64) -> bool {
        if self.ctx.paused.load(Ordering::Acquire) {
            return false;
        }
        self.busy_until = Some(Instant::now() + BUSY_SHOWN);
        if self.speaker == Speaker::Client {
            if let Ok(mut t) = self.envelope.lock() {
                t.skip(samples);
            }
            if let Some(feed) = &self.ctx.diarize_feed {
                if self.ctx.separating.load(Ordering::Acquire) {
                    let _ = feed.send(speakers::Feed::Gap(samples + std::mem::take(&mut self.held)));
                } else {
                    self.held += samples;
                }
            }
        }
        true
    }
}

/// Turns one side's live transcription into lines.
struct Lines {
    speaker: Speaker,
    drafts: bool,
    out: Sender<TranscriptLine>,
    envelope: Arc<Mutex<EnvelopeTrack>>,
    cutter: LineCutter,
    /// 16 kHz samples fed since this side started.
    fed: u64,
    /// When the current stream began, ms.
    offset_ms: u64,
    ring: std::collections::VecDeque<f32>,
    broken: bool,
    /// Confirms pauses; without it, word timing alone ends lines.
    voice: Option<VoiceClock>,
}

impl Lines {
    fn new(speaker: Speaker, drafts: bool, out: Sender<TranscriptLine>, envelope: Arc<Mutex<EnvelopeTrack>>, voice: Option<VoiceClock>) -> Self {
        Self {
            speaker,
            drafts,
            out,
            envelope,
            cutter: LineCutter::new(next_line_id),
            fed: 0,
            offset_ms: 0,
            ring: std::collections::VecDeque::with_capacity(RING_SAMPLES),
            broken: false,
            voice,
        }
    }

    fn now_ms(&self) -> u64 {
        self.fed * 1000 / 16_000
    }

    fn stream_started(&mut self) {
        self.offset_ms = self.now_ms();
        self.broken = false;
        self.cutter.stream_restarted();
    }

    fn feed(&mut self, stream: &mut Stream<'_>, pcm: &[f32]) {
        self.ring.extend(pcm.iter().copied());
        let over = self.ring.len().saturating_sub(RING_SAMPLES);
        self.ring.drain(..over);
        self.fed += pcm.len() as u64;
        if let Some(v) = self.voice.as_mut() {
            v.push(pcm);
        }
        let toks = match stream.feed(pcm) {
            Ok(u) if u.result_changed || u.committed_changed || u.tentative_changed => Some(asr::tokens(stream, self.offset_ms)),
            Ok(_) => None,
            Err(e) => {
                log::error!("{:?} transcription: {e}", self.speaker);
                self.broken = true;
                None
            }
        };
        let mut pieces = self.cutter.update(toks.as_deref(), self.now_ms());
        pieces.extend(self.cutter.long_pause(self.quiet_ms()));
        self.send(pieces);
    }

    /// Time since voice was last heard (from word timing without the voice detector).
    fn quiet_ms(&self) -> u64 {
        match &self.voice {
            Some(v) => v.quiet_ms(),
            None => self.now_ms().saturating_sub(self.cutter.last_word_end().unwrap_or(0)),
        }
    }

    /// End the stream: decode what it still holds (a sentence's final "?" or
    /// "." only comes out now). At a pause the line closes if it ends a
    /// sentence, else it carries over to the next stream; otherwise it closes.
    fn finish(&mut self, stream: &mut Stream<'_>, at_pause: bool) {
        let before = self.cutter.line_start();
        if !self.broken {
            if let Err(e) = stream.finalize() {
                log::error!("{:?} transcription: {e}", self.speaker);
            }
        }
        let toks = asr::tokens(stream, self.offset_ms);
        let mut pieces = self.cutter.update(Some(&toks), self.now_ms());
        if at_pause {
            pieces.extend(self.cutter.after_pause_flush(before, self.quiet_ms()));
        } else {
            pieces.extend(self.cutter.flush());
        }
        self.send(pieces);
    }

    /// Skip dropped audio: the clock moves on, the gap counts as quiet.
    fn skip(&mut self, samples: u64) {
        self.ring.clear();
        self.fed += samples;
        if let Some(v) = self.voice.as_mut() {
            v.skip(samples);
        }
    }

    /// A pause in the line in progress (or the stream failed): flush and restart.
    fn wants_restart(&self) -> bool {
        self.broken || self.cutter.flush_due(self.now_ms(), self.quiet_ms())
    }

    /// The fed audio between two times, as far as the ring still holds it.
    fn audio(&self, start_ms: u64, end_ms: u64) -> Vec<f32> {
        let ring_start = self.fed - self.ring.len() as u64;
        let a = (start_ms * 16).max(ring_start).min(self.fed);
        let b = (end_ms * 16).max(a).min(self.fed);
        self.ring.range((a - ring_start) as usize..(b - ring_start) as usize).copied().collect()
    }

    fn send(&mut self, pieces: Vec<Piece>) {
        let now = self.now_ms();
        for p in pieces {
            if p.text.is_empty() || (p.partial && !self.drafts) {
                continue;
            }
            // Mic lines that are only the call echoing back are dropped.
            // With headphones the microphone can't re-hear the call (audio::devices).
            if self.speaker == Speaker::Me && !p.partial && !crate::audio::devices::headphones() {
                let pcm = self.audio(p.start_ms, p.end_ms);
                let echo = self.envelope.lock().map(|t| echo_gate::is_echo(&t, &pcm, p.start_ms, p.end_ms)).unwrap_or(false);
                if echo {
                    continue;
                }
            }
            let _ = self.out.send(TranscriptLine {
                id: p.id,
                speaker: self.speaker,
                text: p.text,
                start_ms: p.start_ms,
                end_ms: p.end_ms,
                latency_ms: now.saturating_sub(p.end_ms),
                partial: p.partial,
                voice: None,
                voice_pending: false,
                voice_update: false,
                voice_fixed: false,
                voice_shares: Vec::new(),
            });
        }
    }
}

/// Live transcription for one speaker. Exits (after the last line) when capture stops.
#[allow(clippy::too_many_arguments)]
fn spawn_stream(
    speaker: Speaker,
    audio: Receiver<AudioChunk>,
    model: Model,
    language: String,
    vad_model: &std::path::Path,
    out: Sender<TranscriptLine>,
    drafts: bool,
    envelope: Arc<Mutex<EnvelopeTrack>>,
    ctx: StreamCtx,
) -> Result<JoinHandle<()>> {
    let mut session = model.session().map_err(|e| anyhow!("speech session: {e}"))?;
    let voice = match SileroVad::load(vad_model) {
        Ok(v) => Some(VoiceClock::new(v)),
        Err(e) => {
            log::error!("{speaker:?}: {e:#}; pauses from word timing only");
            None
        }
    };
    let name = format!("asr-{speaker:?}").to_lowercase();
    Ok(std::thread::Builder::new().name(name).spawn(move || {
        let mut front = Front::new(speaker, envelope.clone(), ctx);
        let mut lines = Lines::new(speaker, drafts, out, envelope, voice);
        let mut begin_failed = false;
        // A chunk received after a gap, for the next stream.
        let mut held: Option<AudioChunk> = None;
        'stream: loop {
            // Wait for audio (none arrives while paused), then start a stream.
            let first = loop {
                let chunk = match held.take() {
                    Some(c) => c,
                    None => {
                        let Some((chunk, dropped)) = next_chunk(&audio, speaker) else { break 'stream };
                        if dropped > 0 && front.skip(dropped) {
                            lines.skip(dropped);
                        }
                        chunk
                    }
                };
                if let Prep::Audio(pcm) = front.prep(chunk) {
                    break pcm;
                }
            };
            let mut stream = match asr::begin(&mut session, &language) {
                Ok(s) => {
                    begin_failed = false;
                    s
                }
                Err(e) => {
                    if !begin_failed {
                        log::error!("{speaker:?}: {e:#}");
                        begin_failed = true;
                    }
                    continue 'stream;
                }
            };
            lines.stream_started();
            lines.feed(&mut stream, &first);
            loop {
                let Some((chunk, dropped)) = next_chunk(&audio, speaker) else {
                    lines.finish(&mut stream, false);
                    break 'stream;
                };
                if dropped > 0 {
                    // Close the sentence before the gap; a new stream starts after it.
                    lines.finish(&mut stream, false);
                    if front.skip(dropped) {
                        lines.skip(dropped);
                    }
                    held = Some(chunk);
                    continue 'stream;
                }
                match front.prep(chunk) {
                    Prep::Audio(pcm) => {
                        lines.feed(&mut stream, &pcm);
                        if lines.wants_restart() {
                            lines.finish(&mut stream, true);
                            continue 'stream;
                        }
                    }
                    // Close the sentence in progress; a new stream starts on resume.
                    Prep::Paused => {
                        lines.finish(&mut stream, false);
                        continue 'stream;
                    }
                    Prep::Skip => {}
                }
            }
        }
    })?)
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh transcript line id (also for lines split off another one).
pub fn next_line_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Every line from both sides passes here: Me lines through the echo filter,
/// Client lines get their speaker (when separated). Drafts go straight out.
fn line_worker<F>(lines: Receiver<TranscriptLine>, mut labeler: Option<VoiceLabeler>, on_line: F)
where
    F: Fn(TranscriptLine),
{
    let emit = |line: TranscriptLine, labeler: &mut Option<VoiceLabeler>| match labeler {
        Some(l) if line.speaker == Speaker::Client && !line.partial => l.push(line, Instant::now()).into_iter().for_each(&on_line),
        _ => on_line(line),
    };
    let mut echo = EchoFilter::default();
    loop {
        // Held lines wait 2.5 s: checking every 100 ms is plenty (audit C.7, was 20 ms).
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) if line.partial => on_line(line),
            // With headphones there is no echo: the rep's line shows at once, not 2.5 s later.
            Ok(line) if line.speaker == Speaker::Me && crate::audio::devices::headphones() => emit(line, &mut labeler),
            Ok(line) => {
                for l in echo.push(line, Instant::now()) {
                    emit(l, &mut labeler);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                for l in echo.release(Instant::now()) {
                    emit(l, &mut labeler);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(lab) = labeler.as_mut() {
            lab.tick(Instant::now()).into_iter().for_each(&on_line);
        }
    }
    for l in echo.flush() {
        emit(l, &mut labeler);
    }
    if let Some(lab) = labeler.as_mut() {
        lab.flush().into_iter().for_each(&on_line);
    }
}

/// Where a Stop is, for the log when it takes too long (lib.rs, STOP_WAIT).
static STOP_STAGE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn stage(what: &str) {
    if let Ok(mut s) = STOP_STAGE.lock() {
        *s = what.to_string();
    }
}

pub fn stopping_at() -> String {
    STOP_STAGE.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Stop a microphone taken out with `take_mic`: the capture, then its transcription thread.
pub fn stop_mic(mic: Option<MicCapture>, thread: Option<std::thread::JoinHandle<()>>) {
    if let Some(m) = mic {
        m.stop();
    }
    if let Some(t) = thread {
        stage("waiting for asr-me");
        let _ = t.join();
    }
}

#[cfg(test)]
mod backlog_tests {
    use super::*;

    fn chunk(n: usize, age_s: u64) -> AudioChunk {
        let mut c = AudioChunk::new(vec![0.0; n], 48_000);
        c.captured = Instant::now().checked_sub(Duration::from_secs(age_s)).unwrap();
        c
    }

    #[test]
    fn far_behind_audio_is_dropped_up_to_the_fresh_audio() {
        let (tx, rx) = mpsc::channel();
        for c in [chunk(4_800, 20), chunk(4_800, 10), chunk(480, 0), chunk(960, 0)] {
            tx.send(c).unwrap();
        }
        // 9600 samples at 48 kHz = 3200 at 16 kHz.
        let (next, dropped) = next_chunk(&rx, Speaker::Client).unwrap();
        assert_eq!((next.samples.len(), dropped), (480, 3_200));
        // Keeping up: nothing dropped.
        let (next, dropped) = next_chunk(&rx, Speaker::Client).unwrap();
        assert_eq!((next.samples.len(), dropped), (960, 0));
        drop(tx);
        assert!(next_chunk(&rx, Speaker::Client).is_none());
    }

    #[test]
    fn a_one_on_one_call_holds_call_audio_back_then_sends_it_as_one_gap() {
        let (tx, rx) = mpsc::channel();
        let separating = Arc::new(AtomicBool::new(false));
        let ctx = StreamCtx { paused: Arc::new(AtomicBool::new(false)), health: Arc::new(|_| {}), mic_name: None, diarize_feed: Some(tx), separating: separating.clone() };
        let mut front = Front::new(Speaker::Client, Arc::new(Mutex::new(EnvelopeTrack::default())), ctx);
        front.prep(chunk(4_800, 0));
        assert!(front.skip(1_000));
        front.prep(chunk(4_800, 0));
        assert!(rx.try_recv().is_err(), "nothing goes to speaker separation on a 1-on-1 call");
        // Turned on mid-call: everything before is one gap, then the audio as it comes.
        separating.store(true, Ordering::Release);
        front.prep(chunk(4_800, 0));
        match rx.try_recv() {
            Ok(speakers::Feed::Gap(n)) => assert!(n > 1_000 && n <= 1_000 + 2 * 1_600, "held {n}"),
            _ => panic!("a gap first"),
        }
        assert!(matches!(rx.try_recv(), Ok(speakers::Feed::Audio(..))));
        assert!(front.skip(500));
        assert!(matches!(rx.try_recv(), Ok(speakers::Feed::Gap(500))));
    }

    #[test]
    fn skipped_audio_reports_the_mac_busy() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let ctx = StreamCtx {
            paused: Arc::new(AtomicBool::new(false)),
            health: Arc::new(move |h: AudioHealth| s2.lock().unwrap().push(h.busy)),
            mic_name: None,
            diarize_feed: None,
            separating: Arc::new(AtomicBool::new(true)),
        };
        let mut front = Front::new(Speaker::Me, Arc::new(Mutex::new(EnvelopeTrack::default())), ctx.clone());
        std::thread::sleep(HEALTH_EVERY);
        front.prep(chunk(480, 0));
        assert!(front.skip(16_000));
        std::thread::sleep(HEALTH_EVERY);
        front.prep(chunk(480, 0));
        assert_eq!(*seen.lock().unwrap(), vec![false, true]);
        // Paused: nothing is skipped, nothing reported busy.
        ctx.paused.store(true, Ordering::Release);
        let mut front = Front::new(Speaker::Me, Arc::new(Mutex::new(EnvelopeTrack::default())), ctx);
        assert!(!front.skip(16_000));
        assert!(front.busy_until.is_none());
    }
}

/// The live Client path with the Mac falling behind mid-call: the audio from 30
/// to 50 s arrives 20 s late and is dropped; the lines after it keep their real
/// call times (runs in real time). APARTEE_TEST_MODELS=<models dir> APARTEE_WAV=<16 kHz wav, 60 s+>
#[cfg(test)]
#[test]
#[ignore]
fn e2e_fell_behind_keeps_line_times() {
    transcribe_cpp::init_backends_default().unwrap();
    let models = std::path::PathBuf::from(std::env::var("APARTEE_TEST_MODELS").unwrap());
    let model = asr::load(&crate::models::model_path(&models, &crate::models::SPEECH)).unwrap();
    let pcm: Vec<f32> = {
        let mut r = hound::WavReader::open(std::env::var("APARTEE_WAV").unwrap()).unwrap();
        r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect()
    };
    let (audio_tx, audio_rx) = mpsc::channel();
    let (lines_tx, lines_rx) = mpsc::channel();
    let ctx = StreamCtx { paused: Arc::new(AtomicBool::new(false)), health: Arc::new(|_| {}), mic_name: None, diarize_feed: None, separating: Arc::new(AtomicBool::new(true)) };
    let vad = crate::models::model_path(&models, &crate::models::SILERO_VAD);
    let h = spawn_stream(Speaker::Client, audio_rx, model, "en".into(), &vad, lines_tx, false, Arc::new(Mutex::new(EnvelopeTrack::default())), ctx).unwrap();
    let late = Instant::now().checked_sub(Duration::from_secs(20)).unwrap();
    for (i, c) in pcm.chunks(1_600).enumerate() {
        let mut chunk = AudioChunk::new(c.to_vec(), 16_000);
        if (300..500).contains(&i) {
            chunk.captured = late;
        }
        audio_tx.send(chunk).unwrap();
        // Real time, like capture.
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(audio_tx);
    h.join().unwrap();
    let lines: Vec<TranscriptLine> = lines_rx.try_iter().filter(|l| !l.partial).collect();
    for l in &lines {
        eprintln!("[{:5.1}–{:5.1} s] {}", l.start_ms as f64 / 1000.0, l.end_ms as f64 / 1000.0, l.text);
    }
    assert!(lines.iter().all(|l| l.end_ms <= 30_500 || l.start_ms >= 49_500), "a line inside the dropped stretch");
    assert!(lines.iter().any(|l| l.start_ms >= 50_000 && l.text.to_lowercase().contains("ticketing")), "line times after the gap");
}
