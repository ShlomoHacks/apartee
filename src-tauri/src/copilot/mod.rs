//! The live copilot. One streamed call decides whether the client asked
//! something, answers from the knowledge base, and reports which checklist
//! items were just covered. Older conversation is kept as a rolling summary.

pub mod anthropic;
pub mod openai;
pub mod kb;
pub mod trial;
pub mod prompt;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod eval;
#[cfg(test)]
mod eval_export;
#[cfg(test)]
mod replay;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::audio::Speaker;
use crate::checklist::{ItemKind, ItemState, LiveChecklist};
use crate::speakers::{self, Side, SpeakerNames};
use crate::listen::TranscriptLine;
use prompt::{AnswerParser, Ask, ContextLine, MessageParts, Parsed};

/// Transcript context sent with each call.
const WINDOW_MS: u64 = 3 * 60 * 1000;
const WINDOW_MAX_LINES: usize = 40;
const REMEMBERED_QUESTIONS: usize = 6;
/// "Help me now" looks at this much of the call.
const HELP_WINDOW_MS: u64 = 60_000;
/// Checklist-only checks (on the salesperson's speech) at most this often.
const CHECKLIST_EVERY: Duration = Duration::from_secs(60);
/// Summarise dropped lines once they add up to this much text.
const SUMMARY_AFTER_CHARS: usize = 1_500;
/// Recent lines used to pick knowledge-base sections.
const KB_QUERY_LINES: usize = 8;
/// With team members named, a client line waits this long for its speaker
/// before the copilot decides, so a colleague's question is not answered.
const VOICE_WAIT: Duration = Duration::from_millis(6_000);

/// One request per prospect turn (CTO audit, 17 Nov 2026): on a real call 10 of 21
/// questions reached the AI cut into several lines, each judged alone. With `turns` on,
/// the prospect's finished lines wait until the prospect stops, then go as one request.
/// After a finished line, this long without the prospect's next words ends the turn
/// (the line itself closed 0.65 to 1.2 s after its last word).
const TURN_QUIET: Duration = Duration::from_millis(600);
/// While the prospect's next line is being spoken (a draft was seen), the turn stays
/// open this long after the latest draft: the finished line follows within 1.2 s.
const TURN_SPEAKING: Duration = Duration::from_millis(1_500);
/// A turn never waits longer than this after its first line: a long monologue (or a
/// voice detector kept busy by noise) is sent in parts.
const TURN_MAX: Duration = Duration::from_secs(20);

/// The prospect's finished lines waiting for the end of the turn (pure: time is given).
#[derive(Default)]
struct Turn {
    lines: Vec<TranscriptLine>,
    first_at: Option<Instant>,
    last_at: Option<Instant>,
    until: Option<Instant>,
}

impl Turn {
    fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// A finished prospect line.
    fn add(&mut self, line: TranscriptLine, now: Instant) {
        self.first_at.get_or_insert(now);
        self.last_at = Some(now);
        self.until = Some(now + TURN_QUIET);
        self.lines.push(line);
    }

    /// The prospect is still speaking (a draft of the next line).
    fn speaking(&mut self, now: Instant) {
        if !self.lines.is_empty() {
            self.until = Some(now + TURN_SPEAKING);
        }
    }

    /// The turn's lines once it is over (or `now` is forced: Help, or the rep answered),
    /// with how long the last line waited. Empty while the prospect goes on.
    fn take(&mut self, now: Instant, force: bool) -> (Vec<TranscriptLine>, Duration) {
        let due = force || self.until.is_some_and(|u| now >= u) || self.first_at.is_some_and(|f| now.duration_since(f) >= TURN_MAX);
        if self.lines.is_empty() || !due {
            return (Vec::new(), Duration::ZERO);
        }
        let waited = self.last_at.map(|l| now.duration_since(l)).unwrap_or_default();
        let lines = std::mem::take(&mut self.lines);
        self.clear();
        (lines, waited)
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
pub struct Suggestion {
    pub id: u64,
    pub question: String,
    /// What the salesperson says now, one or two spoken sentences (shown first in the Spoken style).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    pub bullets: Vec<String>,
    pub source: Option<String>,
    /// Prices, security, the roadmap or legal terms: a CHECK on it is always shown (mastery.rs).
    #[serde(default)]
    pub sensitive: bool,
    /// The cited source matches a heading of the company file.
    pub source_verified: bool,
    pub not_in_kb: bool,
    pub done: bool,
    /// From the end of the client's speech to the question appearing.
    pub latency_ms: u64,
    /// Asked for with "help me now".
    #[serde(default)]
    pub on_demand: bool,
    /// What the knowledge base does not confirm for the feature discussed.
    #[serde(default)]
    pub check: Option<String>,
    /// A code block from the knowledge base, shown only once the answer is done
    /// and the snippet is found word for word in the knowledge (card 3.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The model wrote a snippet that isn't in the knowledge: it was removed.
    #[serde(default)]
    pub code_removed: bool,
    /// A sentence or point stated a number found neither in the knowledge nor on the
    /// call: it was removed (the number check, card A.1).
    #[serde(default)]
    pub numbers_removed: bool,
    /// Cited mode: a sentence or point named no section of the knowledge: it was removed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsourced_removed: bool,
    /// The rep's 👍 / 👎 (build plan, card 3.1), saved with the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<Feedback>,
    /// When the card first appeared, in ms from the start of the recording (mastery.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_ms: Option<u64>,
    /// The rep knows this one: shown as a one-line chip (mastery.rs).
    #[serde(default)]
    pub quiet: bool,
    /// Known before, but the documented answer has changed since: shown in full.
    #[serde(default)]
    pub changed: bool,
    /// Worked out but not shown during the call: the rep chose answers on request (display.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// The answer comes from a saved answer you wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<Approved>,
    /// The check after the call (answer_check.rs): what the knowledge backs of this card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<crate::answer_check::Check>,
}

/// A card built from a saved answer (answer accuracy audit, step 3).
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct Approved {
    /// The saved answer word for word, when it is short enough to read at a glance: the
    /// card shows it in place of the AI's wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// When it was written (ms).
    pub at: u64,
}

/// A saved answer as the copilot knows it, to recognise a card built from one.
#[derive(Debug, Clone)]
pub struct SavedAnswer {
    pub question: String,
    pub answer: String,
    pub at: u64,
}

/// A saved answer no longer than this shows word for word on the card (unless the rep chose
/// saved answers in full: display.rs).
pub const APPROVED_VERBATIM_CHARS: usize = 400;

/// A paragraph after a saved answer's words, other wordings of its question for matching:
/// never said to the prospect, so never on the card.
const ALSO_ASKED_AS: &str = "Also asked as:";

/// A saved answer's words as the card shows them: without the "Also asked as" paragraph (pure).
pub fn saved_answer_words(answer: &str) -> String {
    answer
        .trim()
        .split("\n\n")
        .filter(|p| !p.trim_start().starts_with(ALSO_ASKED_AS))
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

/// Shorter than this, a SOURCE or a saved question is too vague to match by containment.
const MIN_LOOSE_MATCH: usize = 12;

/// The saved answer a SOURCE names (pure). The AI doesn't always copy the heading exactly:
/// "Learned answers > How do you prioritize?", or the question with words added or cut. So,
/// in order: the same question; else the longest saved question the source contains, whole
/// words; else the one saved question that contains the source. "Learned answers" alone, or
/// a source that fits several questions, names none.
fn saved_for<'a>(source: &str, saved: &'a [SavedAnswer]) -> Option<&'a SavedAnswer> {
    let learned = prompt::norm(crate::knowledge::LEARNED_HEADING);
    let mut wanted = prompt::norm(source);
    if let Some(rest) = wanted.strip_prefix(&learned) {
        wanted = rest.trim().to_string();
    }
    if wanted.is_empty() {
        return None;
    }
    let questions: Vec<(String, &SavedAnswer)> = saved.iter().map(|s| (prompt::norm(&s.question), s)).filter(|(q, _)| !q.is_empty()).collect();
    if let Some((_, s)) = questions.iter().find(|(q, _)| *q == wanted) {
        return Some(s);
    }
    let padded = format!(" {wanted} ");
    if let Some((_, s)) = questions.iter().filter(|(q, _)| q.len() >= MIN_LOOSE_MATCH && padded.contains(&format!(" {q} "))).max_by_key(|(q, _)| q.len()) {
        return Some(s);
    }
    if wanted.len() < MIN_LOOSE_MATCH {
        return None;
    }
    let mut within = questions.iter().filter(|(q, _)| format!(" {q} ").contains(&padded));
    match (within.next(), within.next()) {
        (Some((_, s)), None) => Some(s),
        _ => None,
    }
}

/// The most characters of saved questions sent with each request (cached with the knowledge).
const SAVED_BLOCK_CHARS: usize = 24_000;

/// A saved answer's question and its other wordings as written (pure).
fn wordings_as_written(s: &SavedAnswer) -> (String, Vec<String>) {
    let also = s.answer.split("\n\n").find_map(|p| p.trim_start().strip_prefix(ALSO_ASKED_AS)).unwrap_or("");
    let others = also.trim().trim_end_matches('.').split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
    (s.question.trim().to_string(), others)
}

/// What the model gets first (pure): every saved answer in date, numbered by its place in
/// `saved` ([S1] is saved[0]), with its question and other wordings, so it can say which one
/// a question is (`SAVED: S4`) however it is worded. Only the questions: the answers' words
/// stay in the knowledge. Past `SAVED_BLOCK_CHARS`, the other wordings are left out, then the
/// last questions. Empty when there are none.
pub fn saved_block(saved: &[SavedAnswer]) -> String {
    let in_date = |s: &&(usize, &SavedAnswer)| !saved_answer_words(&s.1.answer).is_empty();
    let listed: Vec<(usize, &SavedAnswer)> = saved.iter().enumerate().collect();
    let listed: Vec<&(usize, &SavedAnswer)> = listed.iter().filter(in_date).collect();
    if listed.is_empty() {
        return String::new();
    }
    let build = |with_others: bool| {
        let mut out = String::from("<saved_answers>\n");
        for (i, s) in &listed {
            let (q, others) = wordings_as_written(s);
            let line = if with_others && !others.is_empty() { format!("[S{}] {q} (also asked as: {})\n", i + 1, others.join("; ")) } else { format!("[S{}] {q}\n", i + 1) };
            if out.len() + line.len() > SAVED_BLOCK_CHARS {
                break;
            }
            out.push_str(&line);
        }
        out.push_str("</saved_answers>");
        out
    };
    let full = build(true);
    if full.len() < SAVED_BLOCK_CHARS - 100 { full } else { build(false) }
}

/// The knowledge block with the saved questions first (pure).
pub fn with_saved(kb_block: &str, saved: &[SavedAnswer]) -> String {
    let block = saved_block(saved);
    if block.is_empty() { kb_block.to_string() } else { format!("{block}\n\n{kb_block}") }
}

/// An answer that named a saved answer (`SAVED: S4`) becomes that answer's words, in full,
/// with its question as the source; the model wrote nothing else (pure). A number that names
/// none becomes "Not in your knowledge" rather than a guess.
pub fn resolve_saved(mut a: prompt::Answer, saved: &[SavedAnswer]) -> prompt::Answer {
    let Some(n) = a.saved else { return a };
    match saved.get(n - 1).map(|s| (s, saved_answer_words(&s.answer))).filter(|(_, w)| !w.is_empty()) {
        Some((s, words)) => {
            if a.question.trim().is_empty() {
                a.question = s.question.clone();
            }
            a.say = Some(words);
            a.say_cites.clear();
            a.bullets.clear();
            a.bullet_cites.clear();
            a.check = None;
            a.code = None;
            a.not_in_kb = false;
            a.source = Some(s.question.clone());
        }
        None => {
            a.saved = None;
            a.not_in_kb = true;
            a.say = None;
            a.bullets.clear();
            a.bullet_cites.clear();
        }
    }
    a
}

/// A saved answer's question and its other wordings ("Also asked as: a, b, c."), normalised (pure).
fn wordings(s: &SavedAnswer) -> Vec<String> {
    let also = s.answer.split("\n\n").find_map(|p| p.trim_start().strip_prefix(ALSO_ASKED_AS)).unwrap_or("");
    std::iter::once(s.question.as_str()).chain(also.split(',')).map(prompt::norm).filter(|w| !w.is_empty()).collect()
}

/// The saved answer a question typed in Ask is, without the AI (pure): the question or one of
/// its "Also asked as" wordings, exactly; else the longest wording the typed question contains,
/// whole words, when it is at least half of it ("Can you introduce yourself?" is "introduce
/// yourself"; "What did he say about his biggest failure?" isn't "biggest failure"). A typed
/// question that fits two saved answers equally names none.
pub fn saved_for_question<'a>(typed: &str, saved: &'a [SavedAnswer]) -> Option<&'a SavedAnswer> {
    let typed = prompt::norm(typed);
    let words = typed.split_whitespace().count();
    if words == 0 {
        return None;
    }
    let padded = format!(" {typed} ");
    // (exact, wording's words) for each saved answer's best wording.
    let mut best: Vec<((bool, usize), &SavedAnswer)> = Vec::new();
    for s in saved {
        let score = wordings(s)
            .into_iter()
            .filter_map(|w| {
                let n = w.split_whitespace().count();
                if w == typed {
                    Some((true, n))
                } else if w.len() >= 6 && n * 2 >= words && padded.contains(&format!(" {w} ")) {
                    Some((false, n))
                } else {
                    None
                }
            })
            .max();
        if let Some(score) = score {
            best.push((score, s));
        }
    }
    best.sort_by(|a, b| b.0.cmp(&a.0));
    match best.as_slice() {
        [(top, s), rest @ ..] if rest.first().is_none_or(|(next, _)| next < top) => Some(s),
        _ => None,
    }
}

