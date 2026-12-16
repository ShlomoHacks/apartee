//! Speaker separation on the call audio (several people on the system stream).
//!
//! NVIDIA Nemotron 3 Diarization runs in true streaming mode (see `nemotron`):
//! it keeps its own speaker memory for the whole call, so "Speaker 2" stays the
//! same person however long they are silent, for up to 8 people. Transcript
//! lines take the speaker who talked most during them. Clean speech of each
//! voice builds a voiceprint (see `voiceprint`), used to recognise people named
//! on earlier calls and your own team.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::listen::TranscriptLine;

/// Timeline resolution: 10 ms per frame.
const FRAME_MS: u64 = 10;
/// Distinct voices the model tracks in one call.
pub const MAX_VOICES: u8 = 8;
/// A line waits at most this long for its speaker before it is shown unlabelled.
pub const LABEL_WAIT: Duration = Duration::from_secs(8);
/// A sentence starts a new line for another voice only when that voice holds
/// this share of the speech heard in it...
const SPLIT_SHARE: f32 = 0.6;
/// ...and the sentence lasts at least this long: short replies ("Yes.") are
/// too short to tell voices apart reliably, so they never cause a split.
const SPLIT_MIN_MS: u64 = 1_000;
/// Clean speech collected per voice before (re)computing its voiceprint.
const VOICEPRINT_EVERY_SAMPLES: usize = 16_000 * 4;

/// Which side a named speaker is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The salesperson's colleagues.
    Team,
    /// The prospect's people.
    Client,
}

/// A name given to a voice during or after the call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SpeakerInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub side: Option<Side>,
    /// This voice is the same person as another voice (given the same name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<u8>,
    /// Named automatically from a self-introduction ("Hi, I'm Marc").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_intro: bool,
    /// Named automatically: their voice was recognised from an earlier call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recognised: bool,
    /// Folded into `same_as` automatically: the speaker model briefly split one
    /// person into a second voice that sounds the same (a "ghost").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_merged: bool,
}

/// The voice a voice stands for (following "same person as").
pub fn canonical(voice: u8, names: &SpeakerNames) -> u8 {
    let mut v = voice;
    for _ in 0..8 {
        match names.get(&v).and_then(|i| i.same_as) {
            Some(next) if next != v => v = next,
            _ => break,
        }
    }
    v
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Voices with the same name are one person: the lowest-numbered voice
/// carries the name and side, the others point to it. Returns new merges (from, to).
pub fn link_same_names(names: &mut SpeakerNames) -> Vec<(u8, u8)> {
    let mut first: HashMap<String, u8> = HashMap::new();
    let mut voices: Vec<u8> = names.keys().copied().collect();
    voices.sort_unstable();
    let mut merges = Vec::new();
    for v in voices {
        let key = name_key(&names[&v].name);
        if key.is_empty() {
            let info = names.get_mut(&v).unwrap();
            if !info.auto_merged {
                info.same_as = None;
            }
            continue;
        }
        match first.get(&key).copied() {
            Some(main) => {
                let side = names[&main].side;
                let info = names.get_mut(&v).unwrap();
                if info.same_as != Some(main) {
                    merges.push((v, main));
                }
                info.same_as = Some(main);
                info.side = side;
            }
            None => {
                first.insert(key, v);
                names.get_mut(&v).unwrap().same_as = None;
            }
        }
    }
    merges
}

/// Words that follow "I'm" without being a name.
const NOT_NAMES: &[&str] = &[
    "sorry", "not", "sure", "good", "fine", "here", "glad", "happy", "just", "also", "going", "back", "ready", "done", "okay", "ok", "the",
    "a", "an", "so", "very", "really", "still", "trying", "looking", "curious", "afraid", "thinking", "calling", "speaking", "working",
    "responsible", "in", "on", "at", "with", "from", "sharing", "muted", "new", "late", "there", "currently", "actually", "basically",
    "désolé", "désolée", "pas", "content", "contente", "là", "ici", "en", "responsable", "sûr", "sûre", "perdu", "d'accord", "lo", "la",
    "aquí", "muy", "el", "contento", "contenta", "pronto", "feliz",
];

/// The name in a self-introduction ("Hi, I'm Marc from Acme", "My name is
/// Jane Doe", "Je m'appelle Claire", "Soy Lucía"), if any.
pub fn detect_intro(text: &str) -> Option<String> {
    const PATTERNS: &[&str] = &[
        "my name is ", "my name's ", "i am ", "i'm ", "this is ", "je m'appelle ", "je m’appelle ", "je suis ", "moi c'est ", "moi, c'est ",
        "me llamo ", "mi nombre es ", "soy ",
    ];
    let lower = text.to_lowercase();
    for p in PATTERNS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(p) {
            let at = from + pos;
            from = at + p.len();
            // The pattern starts a word.
            if at > 0 && lower[..at].chars().last().is_some_and(|c| c.is_alphanumeric()) {
                continue;
            }
            let rest = &text[at + p.len()..];
            let mut words = Vec::new();
            for w in rest.split_whitespace().take(3) {
                let clean: String = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'').to_string();
                let first = clean.chars().next();
                let is_name = first.is_some_and(|c| c.is_uppercase())
                    && clean.chars().count() >= 2
                    && !NOT_NAMES.contains(&clean.to_lowercase().as_str())
                    && clean.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'');
                if !is_name {
                    break;
                }
                words.push(clean);
                // "Marc," or "Marc." ends the name.
                if w.ends_with(',') || w.ends_with('.') || words.len() == 2 {
                    break;
                }
            }
            if !words.is_empty() {
                return Some(words.join(" "));
            }
        }
    }
    None
}

/// "Jane" + brief attendees ["Jane Doe, CTO: ..."] -> "Jane Doe".
pub fn match_attendee(name: &str, attendees: &[String]) -> Option<String> {
    let first = name_key(name);
    let first = first.split(' ').next()?;
    attendees.iter().find_map(|a| {
        let person = a.split(&[',', ':', '(', '–', '-'][..]).next()?.trim();
        let pfirst = name_key(person);
        (pfirst.split(' ').next() == Some(first)).then(|| person.to_string())
    })
}

pub type SpeakerNames = HashMap<u8, SpeakerInfo>;

/// Only the voiceprints of voices named as your team. A prospect's voiceprint is
/// never kept on disk: it is biometric data of someone who didn't install Apartee.
pub fn team_prints(prints: &HashMap<u8, Vec<f32>>, names: &SpeakerNames) -> HashMap<u8, Vec<f32>> {
    prints
        .iter()
        .filter(|(v, _)| names.get(&canonical(**v, names)).and_then(|i| i.side) == Some(Side::Team))
        .map(|(v, e)| (*v, e.clone()))
        .collect()
}

/// How a voice is written in the copilot's transcript, e.g. "Marc, our team".
pub fn prompt_label(voice: u8, names: &SpeakerNames) -> String {
    let voice = canonical(voice, names);
    let info = names.get(&voice);
    let name = info.map(|i| i.name.trim()).filter(|n| !n.is_empty());
    let side = info.and_then(|i| i.side).map(|s| match s {
        Side::Team => "our team",
        Side::Client => "client",
    });
    match (name, side) {
        (Some(n), Some(s)) => format!("{n}, {s}"),
        (Some(n), None) => n.to_string(),
        (None, Some(s)) => format!("Speaker {voice}, {s}"),
        (None, None) => format!("Speaker {voice}"),
    }
}

/// People listed under an "Attendees" (or "Participants") heading of a prospect
/// brief, one per bullet: "- Jane Doe, CTO" gives "Jane Doe, CTO".
pub fn attendees(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in markdown.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            let h = t.trim_start_matches('#').trim().to_lowercase();
            inside = ["attendee", "participant", "people", "contacts", "who's on the call", "on the call"].iter().any(|k| h.contains(k));
            continue;
        }
        if inside {
            if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                let item = item.trim().to_string();
                // Skip the template's placeholders ("[Name], [role]").
                if !item.is_empty() && !item.contains("[Name]") && !item.contains("[role]") {
                    out.push(item.chars().take(80).collect());
                }
            }
        }
    }
    out.truncate(12);
    out
}

