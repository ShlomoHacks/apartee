//! Context check of speaker labels, during the call.
//!
//! The audio decides who said each line (see `speakers`). Most lines are
//! clearly one voice and are left alone. A line is "unsure" when no voice
//! clearly owns its audio, typically when someone cut in. Unsure lines are
//! sent, in small batches with a few lines around them, to the copilot's model
//! with one narrow question: does what was said show it came from another of
//! the voices heard in it? Answers are checked before use: only voices heard
//! during that line, never the salesperson's own ("Me", from the microphone,
//! always right). A changed line comes back marked `voice_fixed`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::audio::Speaker;
use crate::copilot::{anthropic, Provider};
use crate::listen::TranscriptLine;
use crate::speakers::{canonical, Side, SpeakerNames};

pub const PROMPT_VERSION: &str = "speaker-check-v1";

/// Below this share of the line's audio, the labelled voice is not sure.
const UNSURE_SHARE: f32 = 0.75;
/// A second voice with at least this share also makes the line unsure.
const RIVAL_SHARE: f32 = 0.2;
/// Voices under this share of a line are not candidates for it.
const CANDIDATE_SHARE: f32 = 0.1;
/// Very short lines ("Yes.", "OK") carry too little meaning to judge.
const MIN_WORDS: usize = 3;
/// Check at most this often, unless a batch fills up first.
const CHECK_EVERY: Duration = Duration::from_secs(45);
const BATCH_FULL: usize = 6;
/// An unsure line waits for this many later lines (what follows is the best evidence).
const LINES_AFTER: usize = 2;
/// Lines shown before the first unsure one, and the cap on one request.
const CONTEXT_BEFORE: usize = 4;
const MAX_LINES: usize = 40;
/// Lines kept in memory.
const KEEP: usize = 300;
const MAX_TOKENS: u32 = 150;

/// Voices that could have said the line (enough of its audio).
fn candidates(line: &TranscriptLine) -> Vec<u8> {
    line.voice_shares.iter().filter(|(_, s)| *s >= CANDIDATE_SHARE).map(|(v, _)| *v).collect()
}

/// A finished call-audio line whose audio does not clearly belong to one voice.
pub fn is_unsure(line: &TranscriptLine) -> bool {
    if line.speaker != Speaker::Client || line.partial || line.voice_pending || line.voice_fixed {
        return false;
    }
    if line.text.split_whitespace().count() < MIN_WORDS || candidates(line).len() < 2 {
        return false;
    }
    let top = line.voice_shares.first().map(|(_, s)| *s).unwrap_or(0.0);
    let second = line.voice_shares.get(1).map(|(_, s)| *s).unwrap_or(0.0);
    line.voice.is_none() || top < UNSURE_SHARE || second >= RIVAL_SHARE
}

fn voice_name(voice: u8, names: &SpeakerNames) -> String {
    let main = canonical(voice, names);
    match names.get(&main).filter(|i| !i.name.trim().is_empty()) {
        Some(info) => {
            let side = match info.side {
                Some(Side::Team) => ", our team",
                Some(Side::Client) => ", client",
                None => "",
            };
            format!("Voice {voice} ({}{side})", info.name.trim())
        }
        None => format!("Voice {voice}"),
    }
}

/// The request text, and which line each label ("L3") stands for.
fn build_request(lines: &[TranscriptLine], unsure: &HashSet<u64>, names: &SpeakerNames) -> (String, HashMap<String, u64>) {
    let mut text = String::from(
        "Transcript excerpt, oldest first. UNSURE lines: the audio could not tell clearly who said them; \"heard\" lists the voices detected during the line.\n\n",
    );
    let mut labels = HashMap::new();
    for (i, l) in lines.iter().enumerate() {
        let label = format!("L{}", i + 1);
        let who = match (l.speaker, l.voice) {
            (Speaker::Me, _) => "Me".to_string(),
            (_, Some(v)) => voice_name(v, names),
            (_, None) => "Unknown voice".to_string(),
        };
        if unsure.contains(&l.id) {
            let heard = l
                .voice_shares
                .iter()
                .filter(|(_, s)| *s >= CANDIDATE_SHARE)
                .map(|(v, s)| format!("Voice {v} {:.0}%", s * 100.0))
                .collect::<Vec<_>>()
                .join(", ");
            text.push_str(&format!("[{label}] {who} (UNSURE, heard: {heard}): {}\n", l.text));
        } else {
            text.push_str(&format!("[{label}] {who}: {}\n", l.text));
        }
        labels.insert(label, l.id);
    }
    (text, labels)
}