/// The saved answer a card's SOURCE names (its question is its heading), if any (pure).
/// `exact`: the rep chose saved answers exactly as written, so a long one shows in full too.
pub fn approved_for(source: Option<&str>, saved: &[SavedAnswer], exact: bool) -> Option<Approved> {
    let s = saved_for(source?, saved)?;
    let text = saved_answer_words(&s.answer);
    let fits = exact || text.chars().count() <= APPROVED_VERBATIM_CHARS;
    Some(Approved { text: (!text.is_empty() && fits).then_some(text), at: s.at })
}


/// A rating of one answer card.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Feedback {
    /// "up" or "down".
    pub rating: String,
    /// For "down": "wrong", "not_in_docs" or "too_long" on an answer; "in_docs"
    /// (the copilot missed it) or "needed" on a "Not in your knowledge" card.
    #[serde(default)]
    pub reason: Option<String>,
    pub at: u64,
}

impl Feedback {
    pub const RATINGS: &'static [&'static str] = &["up", "down"];
    pub const REASONS: &'static [&'static str] = &["wrong", "not_in_docs", "too_long", "in_docs", "needed"];
}

#[derive(Debug, Clone, Serialize)]
pub struct CopilotStatus {
    pub ok: bool,
    pub message: String,
}

/// Who answers: a local server, or a service on the person's own key (`settings::AiPrefs`).
#[derive(Clone)]
pub enum Provider {
    /// Claude on the person's Anthropic key.
    Anthropic { api_key: String, model: String },
    /// A server that speaks the OpenAI API. `local`: on this Mac (no key, slower to start).
    OpenAi { base_url: String, api_key: Option<String>, model: String, local: bool },
}

impl Provider {
    pub fn label(&self) -> String {
        match self {
            Provider::Anthropic { model, .. } => format!("Anthropic · {model}"),
            Provider::OpenAi { model, local: true, .. } => format!("On this Mac · {model}"),
            Provider::OpenAi { base_url, model, .. } => {
                let host = base_url.split("://").nth(1).unwrap_or(base_url).split('/').next().unwrap_or_default();
                format!("{host} · {model}")
            }
        }
    }

    fn model(&self) -> &str {
        match self {
            Provider::Anthropic { model, .. } | Provider::OpenAi { model, .. } => model,
        }
    }

    /// Send a Messages body, with the task's instructions put first.
    async fn send<F>(&self, client: &reqwest::Client, task: crate::prompts::Task, mut body: serde_json::Value, on_text: F) -> anyhow::Result<anthropic::StreamOutcome>
    where
        F: FnMut(&str) -> bool,
    {
        let instructions = serde_json::json!({ "type": "text", "text": crate::prompts::instructions(task) });
        match body.get_mut("system").and_then(|s| s.as_array_mut()) {
            Some(blocks) => blocks.insert(0, instructions),
            None => body["system"] = serde_json::json!([instructions]),
        }
        match self {
            Provider::Anthropic { api_key, .. } => anthropic::stream_message(client, api_key, &body, on_text).await,
            Provider::OpenAi { base_url, api_key, model, local } => {
                let chat = openai::to_chat(&body, model, base_url);
                // A local model can take a while to load the first time: the patient client.
                let client = if *local { anthropic::patient_client() } else { client.clone() };
                openai::stream(&client, base_url, api_key.as_deref(), &chat, on_text).await
            }
        }
    }

    /// One streamed copilot call.
    pub async fn stream<F>(
        &self,
        client: &reqwest::Client,
        kb_block: &str,
        prospect: Option<&str>,
        user: &str,
        thinking: bool,
        cited: bool,
        on_text: F,
    ) -> anyhow::Result<anthropic::StreamOutcome>
    where
        F: FnMut(&str) -> bool,
    {
        let body = if thinking {
            prompt::data_body_thinking(self.model(), kb_block, prospect, user)
        } else {
            prompt::data_body(self.model(), kb_block, prospect, user)
        };
        let task = if cited { crate::prompts::Task::CopilotCited } else { crate::prompts::Task::Copilot };
        self.send(client, task, body, on_text).await
    }

    /// A plain request for one task; returns the whole text.
    pub async fn complete(
        &self,
        client: &reqwest::Client,
        task: crate::prompts::Task,
        user: &str,
        max_tokens: u32,
    ) -> anyhow::Result<String> {
        let mut text = String::new();
        let collect = |d: &str| {
            text.push_str(d);
            true
        };
        let body = anthropic::simple_body(self.model(), user, max_tokens);
        self.send(client, task, body, collect).await?;
        Ok(text.trim().to_string())
    }

    /// `complete` with thinking on (the check after the call): slower, steadier, and
    /// nobody is waiting. Only Claude thinks on request; other models answer as they do.
    pub async fn complete_thinking(&self, client: &reqwest::Client, task: crate::prompts::Task, user: &str, max_tokens: u32) -> anyhow::Result<String> {
        let mut text = String::new();
        let collect = |d: &str| {
            text.push_str(d);
            true
        };
        let mut body = anthropic::simple_body(self.model(), user, max_tokens);
        body["thinking"] = serde_json::json!({ "type": "adaptive" });
        if let Some(o) = body.as_object_mut() {
            o.remove("output_config");
        }
        self.send(client, task, body, collect).await?;
        Ok(text.trim().to_string())
    }