/// Who spoke when, for the whole call, one label per 10 ms (0 = unknown).
#[derive(Debug, Default)]
pub struct SpeakerTimeline {
    frames: Vec<u8>,
    /// Everything up to here has been diarized.
    covered_ms: u64,
    voices: u8,
    /// Voices merged into another one (same person): later frames are relabelled too.
    aliases: HashMap<u8, u8>,
    /// The recording is being stopped: speaker separation finishes now instead of working
    /// through a backlog first (`Session::stop`).
    pub finishing: bool,
    /// A 1-on-1 call, not separated (yet): lines go through as they are.
    pub off: bool,
}

impl SpeakerTimeline {
    fn frame(ms: u64) -> usize {
        (ms / FRAME_MS) as usize
    }

    pub fn covered_ms(&self) -> u64 {
        self.covered_ms
    }

    #[cfg(test)]
    pub fn voices(&self) -> u8 {
        self.voices
    }

    /// Append the next 10 ms labels (0 = nobody, else the model's speaker slot + 1).
    pub fn push_frames(&mut self, labels: &[u8]) {
        for &l in labels {
            let v = self.aliases.get(&l).copied().unwrap_or(l);
            self.voices = self.voices.max(v);
            self.frames.push(v);
        }
        self.covered_ms = self.frames.len() as u64 * FRAME_MS;
    }

    /// How long `voice` has been heard so far, ms.
    pub fn speech_ms(&self, voice: u8) -> u64 {
        self.frames.iter().filter(|&&f| f == voice).count() as u64 * FRAME_MS
    }

    /// `from` is the same person as `to`: relabel what was heard and keep it merged.
    pub fn merge(&mut self, from: u8, to: u8) {
        if from == to {
            return;
        }
        for f in self.frames.iter_mut() {
            if *f == from {
                *f = to;
            }
        }
        self.aliases.insert(from, to);
    }

    /// The voice heard most during `[start_ms, end_ms]`, if it covers enough of it.
    pub fn dominant(&self, start_ms: u64, end_ms: u64) -> Option<u8> {
        let (a, b) = (Self::frame(start_ms), Self::frame(end_ms).min(self.frames.len()));
        if b <= a {
            return None;
        }
        let mut counts = [0usize; MAX_VOICES as usize + 1];
        for &v in &self.frames[a..b] {
            counts[v as usize] += 1;
        }
        let (voice, n) = counts.iter().enumerate().skip(1).max_by_key(|(_, n)| **n)?;
        // At least a quarter of the line must be attributed.
        (*n * 4 >= (Self::frame(end_ms) - a).max(1)).then_some(voice as u8)
    }

    /// Each voice's share of the attributed speech in `[start_ms, end_ms]`, strongest first.
    pub fn shares(&self, start_ms: u64, end_ms: u64) -> Vec<(u8, f32)> {
        let (a, b) = (Self::frame(start_ms), Self::frame(end_ms).min(self.frames.len()));
        if b <= a {
            return Vec::new();
        }
        let mut counts = [0usize; MAX_VOICES as usize + 1];
        for &v in &self.frames[a..b] {
            counts[v as usize] += 1;
        }
        let total: usize = counts[1..].iter().sum();
        if total == 0 {
            return Vec::new();
        }
        let mut out: Vec<(u8, f32)> =
            counts.iter().enumerate().skip(1).filter(|(_, n)| **n > 0).map(|(v, n)| (v as u8, *n as f32 / total as f32)).collect();
        out.sort_by(|x, y| y.1.total_cmp(&x.1));
        out
    }

    /// From the first to the last frame where someone speaks: the speech in a
    /// segment, without the silence padding around it.
    fn speech_span(&self, start_ms: u64, end_ms: u64) -> Option<(u64, u64)> {
        let (a, b) = (Self::frame(start_ms), Self::frame(end_ms).min(self.frames.len()));
        if b <= a {
            return None;
        }
        let first = self.frames[a..b].iter().position(|&v| v != 0)?;
        let last = self.frames[a..b].iter().rposition(|&v| v != 0)?;
        Some(((a + first) as u64 * FRAME_MS, (a + last + 1) as u64 * FRAME_MS))
    }

    /// The voice that clearly said `[start_ms, end_ms]`, if any (see `SPLIT_SHARE`).
    fn clear_voice(&self, start_ms: u64, end_ms: u64) -> Option<u8> {
        if end_ms.saturating_sub(start_ms) < SPLIT_MIN_MS {
            return None;
        }
        let (a, b) = (Self::frame(start_ms), Self::frame(end_ms).min(self.frames.len()));
        let attributed = self.frames[a.min(b)..b].iter().filter(|&&v| v != 0).count();
        let (voice, share) = *self.shares(start_ms, end_ms).first()?;
        // Most of the stretch must be attributed at all, and mostly to one voice.
        (share >= SPLIT_SHARE && attributed * 10 >= (b - a) * 4).then_some(voice)
    }
}

/// Sentences of a line, split after . ? ! … followed by a space.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        if matches!(c, '.' | '?' | '!' | '…') {
            if let Some(&(j, next)) = chars.peek() {
                if next.is_whitespace() {
                    let s = text[start..j].trim();
                    if !s.is_empty() {
                        out.push(s);
                    }
                    start = j;
                }
            }
        }
    }
    let s = text[start..].trim();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// Give a finished line its speaker, sentence by sentence: when someone cuts
/// in without a pause, both people end up in one segment, and the voice that
/// talked most used to take the whole line. Each sentence's time is estimated
/// from its share of the text (speech pace is roughly even); where the voice
/// clearly changes between sentences the line is split in two (or more), the
/// first part keeping the line's id. Otherwise one line, as before.
pub fn split_by_voice(line: &TranscriptLine, t: &SpeakerTimeline) -> Vec<TranscriptLine> {
    let mut whole = line.clone();
    whole.voice = t.dominant(line.start_ms, line.end_ms);
    whole.voice_shares = t.shares(line.start_ms, line.end_ms);
    let parts = sentences(&line.text);
    if parts.len() < 2 || whole.voice_shares.len() < 2 {
        return vec![whole];
    }
    let Some((s0, s1)) = t.speech_span(line.start_ms, line.end_ms) else { return vec![whole] };
    let span = s1 - s0;
    let weights: Vec<u64> = parts.iter().map(|p| p.chars().filter(|c| !c.is_whitespace()).count().max(1) as u64).collect();
    let total: u64 = weights.iter().sum();
    let mut acc = 0;
    let windows: Vec<(u64, u64)> = weights
        .iter()
        .map(|w| {
            let a = s0 + span * acc / total;
            acc += w;
            (a, s0 + span * acc / total)
        })
        .collect();
    // Clear voices only; an unclear sentence goes with the one before it
    // (or the one after, at the start of the line).
    let mut voices: Vec<Option<u8>> = windows.iter().map(|&(a, b)| t.clear_voice(a, b)).collect();
    let Some(first_clear) = voices.iter().flatten().next().copied() else { return vec![whole] };
    let mut last = first_clear;
    for v in voices.iter_mut() {
        match v {
            Some(x) => last = *x,
            None => *v = Some(last),
        }
    }
    let voices: Vec<u8> = voices.into_iter().flatten().collect();
    // Runs of sentences with the same voice.
    let mut runs: Vec<(u8, usize, usize)> = Vec::new();
    for (i, &v) in voices.iter().enumerate() {
        match runs.last_mut() {
            Some((rv, _, end)) if *rv == v => *end = i,
            _ => runs.push((v, i, i)),
        }
    }
    if runs.len() < 2 {
        return vec![whole];
    }
    let n = runs.len();
    runs.iter()
        .enumerate()
        .map(|(k, &(voice, a, b))| {
            let mut piece = line.clone();
            if k > 0 {
                piece.id = crate::listen::next_line_id();
            }
            piece.text = parts[a..=b].join(" ");
            piece.start_ms = if k == 0 { line.start_ms } else { windows[a].0 };
            piece.end_ms = if k == n - 1 { line.end_ms } else { windows[b].1 };
            piece.voice = Some(voice);
            piece.voice_shares = t.shares(piece.start_ms, piece.end_ms);
            piece
        })
        .collect()
}

pub type SharedTimeline = Arc<Mutex<SpeakerTimeline>>;

/// Gives each finished Client line its speaker, holding it briefly when the
/// diarizer has not reached it yet.
pub struct VoiceLabeler {
    timeline: SharedTimeline,
    pending: VecDeque<(TranscriptLine, Instant)>,
}