/// The model's fixes that pass the rules: an unsure line of this request,
/// a voice heard in it, and a real change. Returns (line id, new voice).
fn parse_fixes(reply: &str, labels: &HashMap<String, u64>, lines: &[TranscriptLine], unsure: &HashSet<u64>) -> Vec<(u64, u8)> {
    let (Some(a), Some(b)) = (reply.find('{'), reply.rfind('}')) else { return Vec::new() };
    let Ok(json) = serde_json::from_str::<Value>(&reply[a..=b.max(a)]) else { return Vec::new() };
    let Some(fixes) = json.get("fixes").and_then(Value::as_array) else { return Vec::new() };
    let mut out = Vec::new();
    for f in fixes {
        let (Some(label), Some(voice)) = (f.get("line").and_then(Value::as_str), f.get("voice").and_then(Value::as_u64)) else { continue };
        let Some(&id) = labels.get(label.trim()) else { continue };
        let Some(line) = lines.iter().find(|l| l.id == id) else { continue };
        let voice = voice as u8;
        if unsure.contains(&id) && line.voice != Some(voice) && candidates(line).contains(&voice) && !out.iter().any(|(i, _)| *i == id) {
            out.push((id, voice));
        }
    }
    out
}

/// Handle to the running check. It stops once every handle is dropped.
#[derive(Clone)]
pub struct SpeakerCheck {
    tx: UnboundedSender<TranscriptLine>,
}

impl SpeakerCheck {
    /// `names` gives the current voice names, `on_fix` gets each corrected
    /// line (`voice_update` + `voice_fixed`).
    pub fn start<N, F>(provider: Provider, names: N, on_fix: F) -> Self
    where
        N: Fn() -> SpeakerNames + Send + Sync + 'static,
        F: Fn(TranscriptLine) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(worker(provider, rx, names, on_fix));
        Self { tx }
    }

    /// Every final line, Me and Client (Me lines are context).
    pub fn push(&self, line: &TranscriptLine) {
        if !line.partial && !line.voice_pending && !line.voice_fixed {
            let _ = self.tx.send(line.clone());
        }
    }
}

/// Keep `lines` in call order, replacing a line that comes back (its speaker update).
fn upsert(lines: &mut VecDeque<TranscriptLine>, line: TranscriptLine) {
    if let Some(l) = lines.iter_mut().find(|l| l.id == line.id) {
        *l = line;
        return;
    }
    let at = lines.iter().rposition(|l| l.start_ms <= line.start_ms).map(|i| i + 1).unwrap_or(0);
    lines.insert(at, line);
    while lines.len() > KEEP {
        lines.pop_front();
    }
}