    /// `complete` for one-off requests: a patient client, and one more try when
    /// the connection dropped or timed out (unsteady Wi-Fi), never for an error
    /// the server gave. The error reads plainly when it still fails.
    pub async fn complete_patient(&self, task: crate::prompts::Task, user: &str, max_tokens: u32) -> anyhow::Result<String> {
        let client = anthropic::patient_client();
        let mut last = None;
        for attempt in 0..2 {
            match self.complete(&client, task, user, max_tokens).await {
                Ok(r) => return Ok(r),
                Err(e) if is_network(&e) => {
                    log::warn!("{} request, try {}: {e:#}", task.id(), attempt + 1);
                    last = Some(e);
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                Err(e) => return Err(e),
            }
        }
        let e = last.expect("an error");
        Err(anyhow::anyhow!("couldn't reach the AI: the connection dropped twice ({}). Check your internet connection and try again", short_network(&e)))
    }
}

pub struct CopilotConfig {
    pub provider: Provider,
    pub knowledge_base: String,
    /// The project's prospect brief, if any.
    pub prospect: Option<String>,
    pub language: String,
    /// Listen-only recording: voices are not separated.
    pub listen_only: bool,
    /// Meaning-based search, when the embedding model is installed.
    pub semantic: Option<crate::semantic::Semantic>,
    /// The salesperson's answer style (card 10.2), as the block added to each request.
    pub style: Option<String>,
    /// One request per prospect turn instead of one per finished line (off: as 0.1.21).
    pub turns: bool,
    /// A second request with thinking on runs beside each question request; its card shows
    /// only when the quick one found nothing to answer (off: as 0.1.21).
    pub second_pass: bool,
    /// Cited mode: the knowledge is sent with numbered sections, every sentence and point
    /// must cite one, and what cites none is removed (off: as 0.1.21). Uses its own
    /// instructions (the "copilot-cited" task).
    pub citations: bool,
    /// The saved answers in this knowledge: a card
    /// whose source is one of them is marked, and shows a short one word for word.
    pub saved: Vec<SavedAnswer>,
}

enum Msg {
    /// A finished line, and when it was handed to the copilot (for the time to card).
    Line(TranscriptLine, Instant),
    HelpNow,
    NowShowing(String),
    /// A shown line now has its speaker.
    Voice(u64, Option<u8>),
    /// Names and sides given to voices.
    Speakers(SpeakerNames),
    /// Waiting for the consent notice (true) or not any more (false).
    ConsentWait(bool),
    /// The prospect is speaking: a draft of their next line was heard.
    ClientSpeaking,
}

/// Handle to a running copilot. The worker stops once every handle is dropped.
#[derive(Clone)]
pub struct Copilot {
    tx: UnboundedSender<Msg>,
}

impl Copilot {
    pub fn start<S, T, C>(
        cfg: CopilotConfig,
        checklist: Arc<Mutex<LiveChecklist>>,
        on_suggestion: S,
        on_status: T,
        on_checklist: C,
    ) -> Self
    where
        S: Fn(Suggestion) + Send + Sync + 'static,
        T: Fn(CopilotStatus) + Send + Sync + 'static,
        C: Fn(Vec<ItemState>) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(worker(cfg, checklist, rx, on_suggestion, on_status, on_checklist));
        Self { tx }
    }

    pub fn push(&self, line: TranscriptLine) {
        let _ = self.tx.send(Msg::Line(line, Instant::now()));
    }

    /// The prospect is still speaking (a draft line): their turn isn't over.
    pub fn client_speaking(&self) {
        let _ = self.tx.send(Msg::ClientSpeaking);
    }

    /// Answer the most recent client question or need, now.
    pub fn help_now(&self) {
        let _ = self.tx.send(Msg::HelpNow);
    }

    /// A line's speaker became known after it was pushed.
    pub fn update_voice(&self, id: u64, voice: Option<u8>) {
        let _ = self.tx.send(Msg::Voice(id, voice));
    }

    /// The salesperson named a voice, or said which side it is on.
    pub fn set_speakers(&self, names: SpeakerNames) {
        let _ = self.tx.send(Msg::Speakers(names));
    }

    /// "Answers wait for the notice": while waiting, nothing said reaches the AI, and
    /// what was said before the notice never does (it isn't kept for later).
    pub fn wait_for_consent(&self, wait: bool) {
        let _ = self.tx.send(Msg::ConsentWait(wait));
    }

    /// Tell the copilot which feature is being demoed (scopes the answers).
    pub fn set_now_showing(&self, topic: String) {
        let _ = self.tx.send(Msg::NowShowing(topic));
    }
}

/// The number check: a finished sentence of SAY or a
/// finished point that states a number in neither the knowledge nor the call is
/// removed. While a sentence or point is still arriving, its text from its first digit
/// on waits, so an invented figure never flashes on screen. Returns SAY, the points,
/// and whether something was removed (pure).
fn keep_backed_numbers(a: &prompt::Answer, done: bool, allowed: &std::collections::HashSet<String>) -> (Option<String>, Vec<String>, bool) {
    let mut removed = false;
    // Up to its first digit: what's safe to show of a part still arriving.
    let before_digits = |t: &str| t.split(|c: char| c.is_ascii_digit()).next().unwrap_or("").to_string();
    let say_done = done || !a.bullets.is_empty() || a.source.is_some() || a.check.is_some() || a.not_in_kb;
    let say = a.say.as_ref().map(|s| {
        let parts = prompt::sentences(s);
        let n = parts.len();
        let mut kept: Vec<String> = Vec::new();
        for (k, p) in parts.into_iter().enumerate() {
            let finished = say_done || k + 1 < n;
            if prompt::numbers_backed(&p, allowed) {
                kept.push(p);
            } else if finished {
                removed = true;
            } else {
                kept.push(before_digits(&p));
            }
        }
        kept.join(" ").trim().to_string()
    });
    let say = say.filter(|s| !s.is_empty());
    let n = a.bullets.len();
    let mut bullets = Vec::new();
    for (k, b) in a.bullets.iter().enumerate() {
        let finished = done || k + 1 < n;
        if prompt::numbers_backed(b, allowed) {
            bullets.push(b.clone());
        } else if finished {
            removed = true;
        } else {
            let head = before_digits(b);
            if !head.trim().is_empty() {
                bullets.push(head);
            }
        }
    }
    (say, bullets, removed && done)
}

/// Cited mode: the SAY line and each bullet stay only when they cite a numbered section
/// they were given, and every number they state is in those sections or was said on the
/// call (the answer engine's rule). Lines arrive whole, so nothing is
/// shown and then taken back. Returns the SAY line, the bullets, and whether something
/// was left out for want of a source, or for a figure.
fn keep_cited(a: &prompt::Answer, sources: &[String], context: &std::collections::HashSet<String>) -> (Option<String>, Vec<String>, bool, bool) {
    let (mut unsourced, mut figure) = (false, false);
    let say = a.say.as_ref().and_then(|s| {
        // "Not in your knowledge": the sentence states no product fact and cites nothing.
        let allowed = if a.not_in_kb { Some(context.clone()) } else { prompt::cited_numbers(&a.say_cites, sources, context) };
        let Some(allowed) = allowed else {
            unsourced = true;
            return None;
        };
        let kept: Vec<String> = prompt::sentences(s).into_iter().filter(|p| prompt::numbers_backed(p, &allowed) || { figure = true; false }).collect();
        Some(kept.join(" ").trim().to_string()).filter(|s| !s.is_empty())
    });
    let mut bullets = Vec::new();
    for (k, b) in a.bullets.iter().enumerate() {
        match prompt::cited_numbers(a.bullet_cites.get(k).map(Vec::as_slice).unwrap_or(&[]), sources, context) {
            None => unsourced = true,
            Some(allowed) if prompt::numbers_backed(b, &allowed) => bullets.push(b.clone()),
            Some(_) => figure = true,
        }
    }
    (say, bullets, unsourced, figure)
}

/// Lines kept as context: the last few minutes, capped in count. Returns what was dropped.
fn trim_window(history: &mut VecDeque<TranscriptLine>) -> Vec<TranscriptLine> {
    let newest = history.back().map(|l| l.end_ms).unwrap_or(0);
    let mut dropped = Vec::new();
    while history.len() > WINDOW_MAX_LINES
        || history.front().map(|l| newest.saturating_sub(l.end_ms) > WINDOW_MS).unwrap_or(false)
    {
        dropped.extend(history.pop_front());
    }
    dropped
}

fn context_of(lines: &[&TranscriptLine], names: &SpeakerNames) -> Vec<(bool, String, Option<String>)> {
    lines
        .iter()
        .map(|l| (l.speaker == Speaker::Client, l.text.clone(), l.voice.map(|v| speakers::prompt_label(v, names))))
        .collect()
}

fn is_team(line: &TranscriptLine, names: &SpeakerNames) -> bool {
    line.voice.map(|v| speakers::canonical(v, names)).and_then(|v| names.get(&v)).and_then(|i| i.side) == Some(Side::Team)
}

/// The card has something to read: a line to say, points, or "Not in your knowledge".
fn has_content(a: &prompt::Answer) -> bool {
    !a.question.trim().is_empty() && (a.not_in_kb || a.saved.is_some() || a.say.as_deref().is_some_and(|s| !s.trim().is_empty()) || !a.bullets.is_empty())
}