impl VoiceLabeler {
    pub fn new(timeline: SharedTimeline) -> Self {
        Self { timeline, pending: VecDeque::new() }
    }

    /// The line with its speaker (split where the voice changes), once the
    /// diarizer has reached its end.
    fn resolve(&self, line: &TranscriptLine) -> Option<Vec<TranscriptLine>> {
        let t = match self.timeline.lock() {
            Ok(t) => t,
            Err(p) => p.into_inner(),
        };
        (t.covered_ms() >= line.end_ms).then(|| split_by_voice(line, &t))
    }

    /// A finished Client line. Returns what to show now: the labelled line(s),
    /// or the line marked `voice_pending` (updates follow from `tick`).
    pub fn push(&mut self, line: TranscriptLine, now: Instant) -> Vec<TranscriptLine> {
        // A 1-on-1 call: the call audio is one person, shown at once, as without separation.
        if self.timeline.lock().unwrap_or_else(|p| p.into_inner()).off {
            return vec![line];
        }
        if let Some(lines) = self.resolve(&line) {
            return lines;
        }
        let mut shown = line.clone();
        shown.voice_pending = true;
        self.pending.push_back((line, now + LABEL_WAIT));
        vec![shown]
    }

    /// Lines whose speaker is now known (or that waited long enough), as
    /// updates. A split line comes back as its first part (same id) plus new lines.
    pub fn tick(&mut self, now: Instant) -> Vec<TranscriptLine> {
        let mut out = Vec::new();
        let mut keep = VecDeque::new();
        while let Some((line, until)) = self.pending.pop_front() {
            match self.resolve(&line) {
                Some(lines) => out.extend(lines.into_iter().map(as_update)),
                None if now >= until => out.push(as_update(line)),
                None => keep.push_back((line, until)),
            }
        }
        self.pending = keep;
        out
    }

    /// End of the call: label what can be labelled, release the rest.
    pub fn flush(&mut self) -> Vec<TranscriptLine> {
        let mut out = Vec::new();
        while let Some((line, _)) = self.pending.pop_front() {
            let lines = self.resolve(&line).unwrap_or_else(|| vec![line]);
            out.extend(lines.into_iter().map(as_update));
        }
        out
    }
}

fn as_update(mut line: TranscriptLine) -> TranscriptLine {
    line.voice_update = true;
    line
}

/// The speaker models, loaded once and shared by recordings: Nemotron 3
/// Diarization (with its streaming state) and the voiceprint model.
pub struct Engine {
    pub streamer: crate::nemotron::Streamer,
    pub voiceprints: Option<crate::voiceprint::Embedder>,
}

impl Engine {
    pub fn load(diarizer: &Path, voiceprint: Option<&Path>) -> Result<Self> {
        let session = crate::nemotron::load_session(diarizer, 4)?;
        let silence = crate::nemotron::silence_embedding(&session)?;
        let streamer = crate::nemotron::Streamer::new(session, silence, crate::nemotron::Schedule::live());
        let voiceprints = match voiceprint {
            Some(p) => match crate::voiceprint::Embedder::load(p) {
                Ok(e) => Some(e),
                Err(e) => {
                    log::warn!("voiceprint model failed to load: {e:#}");
                    None
                }
            },
            None => None,
        };
        Ok(Self { streamer, voiceprints })
    }
}

pub type SharedDiarizer = Arc<Mutex<Option<Engine>>>;

/// What the Client stream sends to speaker separation.
pub enum Feed {
    /// 16 kHz call audio, and when it was captured (None: a file, never dropped).
    Audio(Vec<f32>, Option<Instant>),
    /// This many 16 kHz samples were dropped upstream (the Mac fell behind).
    Gap(u64),
}

/// At Stop, call audio still waiting for speaker separation beyond this much is left without
/// speaker labels, so the recording is saved at once instead of after the backlog (up to
/// `MAX_BEHIND`, about 10 s of work). Less than this is still worked through (under a second).
const FINISH_WITHIN_SAMPLES: u64 = 16_000 * 3;

/// Everything still waiting at Stop: worked through when it's little, else one gap.
fn finish_backlog(first: Feed, audio: &Receiver<Feed>) -> Vec<Work> {
    let mut waiting = vec![first];
    while let Ok(next) = audio.try_recv() {
        waiting.push(next);
    }
    let samples: u64 = waiting.iter().map(|f| match f {
        Feed::Audio(pcm, _) => pcm.len() as u64,
        Feed::Gap(n) => *n,
    }).sum();
    if samples <= FINISH_WITHIN_SAMPLES {
        return waiting.into_iter().map(|f| match f {
            Feed::Audio(pcm, _) => Work::Pcm(pcm),
            Feed::Gap(n) => Work::Gap(n),
        }).collect();
    }
    log::info!("stop: left {:.1} s of call audio without speaker labels to save the call now", samples as f32 / 16_000.0);
    vec![Work::Gap(samples)]
}

/// Further behind than this, speaker separation drops the audio waiting for it
/// and carries on from now: that stretch of the call has no speaker labels.
/// Generous, because after the model loads it catches up on up to 2 minutes of audio.
const MAX_BEHIND: Duration = Duration::from_secs(30);
/// When dropping, audio younger than this is kept.
const KEEP_FRESH: Duration = Duration::from_secs(2);

enum Work {
    Pcm(Vec<f32>),
    Gap(u64),
}

impl Work {
    fn samples(&self) -> u64 {
        match self {
            Work::Pcm(pcm) => pcm.len() as u64,
            Work::Gap(n) => *n,
        }
    }
}

/// Each voice's voiceprint in the current call (unit vectors), as it builds up.
pub type SharedVoiceprints = Arc<Mutex<HashMap<u8, Vec<f32>>>>;
pub type VoiceprintFn = Arc<dyn Fn(u8) + Send + Sync>;
/// `(from, to)`: voice `from` turned out to be the same person as voice `to`.
pub type SameVoiceFn = Arc<dyn Fn(u8, u8) + Send + Sync>;

/// A ghost never says much: on a real hour-long call the ghost had 5 s of
/// speech, while a real person who sounded as close to a colleague (0.51) had
/// 160 s by the time the voices were compared.
const GHOST_MAX_MS: u64 = 20_000;