async fn worker<N, F>(provider: Provider, mut rx: UnboundedReceiver<TranscriptLine>, names: N, on_fix: F)
where
    N: Fn() -> SpeakerNames,
    F: Fn(TranscriptLine),
{
    let client = anthropic::http_client();
    let mut lines: VecDeque<TranscriptLine> = VecDeque::new();
    let mut waiting: Vec<u64> = Vec::new();
    let mut done: HashSet<u64> = HashSet::new();
    let mut last_check = Instant::now();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Some(line)) => {
                let id = line.id;
                let unsure = is_unsure(&line);
                upsert(&mut lines, line);
                if unsure && !done.contains(&id) && !waiting.contains(&id) {
                    waiting.push(id);
                }
                while let Ok(more) = rx.try_recv() {
                    let id = more.id;
                    let unsure = is_unsure(&more);
                    upsert(&mut lines, more);
                    if unsure && !done.contains(&id) && !waiting.contains(&id) {
                        waiting.push(id);
                    }
                }
            }
            // The call ended: stop (nothing is changed after the recording is saved).
            Ok(None) => break,
            Err(_) => {}
        }
        // Ready: enough has been said after it to judge.
        let ready: Vec<u64> = waiting
            .iter()
            .copied()
            .filter(|id| lines.iter().position(|l| l.id == *id).map(|i| lines.len() - 1 - i >= LINES_AFTER).unwrap_or(false))
            .collect();
        if ready.is_empty() || (ready.len() < BATCH_FULL && last_check.elapsed() < CHECK_EVERY) {
            continue;
        }
        last_check = Instant::now();
        waiting.retain(|id| !ready.contains(id));
        done.extend(ready.iter().copied());

        // The excerpt: from a few lines before the first ready line to the end, capped.
        let first = lines.iter().position(|l| ready.contains(&l.id)).unwrap_or(0);
        let from = first.saturating_sub(CONTEXT_BEFORE);
        let excerpt: Vec<TranscriptLine> = lines.iter().skip(from).take(MAX_LINES).cloned().collect();
        let unsure: HashSet<u64> = ready.iter().copied().filter(|id| excerpt.iter().any(|l| l.id == *id)).collect();
        if unsure.is_empty() {
            continue;
        }
        let (request, labels) = build_request(&excerpt, &unsure, &names());
        let started = Instant::now();
        let fixes = match provider.complete(&client, crate::prompts::Task::SpeakerCheck, &request, MAX_TOKENS).await {
            Ok(reply) => {
                let fixes = parse_fixes(&reply, &labels, &excerpt, &unsure);
                log::info!(
                    "speaker check ({PROMPT_VERSION}): {} unsure of {} lines, {} fixed in {} ms",
                    unsure.len(),
                    excerpt.len(),
                    fixes.len(),
                    started.elapsed().as_millis()
                );
                fixes
            }
            Err(e) => {
                log::warn!("speaker check failed: {e:#}");
                Vec::new()
            }
        };
        for (id, voice) in fixes {
            if let Some(l) = lines.iter_mut().find(|l| l.id == id) {
                l.voice = Some(voice);
                l.voice_fixed = true;
                let mut out = l.clone();
                out.voice_update = true;
                on_fix(out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u64, speaker: Speaker, voice: Option<u8>, shares: &[(u8, f32)], text: &str) -> TranscriptLine {
        TranscriptLine {
            id,
            speaker,
            text: text.into(),
            start_ms: id * 1_000,
            end_ms: id * 1_000 + 900,
            latency_ms: 0,
            partial: false,
            voice,
            voice_pending: false,
            voice_update: false,
            voice_fixed: false,
            voice_shares: shares.to_vec(),
        }
    }

    #[test]
    fn only_mixed_call_audio_lines_are_unsure() {
        let clear = line(1, Speaker::Client, Some(1), &[(1, 0.95), (2, 0.05)], "We use Salesforce today");
        let mixed = line(2, Speaker::Client, Some(1), &[(1, 0.6), (2, 0.4)], "Does it include support though");
        let rival = line(3, Speaker::Client, Some(1), &[(1, 0.78), (2, 0.22)], "And what about the pricing");
        let short = line(4, Speaker::Client, Some(1), &[(1, 0.5), (2, 0.5)], "Yes, sure");
        let me = line(5, Speaker::Me, None, &[(1, 0.5), (2, 0.5)], "Let me show you that part");
        assert!(!is_unsure(&clear));
        assert!(is_unsure(&mixed));
        assert!(is_unsure(&rival));
        assert!(!is_unsure(&short), "too short to judge");
        assert!(!is_unsure(&me), "the microphone is always right");
    }

    #[test]
    fn the_request_marks_unsure_lines_with_what_was_heard() {
        let lines = vec![
            line(1, Speaker::Client, Some(2), &[(2, 1.0)], "Can you show us the dashboard?"),
            line(2, Speaker::Me, None, &[], "Sure, here it is."),
            line(3, Speaker::Client, Some(2), &[(2, 0.6), (1, 0.4)], "Thanks Marc, and can it export to Excel?"),
        ];
        let mut names = SpeakerNames::new();
        names.insert(1, crate::speakers::SpeakerInfo { name: "Marc".into(), side: Some(Side::Client), ..Default::default() });
        let unsure: HashSet<u64> = [3].into();
        let (text, labels) = build_request(&lines, &unsure, &names);
        assert!(text.contains("[L1] Voice 2: Can you show us"));
        assert!(text.contains("[L2] Me: Sure"));
        assert!(text.contains("[L3] Voice 2 (UNSURE, heard: Voice 2 60%, Voice 1 40%): Thanks Marc"));
        assert_eq!(labels["L3"], 3);
    }

    #[test]
    fn fixes_are_checked_against_the_rules() {
        let lines = vec![
            line(1, Speaker::Client, Some(1), &[(1, 0.6), (2, 0.4)], "unsure line one here"),
            line(2, Speaker::Client, Some(2), &[(2, 1.0)], "a sure line here"),
            line(3, Speaker::Client, Some(1), &[(1, 0.7), (3, 0.3)], "unsure line three here"),
        ];
        let labels: HashMap<String, u64> = [("L1".to_string(), 1), ("L2".to_string(), 2), ("L3".to_string(), 3)].into();
        let unsure: HashSet<u64> = [1, 3].into();
        let reply = r#"Here you go: {"fixes":[{"line":"L1","voice":2},{"line":"L2","voice":1},{"line":"L3","voice":4},{"line":"L3","voice":1},{"line":"L9","voice":2}]}"#;
        // L1 -> 2 is valid; L2 was not unsure; L3 -> 4 was not heard; L3 -> 1 is no change; L9 does not exist.
        assert_eq!(parse_fixes(reply, &labels, &lines, &unsure), vec![(1, 2)]);
        assert!(parse_fixes("no json", &labels, &lines, &unsure).is_empty());
        assert!(parse_fixes(r#"{"fixes":[]}"#, &labels, &lines, &unsure).is_empty());
    }
}