/// How long a card took to show after the prospect stopped speaking, and where the time went.
#[derive(Debug, PartialEq)]
struct CardTime {
    total_ms: u64,
    /// The line closing: from the last word to the finished line.
    line_ms: u64,
    /// Waiting in the copilot: behind another request, or for the line's speaker.
    queue_ms: u64,
    /// Waiting for the prospect's turn to end (one request per turn).
    turn_ms: u64,
    /// Building the request, search included.
    request_ms: u64,
    /// The AI's first words.
    ai_ms: u64,
    /// From those first words to the card: the answer's first line, or the second pass.
    card_ms: u64,
    second_pass: bool,
}

/// `sent` and `first_words` are measured from when the batch was taken (u64::MAX: never);
/// `total` from the end of the prospect's speech.
fn card_time(line_ms: u64, queue_ms: u64, turn_ms: u64, sent: u64, first_words: u64, total: u64, second_pass: bool) -> CardTime {
    let before = line_ms + queue_ms + turn_ms;
    let shown = total.saturating_sub(before);
    let sent = if sent == u64::MAX { 0 } else { sent.min(shown) };
    let first_words = if first_words == u64::MAX { sent } else { first_words.clamp(sent, shown) };
    CardTime { total_ms: total, line_ms, queue_ms, turn_ms, request_ms: sent, ai_ms: first_words - sent, card_ms: shown - first_words, second_pass }
}

impl std::fmt::Display for CardTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ms = line {} + queue {} + turn {} + request {} + first words {} + card {} ({})",
            self.total_ms,
            self.line_ms,
            self.queue_ms,
            self.turn_ms,
            self.request_ms,
            self.ai_ms,
            self.card_ms,
            if self.second_pass { "second pass" } else { "quick" }
        )
    }
}

/// The median and the 90th percentile (nearest rank) of the call's card times.
fn median_and_p90(times: &[u64]) -> Option<(u64, u64)> {
    if times.is_empty() {
        return None;
    }
    let mut t = times.to_vec();
    t.sort_unstable();
    let rank = |p: usize| t[((t.len() * p).div_ceil(100)).clamp(1, t.len()) - 1];
    Some((rank(50), rank(90)))
}

/// Does the second pass (thinking on) run beside this request? For the prospect's questions
/// only when switched on (`copilot_second_pass`); always when the rep asks for an answer:
/// they chose to wait, so they get the thorough one whenever the quick one falls short.
fn runs_second_pass(trigger: &Trigger, switched_on: bool) -> bool {
    match trigger {
        Trigger::Question(_) => switched_on,
        Trigger::HelpNow => true,
        Trigger::ChecklistOnly => false,
    }
}

/// Is the quick pass's answer the one to keep, so the second pass can stop? Any answer for a
/// question nobody asked about. When the rep asked, a "not in your knowledge" doesn't stand:
/// the second pass may find the answer, and replaces the card if it does.
fn quick_stands(a: &prompt::Answer, on_demand: bool) -> bool {
    has_content(a) && !(on_demand && a.not_in_kb)
}

/// What triggers the next call.
#[derive(Debug, PartialEq)]
enum Trigger {
    Question(String),
    HelpNow,
    ChecklistOnly,
}

impl Trigger {
    /// For the log: the kind and its length, never what the prospect said.
    fn log_label(&self) -> String {
        match self {
            Trigger::Question(t) => format!("question, {} chars", t.chars().count()),
            Trigger::HelpNow => "help now".into(),
            Trigger::ChecklistOnly => "checklist only".into(),
        }
    }
}