/// A small voice whose voiceprint matches a much bigger one is that person
/// split in two by the speaker model (a "ghost"): it folds into the bigger one.
/// Similarity alone is not enough (two colleagues can sound as close as a
/// ghost), so the ghost must also have said little: under `GHOST_MAX_MS`, and a
/// quarter of the other voice at most.
fn ghost_merge(voice: u8, print: &[f32], prints: &HashMap<u8, Vec<f32>>, timeline: &SpeakerTimeline) -> Option<(u8, u8)> {
    let other = prints
        .iter()
        .filter(|(&u, p)| u != voice && crate::voiceprint::cosine(p, print) >= crate::voiceprint::SAME_PERSON)
        .max_by(|a, b| crate::voiceprint::cosine(a.1, print).total_cmp(&crate::voiceprint::cosine(b.1, print)))
        .map(|(&u, _)| u)?;
    #[cfg(test)]
    {
        eprintln!(
            "candidate: voice {voice} ({} s) ~ voice {other} ({} s) cosine {:.2} at {} s",
            timeline.speech_ms(voice) / 1000,
            timeline.speech_ms(other) / 1000,
            crate::voiceprint::cosine(&prints[&other], print),
            timeline.covered_ms() / 1000
        );
        if std::env::var("APARTEE_NO_MERGE").is_ok() {
            return None;
        }
    }
    let (small, big) = if timeline.speech_ms(voice) <= timeline.speech_ms(other) { (voice, other) } else { (other, voice) };
    let (s, b) = (timeline.speech_ms(small), timeline.speech_ms(big));
    (s <= GHOST_MAX_MS && b >= 4 * s).then_some((small, big))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// The next work for speaker separation. Audio further behind than `MAX_BEHIND`
/// is dropped with what waits behind it, down to the fresh audio, as one gap.
fn drop_backlog(first: Feed, audio: &Receiver<Feed>) -> Vec<Work> {
    let (pcm, captured) = match first {
        Feed::Gap(n) => return vec![Work::Gap(n)],
        Feed::Audio(pcm, captured) => (pcm, captured),
    };
    let Some(captured) = captured.filter(|c| c.elapsed() > MAX_BEHIND) else {
        return vec![Work::Pcm(pcm)];
    };
    let mut gap = pcm.len() as u64;
    let mut out = Vec::new();
    while let Ok(next) = audio.try_recv() {
        match next {
            Feed::Gap(n) => gap += n,
            Feed::Audio(pcm, Some(at)) if at.elapsed() > KEEP_FRESH => gap += pcm.len() as u64,
            Feed::Audio(pcm, _) => {
                out.push(Work::Pcm(pcm));
                break;
            }
        }
    }
    crate::perf::speakers_skipped(captured.elapsed(), gap);
    log::warn!(
        "speaker separation fell {:.0} s behind: skipped {:.1} s of call audio (no speaker labels there)",
        captured.elapsed().as_secs_f32(),
        gap as f32 / 16_000.0
    );
    out.insert(0, Work::Gap(gap));
    out
}

/// The running call's "stop now" flag: set when Stop gave up waiting for speaker separation,
/// so that call's thread ends after the model step in progress instead of working on (it held
/// the shared model for up to a minute after Stop, and the next Start waited for it: log of
/// 25 Nov 2026). A new call gets a new flag.
static CURRENT_CALL: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>> = Mutex::new(None);

/// Stop gave up waiting: the running speaker separation ends at its next step, and does nothing
/// more (no voiceprints, no names: the next call may already be running).
pub fn abandon_running() {
    if let Some(flag) = lock(&CURRENT_CALL).take() {
        flag.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// A model step slower than this is logged: each one covers about half a second of call audio.
const SLOW_STEP: Duration = Duration::from_secs(2);

/// Runs speaker separation on the call audio fed through `audio` (16 kHz, in
/// stream order), in true streaming mode: one model step every few seconds,
/// the model keeping its speaker memory for the whole call. Clean speech of
/// each voice builds its voiceprint (`on_voiceprint(voice)` when it changes).
/// A voice that sounds like another one is folded into it (`on_same(from, to)`).
/// Ends when the sender is dropped.
pub fn spawn(
    engine: SharedDiarizer,
    timeline: SharedTimeline,
    voiceprints: SharedVoiceprints,
    on_voiceprint: VoiceprintFn,
    on_same: SameVoiceFn,
    audio: Receiver<Feed>,
) -> Result<JoinHandle<()>> {
    let abandoned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    *lock(&CURRENT_CALL) = Some(abandoned.clone());
    let gone = move || abandoned.load(std::sync::atomic::Ordering::Acquire);
    Ok(std::thread::Builder::new().name("diarize".into()).spawn(move || {
        crate::nemotron::yield_to_call();
        if let Some(e) = lock(&engine).as_mut() {
            e.streamer.reset();
        }
        let mut fe = crate::nemotron::MelFrontend::default();
        // Recent audio (to cut each voice's clean speech out of), from sample `base`.
        let mut recent: VecDeque<f32> = VecDeque::new();
        let mut base: usize = 0;
        let mut frame_no: usize = 0;
        let mut clean: HashMap<u8, Vec<f32>> = HashMap::new();
        let mut fresh: HashMap<u8, usize> = HashMap::new();

        let mut handle = |probs: Vec<[f32; crate::nemotron::NUM_SPEAKERS]>, recent: &VecDeque<f32>, base: usize, frame_no: &mut usize| {
            if gone() {
                return;
            }
            let labels = crate::nemotron::labels(&probs);
            let aliases = {
                let mut t = lock(&timeline);
                t.push_frames(&labels);
                t.aliases.clone()
            };
            for (p, &raw) in probs.iter().zip(&labels) {
                // Clean speech of a merged voice builds the voiceprint of the voice it joined.
                let l = aliases.get(&raw).copied().unwrap_or(raw);
                let f = *frame_no;
                *frame_no += 1;
                if l == 0 {
                    continue;
                }
                // Only clean speech: nobody else above 0.3 in this frame.
                if p.iter().enumerate().any(|(i, &x)| i + 1 != raw as usize && x > 0.3) {
                    continue;
                }
                let (from, to) = (f * 160, f * 160 + 160);
                if from < base || to > base + recent.len() {
                    continue;
                }
                let buf = clean.entry(l).or_default();
                buf.extend(recent.range(from - base..to - base));
                if buf.len() > crate::voiceprint::MAX_SAMPLES {
                    let extra = buf.len() - crate::voiceprint::MAX_SAMPLES;
                    buf.drain(..extra);
                }
                *fresh.entry(l).or_default() += 160;
            }
            // Refresh voiceprints that got enough new clean speech.
            let mut merges = Vec::new();
            for (&v, n) in fresh.iter_mut() {
                let have = clean.get(&v).map(|b| b.len()).unwrap_or(0);
                if *n < VOICEPRINT_EVERY_SAMPLES || have < crate::voiceprint::MIN_SAMPLES {
                    continue;
                }
                *n = 0;
                let emb = {
                    let mut e = lock(&engine);
                    let Some(model) = e.as_mut().and_then(|e| e.voiceprints.as_mut()) else { continue };
                    model.embed(&clean[&v])
                };
                match emb {
                    Ok(emb) => {
                        let ghost = ghost_merge(v, &emb, &lock(&voiceprints), &lock(&timeline));
                        lock(&voiceprints).insert(v, emb);
                        match ghost {
                            Some(m) => merges.push(m),
                            None => on_voiceprint(v),
                        }
                    }
                    Err(e) => log::debug!("voiceprint for voice {v}: {e:#}"),
                }
            }
            for (from, to) in merges {
                lock(&timeline).merge(from, to);
                lock(&voiceprints).remove(&from);
                if let Some(extra) = clean.remove(&from) {
                    let buf = clean.entry(to).or_default();
                    buf.extend(extra);
                    let over = buf.len().saturating_sub(crate::voiceprint::MAX_SAMPLES);
                    buf.drain(..over);
                }
                fresh.remove(&from);
                log::info!("voice {from} sounds like voice {to}: same person");
                on_same(from, to);
            }
        };

        let step = |mel: &[[f32; crate::nemotron::N_MELS]], last: bool| -> Vec<[f32; crate::nemotron::NUM_SPEAKERS]> {
            if gone() {
                return Vec::new();
            }
            let mut e = lock(&engine);
            let Some(e) = e.as_mut() else { return Vec::new() };
            let started = Instant::now();
            let mut out = match e.streamer.push(mel) {
                Ok(p) => p,
                Err(err) => {
                    log::warn!("{err:#}");
                    Vec::new()
                }
            };
            if last {
                out.extend(e.streamer.finish().unwrap_or_default());
            }
            // Why it falls behind, when it does: a slow Mac (every step a little slow) or a
            // starved thread (one step of tens of seconds).
            let took = started.elapsed();
            if took > SLOW_STEP {
                log::warn!("speaker separation: one step took {:.1} s for {} audio frames", took.as_secs_f32(), mel.len());
            }
            out
        };

        // The model may still be loading when the call starts (it's loaded on demand since audit
        // A.5): the call audio waits here, up to two minutes, and goes through in order once it's
        // ready, so frames stay aligned with the call's clock.
        const WAIT_AT_MOST: usize = 16_000 * 120;
        let mut ready = lock(&engine).is_some();
        let mut finished_backlog = false;
        let mut trimmed = false;
        let mut waiting: Vec<Vec<f32>> = Vec::new();
        let mut waited = 0usize;
        // Call time before any audio came (a 1-on-1 call turned to separation mid-call): one
        // gap once the model is ready, however long, so the timeline stays on the call's clock.
        let mut lead_gap = 0u64;
        loop {
            if gone() {
                log::info!("speaker separation ended: Stop didn't wait for it");
                return;
            }
            let finishing = lock(&timeline).finishing;
            let work = match audio.recv_timeout(Duration::from_millis(500)) {
                // Stopping: what's still waiting is worked through only if it's little.
                Ok(feed) if ready && finishing && !finished_backlog => {
                    finished_backlog = true;
                    // What finish_backlog leaves is final: not cut again below (it was logged twice).
                    trimmed = true;
                    finish_backlog(feed, &audio)
                }
                Ok(feed) if ready => drop_backlog(feed, &audio),
                // Stopping before the model was ready: the call is saved without speaker labels.
                Ok(_) if finishing => continue,
                Ok(Feed::Gap(n)) if waiting.is_empty() && waited == 0 => {
                    lead_gap += n;
                    continue;
                }
                Ok(feed) => {
                    let pcm = match feed {
                        Feed::Audio(pcm, _) => pcm,
                        // Rare (the Mac fell behind while the model was loading): silence keeps the clock.
                        Feed::Gap(n) => vec![0.0; (n as usize).min(WAIT_AT_MOST)],
                    };
                    if lock(&engine).is_none() {
                        waited += pcm.len();
                        if waited <= WAIT_AT_MOST {
                            waiting.push(pcm);
                        } else if !waiting.is_empty() {
                            log::warn!("speaker separation model not ready after 2 minutes: this call goes on without it");
                            waiting = Vec::new();
                        }
                        continue;
                    }
                    if waited > WAIT_AT_MOST {
                        continue;
                    }
                    ready = true;
                    if let Some(e) = lock(&engine).as_mut() {
                        e.streamer.reset();
                    }
                    log::info!("speaker separation started, {:.1} s of call audio caught up", waited as f32 / 16_000.0);
                    waiting.push(pcm);
                    let lead = (lead_gap > 0).then(|| Work::Gap(std::mem::take(&mut lead_gap)));
                    lead.into_iter().chain(std::mem::take(&mut waiting).into_iter().map(Work::Pcm)).collect()
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let mut work = std::collections::VecDeque::from(work);
            while let Some(item) = work.pop_front() {
                if gone() {
                    break;
                }
                // Stop pressed while catching up (the model loaded late, up to 2 minutes of
                // call audio waiting): what's left goes without speaker labels, as in
                // finish_backlog, instead of holding the Stop for seconds.
                // (What still waits in the channel goes through finish_backlog next.)
                if !trimmed && lock(&timeline).finishing {
                    trimmed = true;
                    let left: u64 = work.iter().map(Work::samples).sum::<u64>() + item.samples();
                    if left > FINISH_WITHIN_SAMPLES {
                        log::info!("stop: left {:.1} s of call audio without speaker labels to save the call now", left as f32 / 16_000.0);
                        work.clear();
                        work.push_back(Work::Gap(left));
                        continue;
                    }
                }
                let pcm = match item {
                    Work::Pcm(pcm) => pcm,
                    Work::Gap(n) => {
                        // Score what came before the gap: the model keeps its speaker memory.
                        let tail = fe.flush();
                        let probs = step(&tail, true);
                        handle(probs, &recent, base, &mut frame_no);
                        // The gap has nobody in it, so the timeline stays on the call's clock.
                        let end = (base + recent.len() + n as usize) / 160;
                        let missing = end.saturating_sub(frame_no);
                        lock(&timeline).push_frames(&vec![0u8; missing]);
                        frame_no += missing;
                        fe = crate::nemotron::MelFrontend::default();
                        recent.clear();
                        base = frame_no * 160;
                        continue;
                    }
                };
                {
                    recent.extend(pcm.iter().copied());
                    // Keep ~20 s: enough for the frames still being scored.
                    // In one go, not one sample at a time (audit C.7).
                    if recent.len() > 16_000 * 20 {
                        let extra = recent.len() - 16_000 * 20;
                        recent.drain(..extra);
                        base += extra;
                    }
                    let mel = fe.push(&pcm);
                    if !mel.is_empty() {
                        let probs = step(&mel, false);
                        if !probs.is_empty() {
                            handle(probs, &recent, base, &mut frame_no);
                        }
                    }
                }
            }
        }
        if gone() {
            return;
        }
        let tail = fe.flush();
        let probs = step(&tail, true);
        handle(probs, &recent, base, &mut frame_no);
    })?)
}

#[cfg(test)]
mod tests {

    #[test]
    fn far_behind_audio_becomes_one_gap_up_to_the_fresh_audio() {
        use super::{drop_backlog, Feed, Work};
        use std::time::{Duration, Instant};
        let old = Instant::now().checked_sub(Duration::from_secs(40)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Feed::Audio(vec![0.0; 100], Some(old))).unwrap();
        tx.send(Feed::Gap(50)).unwrap();
        tx.send(Feed::Audio(vec![0.0; 7], Some(Instant::now()))).unwrap();
        tx.send(Feed::Audio(vec![0.0; 9], Some(Instant::now()))).unwrap();
        let work = drop_backlog(Feed::Audio(vec![0.0; 1_000], Some(old)), &rx);
        assert!(matches!(work.as_slice(), [Work::Gap(1_150), Work::Pcm(p)] if p.len() == 7));
        // The rest waits in the queue.
        assert!(matches!(rx.try_recv(), Ok(Feed::Audio(p, _)) if p.len() == 9));
        // Recent audio, and file audio (no capture time), go straight through.
        assert!(matches!(drop_backlog(Feed::Audio(vec![0.0; 3], Some(Instant::now())), &rx).as_slice(), [Work::Pcm(_)]));
        assert!(matches!(drop_backlog(Feed::Audio(vec![0.0; 3], None), &rx).as_slice(), [Work::Pcm(_)]));
    }

    #[test]
    fn at_stop_a_little_audio_is_finished_and_a_backlog_is_left_unlabelled() {
        let (tx, rx) = std::sync::mpsc::channel();
        // 2 s waiting: worked through, in order.
        tx.send(Feed::Audio(vec![0.0; 16_000], None)).unwrap();
        tx.send(Feed::Gap(160)).unwrap();
        let work = finish_backlog(Feed::Audio(vec![0.0; 15_840], None), &rx);
        assert!(matches!(work.as_slice(), [Work::Pcm(a), Work::Pcm(b), Work::Gap(160)] if a.len() == 15_840 && b.len() == 16_000));
        // 20 s waiting: one gap, nothing to process, so the call is saved at once.
        for _ in 0..19 {
            tx.send(Feed::Audio(vec![0.0; 16_000], Some(Instant::now()))).unwrap();
        }
        let work = finish_backlog(Feed::Audio(vec![0.0; 16_000], Some(Instant::now())), &rx);
        assert!(matches!(work.as_slice(), [Work::Gap(n)] if *n == 16_000 * 20));
        assert!(rx.try_recv().is_err(), "the whole backlog was taken");
    }

    use super::*;
    use crate::audio::Speaker;

    fn line(id: u64, start_ms: u64, end_ms: u64) -> TranscriptLine {
        TranscriptLine {
            id,
            speaker: Speaker::Client,
            text: "x".into(),
            start_ms,
            end_ms,
            latency_ms: 0,
            partial: false,
            voice: None,
            voice_pending: false,
            voice_update: false,
            voice_fixed: false,
            voice_shares: Vec::new(),
        }
    }

    #[test]
    fn timeline_labels_and_dominant_voice() {
        let mut t = SpeakerTimeline::default();
        // 1 s of voice 1, 0.5 s of nobody, 1 s of voice 2
        t.push_frames(&[vec![1u8; 100], vec![0; 50], vec![2; 100]].concat());
        assert_eq!(t.covered_ms(), 2_500);
        assert_eq!(t.voices(), 2);
        assert_eq!(t.dominant(0, 1_000), Some(1));
        assert_eq!(t.dominant(1_500, 2_500), Some(2));
        assert_eq!(t.dominant(1_000, 1_500), None, "nobody");
        assert_eq!(t.dominant(3_000, 4_000), None, "not diarized yet");
    }

    #[test]
    fn merged_voices_stay_merged_for_later_frames() {
        let mut t = SpeakerTimeline::default();
        t.push_frames(&[vec![1u8; 100], vec![3; 100]].concat());
        t.merge(3, 1);
        assert_eq!(t.dominant(1_000, 2_000), Some(1));
        t.push_frames(&vec![3u8; 100]);
        assert_eq!(t.dominant(2_000, 3_000), Some(1), "later frames of voice 3 too");
    }

    #[test]
    fn labeler_holds_lines_until_the_diarizer_catches_up() {
        let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
        let mut l = VoiceLabeler::new(timeline.clone());
        let t0 = Instant::now();
        let shown = l.push(line(7, 1_000, 3_000), t0);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].voice_pending && shown[0].voice.is_none());
        assert!(l.tick(t0).is_empty(), "still waiting");
        timeline.lock().unwrap().push_frames(&[vec![0u8; 50], vec![1; 300], vec![0; 250]].concat());
        let updates = l.tick(t0 + Duration::from_millis(100));
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].id, 7);
        assert_eq!(updates[0].voice, Some(1));
        assert!(updates[0].voice_update && !updates[0].voice_pending);
        // Covered from the start: labelled immediately.
        let now = l.push(line(8, 4_000, 5_000), t0);
        assert!(!now[0].voice_pending);
    }

    fn said(id: u64, start_ms: u64, end_ms: u64, text: &str) -> TranscriptLine {
        TranscriptLine { text: text.into(), ..line(id, start_ms, end_ms) }
    }

    #[test]
    fn sentences_split_on_end_punctuation() {
        assert_eq!(sentences("That's our pricing. Wait, does it include support? Yes!"), vec!["That's our pricing.", "Wait, does it include support?", "Yes!"]);
        assert_eq!(sentences("Version 3.5 is out"), vec!["Version 3.5 is out"], "no split inside a number");
        assert_eq!(sentences("  "), Vec::<&str>::new());
    }

    #[test]
    fn a_cut_in_becomes_its_own_line() {
        let mut t = SpeakerTimeline::default();
        // Voice 1 talks 3 s, then voice 2 cuts in for 2 s with no pause.
        t.push_frames(&[vec![1u8; 300], vec![2; 200]].concat());
        // Two sentences, text lengths roughly matching their durations (3:2).
        let l = said(5, 0, 5_000, "That is our pricing for the team plan. Wait, is support included?");
        let parts = split_by_voice(&l, &t);
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].id, parts[0].voice, parts[0].text.as_str()), (5, Some(1), "That is our pricing for the team plan."));
        assert_eq!((parts[1].voice, parts[1].text.as_str()), (Some(2), "Wait, is support included?"));
        assert_ne!(parts[1].id, 5, "the new part gets its own id");
        assert_eq!(parts[0].start_ms, 0);
        assert_eq!(parts[1].end_ms, 5_000);
        assert!(parts[0].end_ms <= parts[1].start_ms);
    }

    #[test]
    fn no_split_for_one_voice_or_a_short_reply() {
        let mut t = SpeakerTimeline::default();
        t.push_frames(&vec![1u8; 400]);
        let one = split_by_voice(&said(1, 0, 4_000, "First point here. Second point here."), &t);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].voice, Some(1));

        // Voice 2 says only a short "Right." (under a second): too short to split on.
        let mut t = SpeakerTimeline::default();
        t.push_frames(&[vec![1u8; 400], vec![2; 50]].concat());
        let l = said(2, 0, 4_500, "We sync every five minutes with no setup at all. Right.");
        let parts = split_by_voice(&l, &t);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].voice, Some(1));
        assert_eq!(parts[0].text, l.text);
    }

    #[test]
    fn shares_are_strongest_first() {
        let mut t = SpeakerTimeline::default();
        t.push_frames(&[vec![1u8; 25], vec![0; 50], vec![2; 75]].concat());
        assert_eq!(t.shares(0, 1_500), vec![(2, 0.75), (1, 0.25)]);
    }

    #[test]
    fn a_one_on_one_call_shows_lines_at_once_until_separation_is_on() {
        let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline { off: true, ..Default::default() }));
        let mut l = VoiceLabeler::new(timeline.clone());
        let t0 = Instant::now();
        let shown = l.push(line(1, 1_000, 2_000), t0);
        assert_eq!(shown.len(), 1);
        assert!(!shown[0].voice_pending && shown[0].voice.is_none(), "not held for a speaker");
        assert!(l.tick(t0 + LABEL_WAIT).is_empty() && l.flush().is_empty());
        // Turned on: lines wait for their speaker again.
        timeline.lock().unwrap().off = false;
        assert!(l.push(line(2, 3_000, 4_000), t0)[0].voice_pending);
    }

    #[test]
    fn labeler_gives_up_after_the_wait_and_flushes_at_the_end() {
        let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
        let mut l = VoiceLabeler::new(timeline);
        let t0 = Instant::now();
        l.push(line(1, 1_000, 2_000), t0);
        l.push(line(2, 3_000, 4_000), t0 + LABEL_WAIT);
        let late = l.tick(t0 + LABEL_WAIT);
        assert_eq!(late.iter().map(|x| x.id).collect::<Vec<_>>(), vec![1]);
        assert!(late[0].voice.is_none() && late[0].voice_update);
        assert_eq!(l.flush().len(), 1);
    }

    #[test]
    fn attendees_come_from_the_brief() {
        let md = "# BofA\n## Context\n- not a person\n## Attendees\n- Jane Doe, CTO: cares about security\n- Marc Dupont, Head of AppSec\n\n## Pain points\n- slow scans\n";
        assert_eq!(attendees(md), vec!["Jane Doe, CTO: cares about security", "Marc Dupont, Head of AppSec"]);
        assert!(attendees("# X\n## Attendees\n- [Name], [role]: what they care about\n").is_empty(), "template placeholders are skipped");
    }

    #[test]
    fn introductions_are_recognised() {
        assert_eq!(detect_intro("Hi everyone, I'm Marc from Acme.").as_deref(), Some("Marc"));
        assert_eq!(detect_intro("My name is Jane Doe, CTO at BofA").as_deref(), Some("Jane Doe"));
        assert_eq!(detect_intro("So yeah, this is Priya speaking").as_deref(), Some("Priya"));
        assert_eq!(detect_intro("Bonjour, je m'appelle Claire et je gère la sécurité").as_deref(), Some("Claire"));
        assert_eq!(detect_intro("Hola, soy Lucía, del equipo de plataforma").as_deref(), Some("Lucía"));
        assert_eq!(detect_intro("I'm not sure that works for us"), None);
        assert_eq!(detect_intro("I'm sorry, I'm Going to share"), None);
        assert_eq!(detect_intro("This is the context plate"), None);
        assert_eq!(detect_intro("Je suis responsable de la sécurité"), None);
        assert_eq!(detect_intro("Soy muy de datos"), None);
        assert_eq!(detect_intro("Okay, Tim is here"), None);
    }

    #[test]
    fn attendees_give_the_full_name() {
        let a = vec!["Jane Doe, CTO: wants one risk view".to_string(), "Marc Dupont (Head of AppSec)".to_string()];
        assert_eq!(match_attendee("Jane", &a).as_deref(), Some("Jane Doe"));
        assert_eq!(match_attendee("marc", &a).as_deref(), Some("Marc Dupont"));
        assert_eq!(match_attendee("Priya", &a), None);
    }

    #[test]
    fn same_name_means_same_person() {
        let mut names = SpeakerNames::new();
        names.insert(1, SpeakerInfo { name: "Marc".into(), side: Some(Side::Team), ..Default::default() });
        names.insert(5, SpeakerInfo { name: " marc ".into(), side: None, ..Default::default() });
        names.insert(3, SpeakerInfo { name: "Jane".into(), side: Some(Side::Client), ..Default::default() });
        assert_eq!(link_same_names(&mut names), vec![(5, 1)]);
        assert_eq!(names[&5].same_as, Some(1));
        assert_eq!(names[&5].side, Some(Side::Team), "side follows the main voice");
        assert_eq!(canonical(5, &names), 1);
        assert_eq!(prompt_label(5, &names), "Marc, our team");
        assert!(link_same_names(&mut names).is_empty(), "already merged");
        names.get_mut(&5).unwrap().name = "Tom".into();
        link_same_names(&mut names);
        assert_eq!(names[&5].same_as, None, "renamed: no longer merged");

        let mut t = SpeakerTimeline::default();
        t.push_frames(&[vec![1u8; 400], vec![0; 100], vec![2; 400]].concat());
        t.merge(2, 1);
        assert_eq!(t.dominant(5_000, 9_000), Some(1));
    }

    #[test]
    fn ghost_voices_fold_into_the_person_they_sound_like() {
        let mut t = SpeakerTimeline::default();
        // Voice 1 talks 10 s, voice 3 (a ghost) 1 s, voice 2 (someone else) 2 s.
        t.push_frames(&[vec![1u8; 1000], vec![3; 100], vec![2; 200]].concat());
        let a = crate::voiceprint::normalize(vec![1.0, 0.1, 0.0]);
        let a_again = crate::voiceprint::normalize(vec![0.9, 0.2, 0.05]);
        let b = crate::voiceprint::normalize(vec![0.0, 0.2, 1.0]);
        let prints: HashMap<u8, Vec<f32>> = [(1, a), (2, b.clone())].into();
        assert_eq!(ghost_merge(3, &a_again, &prints, &t), Some((3, 1)));
        // A different person is never merged, however little they spoke.
        let c = crate::voiceprint::normalize(vec![0.1, 1.0, 0.0]);
        assert_eq!(ghost_merge(3, &c, &prints, &t), None);
        // The voice heard more is kept, whichever voiceprint came last.
        let prints: HashMap<u8, Vec<f32>> = [(3, a_again.clone())].into();
        assert_eq!(ghost_merge(1, &a_again, &prints, &t), Some((3, 1)));
        // A real person who sounds close to a colleague but has spoken a while is never merged.
        let mut t2 = SpeakerTimeline::default();
        t2.push_frames(&[vec![1u8; 30_000], vec![2; 16_000]].concat());
        let prints: HashMap<u8, Vec<f32>> = [(1, a_again.clone())].into();
        assert_eq!(ghost_merge(2, &a_again, &prints, &t2), None, "160 s of speech is not a ghost");
        assert_eq!(t.speech_ms(1), 10_000);
        t.merge(3, 1);
        assert_eq!(t.speech_ms(1), 11_000);
    }

    #[test]
    fn auto_merged_voices_stay_merged_until_unnamed() {
        let mut names = SpeakerNames::new();
        names.insert(1, SpeakerInfo { name: "Marc".into(), ..Default::default() });
        names.insert(4, SpeakerInfo { same_as: Some(1), auto_merged: true, ..Default::default() });
        link_same_names(&mut names);
        assert_eq!(canonical(4, &names), 1, "an unnamed ghost keeps its link");
        names.insert(5, SpeakerInfo { same_as: Some(1), ..Default::default() });
        link_same_names(&mut names);
        assert_eq!(canonical(5, &names), 5, "a manual link without a name is cleared as before");
    }

    #[test]
    fn prompt_labels_use_names_and_sides() {
        let mut names = SpeakerNames::new();
        names.insert(1, SpeakerInfo { name: "Marc".into(), side: Some(Side::Team), ..Default::default() });
        names.insert(2, SpeakerInfo { name: "".into(), side: Some(Side::Client), ..Default::default() });
        assert_eq!(prompt_label(1, &names), "Marc, our team");
        assert_eq!(prompt_label(2, &names), "Speaker 2, client");
        assert_eq!(prompt_label(3, &names), "Speaker 3");
    }
}

/// Introductions found in real recordings (APARTEE_DATA=<data dir>), to check for false hits.
#[cfg(test)]
#[test]
#[ignore]
fn intros_in_real_recordings() {
    let root = std::path::PathBuf::from(std::env::var("APARTEE_DATA").unwrap());
    let store = crate::store::Store::new(root);
    let (mut lines, mut hits) = (0, 0);
    for p in store.list_projects() {
        for m in store.list_recordings(&p.project.id).unwrap_or_default() {
            for l in store.transcript(&p.project.id, &m.id) {
                lines += 1;
                if let Some(n) = detect_intro(&l.text) {
                    hits += 1;
                    eprintln!("{n:<16} <- [{:?}] {}", l.voice, &l.text[..l.text.len().min(120)]);
                }
            }
        }
    }
    eprintln!("{hits} introductions in {lines} lines");
}

/// Speaker benchmark on a real meeting with known speakers (AMI corpus):
///   APARTEE_TEST_MODELS=<models dir> APARTEE_AMI=<dir with X.wav and X.rttm> APARTEE_AMI_ID=ES2004a
/// Scores each real turn (>= 1 s): did it get the voice that stands for that person?
#[cfg(test)]
pub mod bench {
    use super::*;

    pub struct Turn {
        pub start_ms: u64,
        pub end_ms: u64,
        pub who: String,
    }