/// Decide what to do with a batch of new lines.
fn decide(help: bool, client_text: &str, me_spoke: bool, checklist_open: bool, since_check: Duration) -> Option<Trigger> {
    if help {
        Some(Trigger::HelpNow)
    } else if !client_text.is_empty() {
        Some(Trigger::Question(client_text.to_string()))
    } else if me_spoke && checklist_open && since_check >= CHECKLIST_EVERY {
        Some(Trigger::ChecklistOnly)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
async fn worker<S, T, C>(
    cfg: CopilotConfig,
    checklist: Arc<Mutex<LiveChecklist>>,
    mut rx: UnboundedReceiver<Msg>,
    on_suggestion: S,
    on_status: T,
    on_checklist: C,
) where
    S: Fn(Suggestion),
    T: Fn(CopilotStatus),
    C: Fn(Vec<ItemState>),
{
    let client = anthropic::http_client();
    let headings = prompt::normalised(&prompt::headings(&cfg.knowledge_base));
    let knowledge_flat = prompt::flatten(&cfg.knowledge_base);
    let mut kb = kb::KnowledgeBase::new(&cfg.knowledge_base);
    // Numbers an answer may state: those the AI was given. A knowledge base sent whole
    // counts whole; a searched one counts by its outline and (per request, below) the
    // sections sent with that request, so a figure from another page can't pass for this
    // one's. Plus the prospect brief and what was said on the call.
    let known_numbers: std::collections::HashSet<String> = prompt::numbers_in(&if kb.is_whole() { cfg.knowledge_base.clone() } else { kb.system_block() })
        .into_iter()
        .chain(cfg.prospect.as_deref().map(prompt::numbers_in).unwrap_or_default())
        .collect();
    if let Some(s) = &cfg.semantic {
        kb.attach_vectors(&crate::semantic::VectorCache::load(&s.knowledge_dir));
        kb.attach_asks(&crate::asks::vectors(&s.knowledge_dir));
    }
    // Cited mode: the sections carry numbers. A small knowledge base is numbered once, here;
    // a large one per request, with its excerpts.
    let (kb_block, whole_sources) = if cfg.citations { kb.system_block_cited() } else { (kb.system_block(), Vec::new()) };
    // The saved questions first, numbered: a question that is one of them, in any words, gets
    // that saved answer (`SAVED: S4`). Sent once per call with the knowledge, so cached.
    let kb_block = with_saved(&kb_block, &cfg.saved);
    if cfg.citations {
        log::info!("copilot: numbered sources, a sentence without one is left out");
    }
    // What was said or written about this prospect: figures an answer may always repeat.
    let prospect_numbers: std::collections::HashSet<String> = cfg.prospect.as_deref().map(prompt::numbers_in).unwrap_or_default().into_iter().collect();
    log::info!(
        "copilot knowledge base: {} chars, {}",
        cfg.knowledge_base.len(),
        if kb.is_whole() { "sent whole" } else { "outline + excerpts per call" }
    );
    let mut history: VecDeque<TranscriptLine> = VecDeque::new();
    let mut answered: VecDeque<String> = VecDeque::new();
    let mut next_id: u64 = 1;
    // When each line reached the copilot (kept until the line leaves the window), and how long
    // each card took to show, for the time to card.
    let mut pushed: HashMap<u64, Instant> = HashMap::new();
    let mut card_times: Vec<u64> = Vec::new();
    let mut last_error: Option<String> = None;
    let mut last_check = Instant::now() - CHECKLIST_EVERY;
    let mut me_pending = false;
    // Rolling summary of lines that left the window.
    let summary: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let summarising = Arc::new(AtomicBool::new(false));
    let mut dropped: Vec<TranscriptLine> = Vec::new();
    let mut now_showing: Option<String> = None;
    let mut names: SpeakerNames = SpeakerNames::new();
    // Client lines waiting for their speaker (only while team members are named).
    let mut held: Vec<(TranscriptLine, Instant)> = Vec::new();
    // "Answers wait for the notice": nothing reaches the AI until the rep gave it.
    let mut consent_wait = false;
    // The prospect's lines waiting for the end of their turn (`cfg.turns`).
    let mut turn = Turn::default();
    if cfg.turns {
        log::info!("copilot: one request per prospect turn");
    }

    loop {
        // Wake up regularly so a pending checklist check runs even in silence
        // (and quickly while lines wait for their speaker).
        let wake = if !turn.is_empty() {
            Duration::from_millis(100)
        } else if held.is_empty() {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(200)
        };
        let first = match tokio::time::timeout(wake, rx.recv()).await {
            Ok(Some(m)) => Some(m),
            Ok(None) => break,
            Err(_) => None,
        };
        let mut msgs: Vec<Msg> = first.into_iter().collect();
        while let Ok(more) = rx.try_recv() {
            msgs.push(more);
        }

        // Take everything already queued, so a question split over several
        // segments (or that arrived during the previous call) is answered once.
        let received_at = Instant::now();
        let mut help = false;
        let mut ready: Vec<TranscriptLine> = Vec::new();
        for m in msgs {
            match m {
                Msg::HelpNow => help = true,
                Msg::NowShowing(t) => {
                    let t = t.trim().chars().take(120).collect::<String>();
                    now_showing = (!t.is_empty()).then_some(t);
                }
                Msg::Speakers(n) => names = n,
                Msg::ConsentWait(w) => consent_wait = w,
                Msg::ClientSpeaking => turn.speaking(received_at),
                Msg::Voice(id, voice) => {
                    if let Some(h) = history.iter_mut().find(|l| l.id == id) {
                        h.voice = voice;
                    }
                    if let Some(pos) = held.iter().position(|(l, _)| l.id == id) {
                        let (mut l, _) = held.remove(pos);
                        l.voice = voice;
                        ready.push(l);
                    }
                }
                Msg::Line(line, at) => {
                    pushed.insert(line.id, at);
                    let team_named = names.values().any(|i| i.side == Some(Side::Team));
                    history.push_back(line.clone());
                    if line.speaker == Speaker::Client && line.voice_pending && team_named {
                        held.push((line, received_at + VOICE_WAIT));
                    } else {
                        ready.push(line);
                    }
                }
            }
        }
        // Before the consent notice: forget what was said, so it never reaches the AI,
        // now or later (no answer, no summary, no checklist).
        if consent_wait {
            history.clear();
            held.clear();
            turn.clear();
            dropped.clear();
            me_pending = false;
            continue;
        }
        // Lines that waited long enough go ahead without a speaker.
        held.retain(|(l, until)| {
            if received_at >= *until {
                ready.push(l.clone());
                false
            } else {
                true
            }
        });
        let mut client_lines: Vec<TranscriptLine> = Vec::new();
        // The rep (or a colleague) answered: the prospect's turn is over.
        let mut floor_taken = false;
        for line in ready {
            // Your colleagues' words never count as client questions.
            let client = line.speaker == Speaker::Client && !is_team(&line, &names);
            if cfg.turns && client {
                // Short pieces stay: "Open code." and "About open code." are one question.
                turn.add(line, received_at);
                continue;
            }
            if prompt::is_trivial(&line.text) {
                continue;
            }
            if client {
                client_lines.push(line);
            } else {
                me_pending = true;
                floor_taken = true;
            }
        }
        let mut turn_waited = Duration::ZERO;
        if cfg.turns {
            let (lines, waited) = turn.take(received_at, help || floor_taken);
            // A turn of nothing but filler ("Yeah.", "Okay.") asks nothing.
            if !prompt::is_trivial(&lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ")) {
                client_lines = lines;
                turn_waited = waited;
            }
        }
        dropped.extend(trim_window(&mut history));
        pushed.retain(|id, _| history.iter().any(|l| l.id == *id));
        maybe_summarise(&cfg.provider, &client, &summary, &summarising, &mut dropped, &names);

        let open: Vec<(usize, String, bool, Option<String>)> = checklist
            .lock()
            .map(|c| c.open_for_ai().into_iter().map(|(n, it)| (n, it.text.clone(), it.kind == ItemKind::Question, it.answer.clone())).collect())
            .unwrap_or_default();
        let client_text = client_lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
        let Some(trigger) = decide(help, &client_text, me_pending, !open.is_empty(), last_check.elapsed()) else { continue };
        // Every call also checks the checklist, so the rate-limit timer restarts.
        last_check = Instant::now();
        me_pending = false;

        let newest = history.back().map(|l| l.end_ms).unwrap_or(0);
        let window: Vec<&TranscriptLine> = history
            .iter()
            .filter(|l| trigger != Trigger::HelpNow || newest.saturating_sub(l.end_ms) <= HELP_WINDOW_MS)
            .collect();
        let ctx_owned = context_of(&window, &names);
        let context: Vec<ContextLine> = ctx_owned
            .iter()
            .map(|(c, t, v)| ContextLine { speaker_is_client: *c, text: t, voice: v.as_deref() })
            .collect();
        let answered_list: Vec<String> = answered.iter().cloned().collect();
        let earlier = summary.lock().ok().and_then(|s| s.clone());
        let ask = match &trigger {
            Trigger::Question(t) => Ask::Latest(t),
            Trigger::HelpNow => Ask::HelpNow,
            Trigger::ChecklistOnly => Ask::ChecklistOnly,
        };
        let mut request_sources: Vec<String> = Vec::new();
        // Large knowledge bases: only the sections matching the conversation.
        let excerpts = match &trigger {
            Trigger::ChecklistOnly => None,
            _ => {
                let recent: Vec<&str> = window.iter().rev().take(KB_QUERY_LINES).map(|l| l.text.as_str()).collect();
                let latest = if let Trigger::Question(t) = &trigger { t.as_str() } else { "" };
                // Meaning of the question (or of the last lines for "help me now"): ~15 ms.
                let query_vec = cfg.semantic.as_ref().filter(|_| kb.has_vectors()).and_then(|s| {
                    let text = if latest.is_empty() { recent.iter().take(3).rev().copied().collect::<Vec<_>>().join(" ") } else { latest.to_string() };
                    s.embedder.embed_query(&text).ok()
                });
                // The same words read with the line before them: "is that a problem?" alone says nothing.
                let with_context = cfg.semantic.as_ref().filter(|_| kb.has_vectors() && !latest.is_empty()).and_then(|s| {
                    let text = kb::meaning_query(latest, &recent, kb::MEANING_CONTEXT_LINES);
                    (text != latest.trim()).then(|| s.embedder.embed_query(&text).ok()).flatten()
                });
                let q = kb::Query { latest, now_showing: now_showing.as_deref(), recent: &recent, also: with_context.as_deref() };
                if cfg.citations {
                    kb.excerpts_cited(&q, kb::EXCERPT_BUDGET_CHARS, query_vec.as_deref()).map(|c| {
                        request_sources = c.sources;
                        c.text
                    })
                } else {
                    kb.excerpts_with(&q, kb::EXCERPT_BUDGET_CHARS, query_vec.as_deref())
                }
            }
        };
        // The numbered sections this request's answer may cite.
        let sources: &[String] = if whole_sources.is_empty() { &request_sources } else { &whole_sources };
        let user = crate::style::apply(
            prompt::user_message(&MessageParts {
                transcript: &context,
                already_answered: &answered_list,
                ask,
                language: &cfg.language,
                checklist_open: &open,
                earlier_summary: earlier.as_deref(),
                now_showing: now_showing.as_deref(),
                listen_only: cfg.listen_only,
                kb_excerpts: excerpts.as_deref(),
            }),
            cfg.style.as_deref(),
        );

        // The time to card, from the end of the prospect's speech, in its parts (card_time):
        // the line closing, then the wait before this request (in the copilot's queue behind
        // another request or for the line's speaker, and for the turn's end).
        let timed = if cfg.turns { client_lines.last() } else { client_lines.first() };
        let line_ms = timed.map(|l| l.latency_ms).unwrap_or(0);
        let since_push = timed.and_then(|l| pushed.get(&l.id)).map(|at| received_at.saturating_duration_since(*at)).unwrap_or(turn_waited);
        let turn_ms = turn_waited.min(since_push).as_millis() as u64;
        let queue_ms = since_push.saturating_sub(turn_waited).as_millis() as u64;
        let speech_to_text_ms = line_ms + queue_ms + turn_ms;
        // Since this batch was taken: when the request left, and when its first words came back.
        let sent_ms = std::sync::atomic::AtomicU64::new(u64::MAX);
        let first_words_ms = std::sync::atomic::AtomicU64::new(u64::MAX);
        let since_received = || received_at.elapsed().as_millis() as u64;
        let once = |slot: &std::sync::atomic::AtomicU64| {
            let _ = slot.compare_exchange(u64::MAX, since_received(), Ordering::SeqCst, Ordering::SeqCst);
        };
        let on_demand = trigger == Trigger::HelpNow;
        let id = next_id;
        next_id += 1;
        let mut parser = AnswerParser::default();
        // When the card first showed (u64::MAX: not yet). Shared by the two passes.
        let first_shown = std::sync::atomic::AtomicU64::new(u64::MAX);
        let mut allowed = known_numbers.clone();
        if let Some(sent) = &excerpts {
            allowed.extend(prompt::numbers_in(sent));
        }
        for t in ctx_owned.iter().map(|(_, t, _)| t.as_str()).chain(earlier.as_deref()).chain(now_showing.as_deref()) {
            allowed.extend(prompt::numbers_in(t));
        }
        // Cited mode: only what was said on the call or written about the prospect, besides
        // the cited sections' own numbers.
        let mut said = prospect_numbers.clone();
        for t in ctx_owned.iter().map(|(_, t, _)| t.as_str()).chain(earlier.as_deref()).chain(now_showing.as_deref()) {
            said.extend(prompt::numbers_in(t));
        }
        let make = |a: &prompt::Answer, done: bool, latency_ms: u64| {
            // A saved answer named by its number: its own words, never checked or cut.
            let resolved = resolve_saved(a.clone(), &cfg.saved);
            let a = &resolved;
            let (say, bullets, unsourced_removed, numbers_removed) = if a.saved.is_some() {
                (a.say.clone(), Vec::new(), false, false)
            } else if cfg.citations {
                let (say, bullets, unsourced, figure) = keep_cited(a, sources, &said);
                (say, bullets, unsourced && done, figure && done)
            } else {
                let (say, bullets, figure) = keep_backed_numbers(a, done, &allowed);
                (say, bullets, false, figure)
            };
            // A snippet shows only when finished and found in the knowledge; it counts as one of the 3 points.
            let code = a.code.as_ref().filter(|c| !c.trim().is_empty());
            let verified = done && code.is_some_and(|c| prompt::code_in_knowledge(c, &knowledge_flat));
            let mut bullets = bullets;
            if verified {
                bullets.truncate(2);
            }
            Suggestion {
            id,
            question: a.question.clone(),
            say,
            sensitive: crate::mastery::sensitive(&a.question),
            bullets,
            source: a.source.clone(),
            source_verified: a.source.as_deref().map(|s| prompt::source_in(s, &headings)).unwrap_or(false),
            not_in_kb: a.not_in_kb,
            done,
            latency_ms,
            on_demand,
            check: a.check.clone(),
            code: if verified { code.cloned() } else { None },
            code_removed: done && code.is_some() && !verified,
            numbers_removed,
            unsourced_removed,
            feedback: None,
            shown_ms: None,
            quiet: false,
            changed: false,
            held: false,
            checked: None,
            // Known once the answer is finished and its SOURCE is settled.
            approved: if done { approved_for(a.source.as_deref(), &cfg.saved, crate::display::now().exact) } else { None },
            }
        };

        let shown_after = |first_shown: &std::sync::atomic::AtomicU64| {
            let now = speech_to_text_ms + received_at.elapsed().as_millis() as u64;
            match first_shown.compare_exchange(u64::MAX, now, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => now,
                Err(first) => first,
            }
        };
        // The second pass (thinking on) runs beside the quick one: for questions when it is
        // switched on, and always when the rep asks ("Ask about the last minute"). What the
        // quick pass decided: None while it runs, then whether it wrote an answer.
        let second = runs_second_pass(&trigger, cfg.second_pass);
        // 0: still running, 1: wrote an answer, 2: found nothing.
        const RUNNING: u8 = 0;
        const ANSWERED: u8 = 1;
        const NOTHING: u8 = 2;
        let quick_answered = std::sync::atomic::AtomicU8::new(RUNNING);
        let mut second_parser = AnswerParser::default();
        let quick = async {
            once(&sent_ms);
            let r = cfg
                .provider
                .stream(&client, &kb_block, cfg.prospect.as_deref(), &user, false, cfg.citations, |delta| {
                    once(&first_words_ms);
                    if parser.push(delta) {
                        match parser.state() {
                            // NONE is read to the end: stopping early saves nothing
                            // (the prompt is already sent).
                            Parsed::Malformed(_) => return false,
                            // Nothing shows before there is something to read: a question the model
                            // then answers with NONE would leave an empty card on screen.
                            Parsed::Answer(a) if has_content(&a) => on_suggestion(make(&a, false, shown_after(&first_shown))),
                            _ => {}
                        }
                    }
                    true
                })
                .await;
            parser.finish();
            quick_answered.store(if matches!(parser.state(), Parsed::Answer(a) if quick_stands(&a, on_demand)) { ANSWERED } else { NOTHING }, Ordering::SeqCst);
            r
        };
        let thorough = async {
            if !second {
                return None;
            }
            let r = cfg
                .provider
                .stream(&client, &kb_block, cfg.prospect.as_deref(), &user, true, cfg.citations, |delta| {
                    // The quick pass answered: its card stays, this one stops.
                    if quick_answered.load(Ordering::SeqCst) == ANSWERED {
                        return false;
                    }
                    if second_parser.push(delta) {
                        match second_parser.state() {
                            Parsed::Malformed(_) => return false,
                            // Shown only once the quick pass has found nothing.
                            Parsed::Answer(a) if has_content(&a) && quick_answered.load(Ordering::SeqCst) == NOTHING => on_suggestion(make(&a, false, shown_after(&first_shown))),
                            _ => {}
                        }
                    }
                    true
                })
                .await;
            second_parser.finish();
            Some(r)
        };
        let (result, second_result) = tokio::join!(quick, thorough);
        // The second pass's card, when the quick pass wrote none.
        let quick_wrote = quick_answered.load(Ordering::SeqCst) == ANSWERED;
        let from_second = match &second_result {
            Some(Ok(_)) if !quick_wrote => match second_parser.state() {
                Parsed::Answer(a) if has_content(&a) => Some(a),
                _ => None,
            },
            _ => None,
        };
        if let Some(Ok(o)) = &second_result {
            log::info!(
                "copilot call {id} second pass: {} cancelled={}",
                if from_second.is_some() { "card" } else if quick_wrote { "not needed" } else { "nothing to answer" },
                o.cancelled
            );
        } else if let Some(Err(e)) = &second_result {
            // The quick pass stands alone; never an error on screen for the second.
            log::warn!("copilot call {id} second pass failed: {e:#}");
        }

        match result {
            Ok(outcome) => {
                log::info!(
                    "copilot call {id} ({}, {}, {}): stop={:?} cancelled={} kb_excerpt_chars={} done={:?}",
                    prompt::PROMPT_VERSION,
                    cfg.provider.label(),
                    trigger.log_label(),
                    outcome.stop_reason,
                    outcome.cancelled,
                    excerpts.as_ref().map(|e| e.len()).unwrap_or(0),
                    parser.done_items
                );
                if !parser.done_items.is_empty() || !parser.partly_items.is_empty() {
                    let state = checklist.lock().ok().and_then(|mut c| {
                        let done = c.apply_ai(&parser.done_items, newest);
                        let partly = c.apply_partly(&parser.partly_items);
                        (done || partly).then(|| c.items.clone())
                    });
                    if let Some(items) = state {
                        on_checklist(items);
                    }
                }
                // The second pass's answer replaces a quick pass that found nothing (or wrote
                // a question and no answer).
                let from_second_card = from_second.is_some();
                let state = match from_second {
                    Some(a) => Parsed::Answer(a),
                    None => parser.state(),
                };
                match state {
                    Parsed::Answer(a) if has_content(&a) => {
                        let shown = Some(first_shown.load(Ordering::SeqCst)).filter(|v| *v != u64::MAX);
                        // The time to card, for a card on the prospect's own words. Numbers only.
                        if let (Some(total), true) = (shown, matches!(trigger, Trigger::Question(_))) {
                            let t = card_time(line_ms, queue_ms, turn_ms, sent_ms.load(Ordering::SeqCst), first_words_ms.load(Ordering::SeqCst), total, from_second_card);
                            log::info!("copilot call {id} time to card: {t}");
                            card_times.push(t.total_ms);
                        }
                        on_suggestion(make(&a, true, shown.unwrap_or(0)));
                        answered.push_back(a.question.clone());
                        if answered.len() > REMEMBERED_QUESTIONS {
                            answered.pop_front();
                        }
                    }
                    // Its length only: the line can quote the customer (audit A.12).
                    Parsed::Malformed(line) => log::warn!("copilot call {id}: unexpected output ({} characters)", line.chars().count()),
                    // A question written with no answer under it is no card.
                    Parsed::Answer(_) | Parsed::NoQuestion | Parsed::Pending => {
                        if on_demand {
                            // Codes the interface words, in its language (audit E.3).
                            on_status(CopilotStatus { ok: true, message: "no_recent_question".into() });
                        }
                    }
                }
                if last_error.take().is_some() {
                    on_status(CopilotStatus { ok: true, message: "reconnected".into() });
                }
            }
            Err(e) => {
                let msg = format!("{e:#}");
                log::error!("copilot call {id} failed: {msg}");
                // Transcription keeps running; report each distinct error once.
                if last_error.as_deref() != Some(msg.as_str()) {
                    on_status(CopilotStatus { ok: false, message: msg.clone() });
                    last_error = Some(msg);
                }
            }
        }
    }
    if let Some((median, p90)) = median_and_p90(&card_times) {
        log::info!("copilot time to card: median {median} ms, p90 {p90} ms over {} cards", card_times.len());
        crate::perf::card_times(median, p90, card_times.len());
    }
}

/// Fold lines that left the window into the rolling summary, in the background.
fn maybe_summarise(
    provider: &Provider,
    client: &reqwest::Client,
    summary: &Arc<Mutex<Option<String>>>,
    running: &Arc<AtomicBool>,
    dropped: &mut Vec<TranscriptLine>,
    names: &SpeakerNames,
) {
    let size: usize = dropped.iter().map(|l| l.text.len()).sum();
    if size < SUMMARY_AFTER_CHARS || running.swap(true, Ordering::AcqRel) {
        return;
    }
    let lines = std::mem::take(dropped);
    let names = names.clone();
    let (provider, client, summary, running) = (provider.clone(), client.clone(), summary.clone(), running.clone());
    tauri::async_runtime::spawn(async move {
        let previous = summary.lock().ok().and_then(|s| s.clone());
        let owned = context_of(&lines.iter().collect::<Vec<_>>(), &names);
        let ctx: Vec<ContextLine> = owned
            .iter()
            .map(|(c, t, v)| ContextLine { speaker_is_client: *c, text: t, voice: v.as_deref() })
            .collect();
        let user = prompt::summary_message(previous.as_deref(), &ctx);
        let result = provider.complete(&client, crate::prompts::Task::Summary, &user, 600).await;
        match result {
            Ok(text) if !text.is_empty() => {
                log::info!("rolling summary updated ({} chars from {} lines)", text.len(), lines.len());
                if let Ok(mut s) = summary.lock() {
                    *s = Some(text);
                }
            }
            Ok(_) => {}
            Err(e) => log::warn!("rolling summary failed: {e:#}"),
        }
        running.store(false, Ordering::Release);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(speaker: Speaker, end_ms: u64) -> TranscriptLine {
        TranscriptLine { id: end_ms, speaker, text: "x".into(), start_ms: end_ms.saturating_sub(1000), end_ms, latency_ms: 0, partial: false, voice: None, voice_pending: false, voice_update: false, voice_fixed: false, voice_shares: Vec::new() }
    }

    #[test]
    fn window_keeps_last_three_minutes_and_returns_the_rest() {
        let mut h: VecDeque<TranscriptLine> = VecDeque::new();
        for t in [0, 60_000, 120_000, 200_000, 250_000] {
            h.push_back(line(Speaker::Me, t));
        }
        let dropped = trim_window(&mut h);
        let kept: Vec<u64> = h.iter().map(|l| l.end_ms).collect();
        assert_eq!(kept, vec![120_000, 200_000, 250_000]);
        assert_eq!(dropped.iter().map(|l| l.end_ms).collect::<Vec<_>>(), vec![0, 60_000]);
    }

    #[test]
    fn window_is_capped_in_lines() {
        let mut h: VecDeque<TranscriptLine> = (0..100).map(|i| line(Speaker::Client, i * 100)).collect();
        trim_window(&mut h);
        assert_eq!(h.len(), WINDOW_MAX_LINES);
    }

    #[test]
    fn team_voices_are_recognised() {
        let mut names = SpeakerNames::new();
        names.insert(2, speakers::SpeakerInfo { name: "Marc".into(), side: Some(Side::Team), ..Default::default() });
        let mut l = line(Speaker::Client, 1_000);
        l.voice = Some(2);
        assert!(is_team(&l, &names));
        l.voice = Some(3);
        assert!(!is_team(&l, &names));
        l.voice = None;
        assert!(!is_team(&l, &names));
    }

    fn said(text: &str, end_ms: u64) -> TranscriptLine {
        TranscriptLine { text: text.into(), ..line(Speaker::Client, end_ms) }
    }

    #[test]
    fn a_turn_waits_for_the_prospect_to_stop() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut turn = Turn::default();
        turn.add(said("How do you map out that stuff", 1_000), ms(0));
        assert!(turn.take(ms(300), false).0.is_empty(), "too early");
        // The next line is being spoken: the turn stays open past TURN_QUIET.
        turn.speaking(ms(400));
        assert!(turn.take(ms(1_200), false).0.is_empty(), "still speaking");
        turn.add(said("And Microsoft so how do you", 3_000), ms(1_500));
        turn.add(said("Know what access different services have", 6_000), ms(1_900));
        assert!(turn.take(ms(2_000), false).0.is_empty());
        let (lines, waited) = turn.take(ms(1_900) + TURN_QUIET, false);
        assert_eq!(lines.len(), 3, "the whole question, once");
        assert_eq!(waited, TURN_QUIET);
        assert!(turn.is_empty() && turn.take(ms(60_000), true).0.is_empty());
    }

    #[test]
    fn cited_mode_keeps_only_what_names_a_section_and_matches_its_figures() {
        let sources = vec!["## SSO\nSAML 2.0 with Okta. 5 identity providers.".to_string(), "## Pricing\n49 dollars a seat.".to_string()];
        let said: std::collections::HashSet<String> = ["200".to_string()].into();
        let a = prompt::Answer {
            question: "Q".into(),
            say: Some("Yes, SAML 2.0 for your 200 users. It costs 99 dollars.".into()),
            say_cites: vec![1],
            bullets: vec!["SAML 2.0 with Okta".into(), "49 dollars a seat".into(), "Works with everything".into(), "12 providers".into()],
            bullet_cites: vec![vec![1], vec![2], vec![], vec![1]],
            ..Default::default()
        };
        let (say, bullets, unsourced, figure) = keep_cited(&a, &sources, &said);
        // The call's own figure (200) may be repeated; 99 is in no cited section.
        assert_eq!(say.as_deref(), Some("Yes, SAML 2.0 for your 200 users."));
        assert_eq!(bullets, vec!["SAML 2.0 with Okta", "49 dollars a seat"]);
        assert!(unsourced && figure);
        // A SAY line that cites nothing goes; a "not in your knowledge" one needs no source.
        let none = prompt::Answer { question: "Q".into(), say: Some("Yes, it does.".into()), ..Default::default() };
        assert_eq!(keep_cited(&none, &sources, &said), (None, vec![], true, false));
        let nikb = prompt::Answer { question: "Q".into(), say: Some("I'll confirm and come back to you.".into()), not_in_kb: true, ..Default::default() };
        assert_eq!(keep_cited(&nikb, &sources, &said).0.as_deref(), Some("I'll confirm and come back to you."));
    }

    #[test]
    fn the_time_to_card_adds_up_and_reads_without_content() {
        // 900 ms to close the line, 300 queued, 600 for the turn; the request left 40 ms after
        // the batch was taken, first words at 1,100, card at 1,400.
        let t = card_time(900, 300, 600, 40, 1_100, 900 + 300 + 600 + 1_400, false);
        assert_eq!((t.request_ms, t.ai_ms, t.card_ms), (40, 1_060, 300));
        assert_eq!(t.line_ms + t.queue_ms + t.turn_ms + t.request_ms + t.ai_ms + t.card_ms, t.total_ms);
        assert_eq!(t.to_string(), "3200 ms = line 900 + queue 300 + turn 600 + request 40 + first words 1060 + card 300 (quick)");
        // Marks that were never set, or out of order, still add up.
        let odd = card_time(500, 0, 0, u64::MAX, u64::MAX, 2_500, true);
        assert_eq!(odd.request_ms + odd.ai_ms + odd.card_ms, 2_000);
        assert!(odd.to_string().ends_with("(second pass)"));

        assert_eq!(median_and_p90(&[]), None);
        assert_eq!(median_and_p90(&[2_000]), Some((2_000, 2_000)));
        assert_eq!(median_and_p90(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), Some((5, 9)));
    }

    #[test]
    fn the_second_pass_always_runs_when_the_rep_asks() {
        let question = Trigger::Question("Do you support single sign-on?".into());
        assert!(!runs_second_pass(&question, false), "off by default for the prospect's questions");
        assert!(runs_second_pass(&question, true));
        assert!(runs_second_pass(&Trigger::HelpNow, false), "asked for: always");
        assert!(!runs_second_pass(&Trigger::ChecklistOnly, true));

        let answer = |say: Option<&str>, not_in_kb: bool| prompt::Answer {
            question: "Q".into(),
            say: say.map(Into::into),
            bullets: vec![],
            source: None,
            not_in_kb,
            ..Default::default()
        };
        assert!(quick_stands(&answer(Some("Yes, with SAML."), false), true));
        assert!(quick_stands(&answer(None, true), false), "nobody asked: \"not in your knowledge\" stands");
        assert!(!quick_stands(&answer(None, true), true), "the rep asked: the second pass may still find it");
        assert!(!quick_stands(&answer(None, false), true), "a question with no answer never stands");
    }

    #[test]
    fn a_turn_ends_when_forced_or_too_long() {
        let t0 = Instant::now();
        let mut turn = Turn::default();
        turn.add(said("Do you support Azure DevOps?", 1_000), t0);
        // Help, or the rep answering, sends it at once.
        assert_eq!(turn.take(t0 + Duration::from_millis(50), true).0.len(), 1);
        // A draft with nothing waiting doesn't start a turn.
        turn.speaking(t0);
        assert!(turn.is_empty());
        // Drafts can't hold a turn for ever.
        turn.add(said("So in our environment", 1_000), t0);
        for s in 1..25 {
            turn.speaking(t0 + Duration::from_secs(s));
        }
        assert!(turn.take(t0 + TURN_MAX - Duration::from_millis(1), false).0.is_empty());
        assert_eq!(turn.take(t0 + TURN_MAX, false).0.len(), 1);
    }

    #[test]
    fn triggers() {
        let long = CHECKLIST_EVERY + Duration::from_secs(1);
        let short = Duration::from_secs(1);
        assert_eq!(decide(true, "", false, false, short), Some(Trigger::HelpNow));
        assert_eq!(decide(false, "Price?", false, false, short), Some(Trigger::Question("Price?".into())));
        // Salesperson speech checks the checklist, rate-limited.
        assert_eq!(decide(false, "", true, true, long), Some(Trigger::ChecklistOnly));
        assert_eq!(decide(false, "", true, true, short), None);
        assert_eq!(decide(false, "", true, false, long), None, "nothing left to tick");
        assert_eq!(decide(false, "", false, true, long), None, "nothing new said");
    }
}

/// The connection failed or timed out (as opposed to an answer from the server).
pub fn is_network(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_connect() || r.is_timeout() || r.is_request()))
}

fn short_network(e: &anyhow::Error) -> &'static str {
    if e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_timeout())) {
        "it timed out"
    } else {
        "no connection"
    }
}