    pub fn read_rttm(path: &Path) -> Vec<Turn> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                let start: f64 = f.get(3)?.parse().ok()?;
                let dur: f64 = f.get(4)?.parse().ok()?;
                Some(Turn { start_ms: (start * 1000.0) as u64, end_ms: ((start + dur) * 1000.0) as u64, who: f.get(7)?.to_string() })
            })
            .collect()
    }

    pub fn read_wav16(path: &Path) -> Vec<f32> {
        let mut r = hound::WavReader::open(path).unwrap();
        assert_eq!(r.spec().sample_rate, 16_000);
        r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect()
    }

    /// Turns without anyone else speaking at the same time, at least 1 s long.
    pub fn clean_turns(turns: &[Turn]) -> Vec<&Turn> {
        turns
            .iter()
            .filter(|t| t.end_ms - t.start_ms >= 1_000)
            .filter(|t| !turns.iter().any(|o| o.who != t.who && o.start_ms < t.end_ms && o.end_ms > t.start_ms))
            .collect()
    }

    /// Accuracy of `label(turn) -> voice`, with each voice standing for the person
    /// it was most often given to. Prints the confusion and gender mix-ups.
    pub fn score(name: &str, turns: &[&Turn], label: impl Fn(&Turn) -> Option<u8>) -> f64 {
        let mut counts: HashMap<(u8, String), u64> = HashMap::new();
        let labels: Vec<Option<u8>> = turns.iter().map(|t| label(t)).collect();
        for (t, l) in turns.iter().zip(&labels) {
            if let Some(v) = l {
                *counts.entry((*v, t.who.clone())).or_default() += t.end_ms - t.start_ms;
            }
        }
        let mut person_of: HashMap<u8, String> = HashMap::new();
        for ((v, who), ms) in &counts {
            let best = person_of.get(v).map(|w| counts[&(*v, w.clone())]).unwrap_or(0);
            if *ms > best {
                person_of.insert(*v, who.clone());
            }
        }
        let (mut right, mut wrong, mut none, mut gender) = (0u64, 0u64, 0u64, 0u64);
        for (t, l) in turns.iter().zip(&labels) {
            let d = t.end_ms - t.start_ms;
            match l.and_then(|v| person_of.get(&v)) {
                Some(p) if *p == t.who => right += d,
                Some(p) => {
                    wrong += d;
                    if p.chars().next() != t.who.chars().next() {
                        gender += d;
                    }
                }
                None => none += d,
            }
        }
        let total = (right + wrong + none).max(1) as f64;
        let voices: std::collections::HashSet<u8> = labels.iter().flatten().copied().collect();
        eprintln!(
            "{name:<28} right {:>5.1}% · wrong {:>5.1}% (man/woman mix-ups {:>4.1}%) · unlabelled {:>4.1}% · {} voices for 4 people",
            right as f64 * 100.0 / total,
            wrong as f64 * 100.0 / total,
            gender as f64 * 100.0 / total,
            none as f64 * 100.0 / total,
            voices.len()
        );
        let mut people: Vec<&String> = turns.iter().map(|t| &t.who).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        people.sort();
        for p in people {
            let mut row: Vec<(u8, u64)> = counts.iter().filter(|((_, w), _)| w == p).map(|((v, _), ms)| (*v, *ms)).collect();
            row.sort_by(|a, b| b.1.cmp(&a.1));
            eprintln!("    {p}: {}", row.iter().take(4).map(|(v, ms)| format!("voice {v} {}s", ms / 1000)).collect::<Vec<_>>().join(", "));
        }
        right as f64 / total
    }
}