#[cfg(test)]
mod number_check_tests {
    use super::*;

    #[test]
    fn a_card_from_a_saved_answer_is_recognised() {
        let saved = vec![
            SavedAnswer { question: "Do you support single sign-on?".into(), answer: " Not yet: SAML is planned. ".into(), at: 10 },
            SavedAnswer { question: "What is your uptime?".into(), answer: "x".repeat(APPROVED_VERBATIM_CHARS + 1), at: 20 },
        ];
        // Short: shown word for word.
        let a = approved_for(Some("Do you support single sign-on?"), &saved, false).unwrap();
        assert_eq!((a.text.as_deref(), a.at), (Some("Not yet: SAML is planned."), 10));
        assert_eq!(approved_for(Some("do you support single sign-on"), &saved, false).unwrap().at, 10);
        // Too long to read at a glance: marked only.
        assert_eq!(approved_for(Some("What is your uptime?"), &saved, false).unwrap().text, None);
        // A file's heading, or no source: not a saved answer.
        assert_eq!(approved_for(Some("Pricing"), &saved, false), None);
        assert_eq!(approved_for(None, &saved, false), None);
    }

    #[test]
    fn a_saved_answer_shows_without_its_other_wordings_and_in_full_when_chosen() {
        let body = "I'm a product leader and three-time founder.\n\nWhat ties it together: I own products end to end.";
        let long = format!("{body} {}", "More. ".repeat(80));
        let saved = vec![
            SavedAnswer { question: "Tell me about yourself.".into(), answer: format!("{body}\n\nAlso asked as: who are you, introduce yourself."), at: 1 },
            SavedAnswer { question: "Walk me through your CV.".into(), answer: format!("{long}\n\nAlso asked as: your resume.\n\nSource: https://example.com/cv"), at: 2 },
        ];
        // The other wordings are for matching: never on the card, never counted.
        let a = approved_for(Some("Tell me about yourself."), &saved, false).unwrap();
        assert_eq!(a.text.as_deref(), Some(body));
        // Long: the AI's wording by default, the saved words in full when the rep chose it.
        assert_eq!(approved_for(Some("Walk me through your CV."), &saved, false).unwrap().text, None);
        let full = approved_for(Some("Walk me through your CV."), &saved, true).unwrap().text.unwrap();
        assert!(full.starts_with(body) && full.ends_with("Source: https://example.com/cv") && !full.contains("Also asked as"));
        assert!(full.chars().count() > APPROVED_VERBATIM_CHARS);
        // An answer that only had other wordings has no words to show.
        assert_eq!(saved_answer_words("Also asked as: x."), "");
    }