/// The live speaker thread (streaming model + voiceprints) on the AMI meeting:
///   APARTEE_N3D=<model.onnx> APARTEE_CAMPP=<model.onnx> APARTEE_AMI=<dir>
#[cfg(test)]
#[test]
#[ignore]
fn live_pipeline_benchmark() {
    use bench::*;
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_AMI").unwrap());
    let pcm = read_wav16(&dir.join("ES2004a.wav"));
    let turns = read_rttm(&dir.join("ES2004a.rttm"));
    let clean = clean_turns(&turns);
    let engine = Engine::load(Path::new(&std::env::var("APARTEE_N3D").unwrap()), Some(Path::new(&std::env::var("APARTEE_CAMPP").unwrap()))).unwrap();
    let engine: SharedDiarizer = Arc::new(Mutex::new(Some(engine)));
    let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
    let prints: SharedVoiceprints = Arc::new(Mutex::new(HashMap::new()));
    let updates = Arc::new(Mutex::new(0usize));
    let u = updates.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let t = Instant::now();
    let h = spawn(engine, timeline.clone(), prints.clone(), Arc::new(move |_| *u.lock().unwrap() += 1), Arc::new(|_, _| {}), rx).unwrap();
    for c in pcm.chunks(16_00) {
        tx.send(Feed::Audio(c.to_vec(), None)).unwrap();
    }
    drop(tx);
    h.join().unwrap();
    eprintln!("{:.0} s of audio in {:.1?} · {} voiceprint updates", pcm.len() as f64 / 16_000.0, t.elapsed(), updates.lock().unwrap());
    let tl = timeline.lock().unwrap();
    score("Live pipeline", &clean, |t| tl.dominant(t.start_ms, t.end_ms));
    let p = prints.lock().unwrap();
    let mut voices: Vec<_> = p.keys().copied().collect();
    voices.sort();
    for &a in &voices {
        let row: Vec<String> = voices.iter().map(|b| format!("{:+.2}", crate::voiceprint::cosine(&p[&a], &p[b]))).collect();
        eprintln!("  voice {a}: {}", row.join(" "));
    }
}