    #[test]
    fn a_source_named_a_little_differently_still_finds_its_saved_answer() {
        let q = |question: &str| SavedAnswer { question: question.into(), answer: format!("{question} answer"), at: 1 };
        let saved = vec![q("How do you prioritize?"), q("What's your biggest failure?"), q("What's Lighthouse? Is it still running?"), q("What do you know about Globex?"), q("What do you know about us?")];
        let found = |s: &str| approved_for(Some(s), &saved, true).and_then(|a| a.text);
        // Under the learned answers' heading, in any form the AI writes it.
        assert_eq!(found("Learned answers > How do you prioritize?").as_deref(), Some("How do you prioritize? answer"));
        assert_eq!(found("Learned answers: How do you prioritize").as_deref(), Some("How do you prioritize? answer"));
        assert_eq!(found("# Learned answers / ## What's your biggest failure?").as_deref(), Some("What's your biggest failure? answer"));
        // Words added around the question, or part of it.
        assert_eq!(found("Saved answer: how do you prioritize? (interview)").as_deref(), Some("How do you prioritize? answer"));
        assert_eq!(found("What's Lighthouse?").as_deref(), Some("What's Lighthouse? Is it still running? answer"));
        // The longest question the source contains wins.
        assert_eq!(found("What do you know about Globex?").as_deref(), Some("What do you know about Globex? answer"));
        // Too vague, or fitting several: none.
        assert_eq!(found("Learned answers"), None);
        assert_eq!(found("What do you know about"), None);
        assert_eq!(found("Pricing"), None);
        assert_eq!(found("prioritizing"), None);
    }