/// The live speaker thread on any recording with known speaker turns:
///   APARTEE_TEST_MODELS=<models dir> APARTEE_WAV=<16 kHz wav> APARTEE_RTTM=<turns>
#[cfg(test)]
#[test]
#[ignore]
fn call_speakers_benchmark() {
    use bench::*;
    let models = std::path::PathBuf::from(std::env::var("APARTEE_TEST_MODELS").unwrap());
    let pcm = read_wav16(Path::new(&std::env::var("APARTEE_WAV").unwrap()));
    let turns = read_rttm(Path::new(&std::env::var("APARTEE_RTTM").unwrap()));
    let clean = clean_turns(&turns);
    let engine = Engine::load(
        &crate::models::model_path(&models, &crate::models::SPEAKER_MODELS[0]),
        Some(&crate::models::model_path(&models, &crate::models::SPEAKER_MODELS[1])),
    )
    .unwrap();
    let engine: SharedDiarizer = Arc::new(Mutex::new(Some(engine)));
    let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
    let prints: SharedVoiceprints = Arc::new(Mutex::new(HashMap::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    let t = Instant::now();
    let h = spawn(engine, timeline.clone(), prints.clone(), Arc::new(|_| {}), Arc::new(|f, t| eprintln!("merged voice {f} into {t}")), rx).unwrap();
    for c in pcm.chunks(1_600) {
        tx.send(Feed::Audio(c.to_vec(), None)).unwrap();
    }
    drop(tx);
    h.join().unwrap();
    eprintln!("{:.0} s of audio in {:.1?}", pcm.len() as f64 / 16_000.0, t.elapsed());
    let tl = timeline.lock().unwrap();
    score("Live pipeline", &clean, |t| tl.dominant(t.start_ms, t.end_ms));
    let p = prints.lock().unwrap();
    let mut voices: Vec<_> = p.keys().copied().collect();
    voices.sort();
    for &a in &voices {
        let row: Vec<String> = voices.iter().map(|b| format!("{b}:{:+.2}", crate::voiceprint::cosine(&p[&a], &p[b]))).collect();
        eprintln!("  voice {a} ({} s): {}", tl.speech_ms(a) / 1000, row.join(" "));
    }
}


/// A 1-on-1 call turned to speaker separation mid-call: the first 40 s never reach it (one
/// gap), the model loads only then, and the timeline stays on the call's clock with the voices
/// found after. APARTEE_TEST_MODELS=<models dir> APARTEE_WAV=<16 kHz wav, two voices, 60 s+>
#[cfg(test)]
#[test]
#[ignore]
fn separation_turned_on_mid_call_keeps_the_clock() {
    use bench::*;
    let models = std::path::PathBuf::from(std::env::var("APARTEE_TEST_MODELS").unwrap());
    let pcm = read_wav16(Path::new(&std::env::var("APARTEE_WAV").unwrap()));
    let engine: SharedDiarizer = Arc::new(Mutex::new(None));
    let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
    let (tx, rx) = std::sync::mpsc::channel();
    let h = spawn(engine.clone(), timeline.clone(), Arc::new(Mutex::new(HashMap::new())), Arc::new(|_| {}), Arc::new(|_, _| {}), rx).unwrap();
    let on_at = 16_000 * 40;
    tx.send(Feed::Gap(on_at as u64)).unwrap();
    // The model loads after the switch, as in the app.
    *engine.lock().unwrap() = Some(Engine::load(&crate::models::model_path(&models, &crate::models::SPEAKER_MODELS[0]), None).unwrap());
    for c in pcm[on_at..].chunks(1_600) {
        tx.send(Feed::Audio(c.to_vec(), None)).unwrap();
    }
    drop(tx);
    h.join().unwrap();
    let frames = timeline.lock().unwrap().frames.clone();
    let speech_after = frames[on_at / 160..].iter().filter(|&&l| l != 0).count();
    eprintln!("frames {} · audio {} · speech frames after the switch {}", frames.len(), pcm.len() / 160, speech_after);
    assert!(frames.len().abs_diff(pcm.len() / 160) <= 10, "timeline off the call's clock");
    assert!(frames[..on_at / 160].iter().all(|&l| l == 0), "voices before the switch");
    assert!(speech_after > (pcm.len() - on_at) / 160 / 3, "voices found after the switch");
}

/// A gap (audio dropped because the Mac fell behind) keeps the timeline on the
/// call's clock and the speakers' identities after it:
///   APARTEE_TEST_MODELS=<models dir> APARTEE_WAV=<16 kHz wav, two voices, 60 s+>
#[cfg(test)]
#[test]
#[ignore]
fn gap_keeps_timeline_and_voices() {
    use bench::*;
    let models = std::path::PathBuf::from(std::env::var("APARTEE_TEST_MODELS").unwrap());
    let pcm = read_wav16(Path::new(&std::env::var("APARTEE_WAV").unwrap()));
    let run = |gap: Option<(usize, usize)>| -> Vec<u8> {
        let engine = Engine::load(&crate::models::model_path(&models, &crate::models::SPEAKER_MODELS[0]), None).unwrap();
        let engine: SharedDiarizer = Arc::new(Mutex::new(Some(engine)));
        let timeline: SharedTimeline = Arc::new(Mutex::new(SpeakerTimeline::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        let h = spawn(engine, timeline.clone(), Arc::new(Mutex::new(HashMap::new())), Arc::new(|_| {}), Arc::new(|_, _| {}), rx).unwrap();
        let mut at = 0;
        for c in pcm.chunks(1_600) {
            match gap {
                Some((a, b)) if at >= a && at < b => {
                    tx.send(Feed::Gap(c.len() as u64)).unwrap();
                }
                _ => tx.send(Feed::Audio(c.to_vec(), None)).unwrap(),
            }
            at += c.len();
        }
        drop(tx);
        h.join().unwrap();
        let frames = timeline.lock().unwrap().frames.clone();
        frames
    };
    let (a, b) = (16_000 * 30, 16_000 * 50);
    let full = run(None);
    let gapped = run(Some((a, b)));
    eprintln!("frames: full {} · with gap {} · audio {}", full.len(), gapped.len(), pcm.len() / 160);
    assert!(full.len().abs_diff(gapped.len()) <= 10, "timeline length moved");
    let inside = &gapped[a / 160 + 50..b / 160 - 50];
    assert!(inside.iter().all(|&l| l == 0), "speech inside the gap");
    // After the gap (and a few seconds to settle), the same voices keep the same numbers.
    let from = b / 160 + 500;
    let both: Vec<(u8, u8)> = full[from..].iter().zip(&gapped[from..]).filter(|(x, y)| **x != 0 && **y != 0).map(|(x, y)| (*x, *y)).collect();
    let same = both.iter().filter(|(x, y)| x == y).count() as f64 / both.len().max(1) as f64;
    let voices = |v: &[u8]| { let mut s: Vec<u8> = v.iter().copied().filter(|&l| l != 0).collect(); s.sort(); s.dedup(); s };
    eprintln!("voices full {:?} · with gap {:?} · same label after the gap: {:.1}% of {} frames", voices(&full), voices(&gapped), same * 100.0, both.len());
    assert!(same >= 0.9);
}