    #[test]
    fn saved_questions_go_first_numbered_and_a_number_becomes_the_answer() {
        let s = |q: &str, a: &str| SavedAnswer { question: q.into(), answer: a.into(), at: 1 };
        let saved = vec![
            s("Tell me about yourself.", "I'm a product builder. Grew it to $2M.\n\nAlso asked as: who are you, introduce yourself."),
            s("Empty one?", "Also asked as: nothing else."),
            s("Salary?", "Flexible."),
        ];
        let block = saved_block(&saved);
        assert_eq!(block, "<saved_answers>\n[S1] Tell me about yourself. (also asked as: who are you; introduce yourself)\n[S3] Salary?\n</saved_answers>");
        assert!(with_saved("<knowledge_base>x</knowledge_base>", &saved).ends_with("</saved_answers>\n\n<knowledge_base>x</knowledge_base>"));
        assert_eq!(with_saved("kb", &[]), "kb");
        // S1: its words in full, its question the source, nothing the model wrote.
        let a = prompt::Answer { question: "Can you introduce yourself?".into(), saved: Some(1), bullets: vec!["x".into()], ..Default::default() };
        let a = resolve_saved(a, &saved);
        assert_eq!((a.say.as_deref(), a.source.as_deref(), a.bullets.len()), (Some("I'm a product builder. Grew it to $2M."), Some("Tell me about yourself."), 0));
        assert_eq!(approved_for(a.source.as_deref(), &saved, true).unwrap().text.as_deref(), Some("I'm a product builder. Grew it to $2M."));
        // An answer with no words, or no such number: not a guess.
        for n in [2, 9] {
            let a = resolve_saved(prompt::Answer { question: "q".into(), saved: Some(n), ..Default::default() }, &saved);
            assert!(a.not_in_kb && a.say.is_none() && a.saved.is_none());
        }
        // Too many: the other wordings go first, and the block stays bounded.
        let many: Vec<SavedAnswer> = (0..400).map(|i| s(&format!("Question number {i} about something long enough?"), &format!("Words.\n\nAlso asked as: {}", "another way to ask it, ".repeat(5)))).collect();
        let b = saved_block(&many);
        assert!(b.len() <= SAVED_BLOCK_CHARS + 20 && !b.contains("also asked as") && b.contains("[S1] "));
    }

    #[test]
    fn a_question_typed_in_ask_finds_its_saved_answer_without_the_ai() {
        let q = |question: &str, also: &str| SavedAnswer { question: question.into(), answer: format!("{question} answer\n\nAlso asked as: {also}."), at: 1 };
        let saved = vec![
            q("Tell me about yourself.", "who are you, introduce yourself, your background"),
            q("What's your biggest failure?", "a mistake you made, biggest failure"),
            q("What are your salary expectations?", "salary, compensation"),
            q("What do you know about us?", "do you know our company"),
            q("What do you know about Globex?", "do you know our company"),
        ];
        let found = |t: &str| saved_for_question(t, &saved).map(|s| s.question.as_str());
        // The question itself, or one of its other wordings, in any case or punctuation.
        assert_eq!(found("Introduce yourself"), Some("Tell me about yourself."));
        assert_eq!(found("tell me about yourself"), Some("Tell me about yourself."));
        assert_eq!(found("What's your BIGGEST failure"), Some("What's your biggest failure?"));
        // A wording inside a slightly longer question.
        assert_eq!(found("Can you introduce yourself?"), Some("Tell me about yourself."));
        assert_eq!(found("Salary?"), Some("What are your salary expectations?"));
        // A question about the call that only mentions a wording: left to the AI.
        assert_eq!(found("What did he say about his biggest failure?"), None);
        assert_eq!(found("Did they ask about salary on this call?"), None);
        // Two saved answers equally: none.
        assert_eq!(found("Do you know our company?"), None);
        assert_eq!(found("What do you know about Globex?"), Some("What do you know about Globex?"));
        assert_eq!(found("pricing"), None);
        assert_eq!(found(""), None);
    }
    use std::collections::HashSet;

    fn answer(say: Option<&str>, bullets: &[&str], source: Option<&str>) -> prompt::Answer {
        prompt::Answer {
            question: "q".into(),
            say: say.map(String::from),
            bullets: bullets.iter().map(|b| b.to_string()).collect(),
            source: source.map(String::from),
            not_in_kb: false,
            ..Default::default()
        }
    }

    #[test]
    fn numbers_ignore_separators_and_french_spacing() {
        assert_eq!(prompt::numbers_in("Team is $1,500 a year, 99.9% uptime, SOC 2"), vec!["1500", "99.9", "2"]);
        // A decimal is never read as a bigger number, in any of the three languages' spellings.
        assert_eq!(prompt::numbers_in("99,9 % · 1.500 € · 1 500 € · 1,500.50 · 0.125 · 2.0 · macOS 14.4.1 · 1.5"), vec!["99.9", "1500", "1500", "1500.5", "0.125", "2", "14.4.1", "1.5"]);
        assert_eq!(prompt::numbers_in("1 500 € par an, 1\u{202f}500 aussi"), vec!["1500", "1500"]);
        assert_eq!(prompt::numbers_in("in 2 weeks, 30 days"), vec!["2", "30"]);
        assert_eq!(prompt::numbers_in("no numbers here"), Vec::<String>::new());
    }

    #[test]
    fn sentences_keep_decimals_together() {
        assert_eq!(prompt::sentences("It costs 1.5 dollars. Yes! Done"), vec!["It costs 1.5 dollars.", "Yes!", "Done"]);
    }

    #[test]
    fn a_number_from_neither_the_docs_nor_the_call_is_removed() {
        let allowed: HashSet<String> = ["49", "3", "25"].iter().map(|s| s.to_string()).collect();
        let a = answer(
            Some("It's $49 a seat from 3 seats. Discounts reach 40% for 100 seats."),
            &["25 call-hours a seat", "SLA of 99.95%", "Pooled across the team"],
            Some("Pricing"),
        );
        let (say, bullets, removed) = keep_backed_numbers(&a, true, &allowed);
        assert_eq!(say.as_deref(), Some("It's $49 a seat from 3 seats."));
        assert_eq!(bullets, vec!["25 call-hours a seat", "Pooled across the team"]);
        assert!(removed);
    }

    #[test]
    fn while_streaming_an_unbacked_figure_never_shows() {
        let allowed: HashSet<String> = HashSet::new();
        // SAY still arriving: its text waits from the first digit on.
        let (say, _, removed) = keep_backed_numbers(&answer(Some("It costs 12"), &[], None), false, &allowed);
        assert_eq!(say.as_deref(), Some("It costs"));
        assert!(!removed, "only a finished answer counts as removed");
        // A finished point is dropped, the one arriving is cut at its digit.
        let (_, bullets, _) = keep_backed_numbers(&answer(Some("Yes."), &["Up to 50 repos", "Runs every 6"], None), false, &allowed);
        assert_eq!(bullets, vec!["Runs every "]);
    }

    #[test]
    fn a_number_the_prospect_said_may_be_repeated() {
        let mut allowed: HashSet<String> = HashSet::new();
        allowed.extend(prompt::numbers_in("We have 200 developers"));
        let (say, _, removed) = keep_backed_numbers(&answer(Some("For your 200 developers, yes."), &[], Some("Plans")), true, &allowed);
        assert_eq!(say.as_deref(), Some("For your 200 developers, yes."));
        assert!(!removed);
    }
}
