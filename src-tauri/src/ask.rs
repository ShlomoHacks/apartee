//! The grounded "ask" engine (build plan, card 5.1): one request type behind
//! the copilot's ask box (5.2), the quick prompts that need AI (5.3), "Ask
//! about this call" on a saved recording (5.4) and "Ask" across every call
//! on Home (5.5).
//!
//! It sends the question, the knowledge (whole, or the best-matching
//! sections) and the transcript, each line numbered (L1, L2…). For one call
//! (in progress or saved) that is the whole call and the prospect's other
//! calls, so a question in the rep's own words ("what did Alice say about
//! their stack?") is answered from everything said, not from lines that
//! happen to share its words. Only what doesn't fit is narrowed by word
//! match, on the Mac. Across every call (Home), lines are picked by word match. The answer follows the live copilot's
//! rules: up to 3 points, "Not in your knowledge" rather than a guess, a CHECK
//! line for what the knowledge doesn't confirm, the SOURCE heading, and the
//! numbers of the transcript lines used, which become links.

use std::collections::HashSet;

use serde::Serialize;

use crate::copilot::kb::{KnowledgeBase, Query, EXCERPT_BUDGET_CHARS};
use crate::copilot::prompt::{AnswerParser, Parsed};
use crate::insights;
use crate::listen::TranscriptLine;
use crate::speakers::SpeakerNames;
use crate::store::{RecordingMeta, Store};

/// Transcript sent for one call: the call asked about, whole up to this many characters
/// (well over an hour of talk), then the prospect's other calls, newest first, whole while
/// they fit. With the knowledge excerpts this stays well within one request's size.
const CALL_BUDGET_CHARS: usize = 100_000;
const OTHER_CALLS_BUDGET_CHARS: usize = 80_000;
/// The prospect's other calls looked at, newest first.
const MAX_OTHER_CALLS: usize = 30;
/// Lines kept from a call that doesn't fit whole (with their neighbours).
const MATCHED_LINES: usize = 14;
/// Calls looked at for "all calls", newest first.
const MAX_CALLS: usize = 120;
const MAX_LINE_CHARS: usize = 400;

/// Where the transcript excerpts come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Scope {
    /// The recording in progress: its recent lines plus matching earlier ones.
    Live { project_id: String, recording_id: String },
    /// One saved recording: its matching lines.
    Recording { project_id: String, recording_id: String },
    /// Every call on this Mac: the best matching lines.
    AllCalls,
}

/// A transcript line the answer used: a link to that moment.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LineRef {
    pub project_id: String,
    pub recording_id: String,
    pub project_name: String,
    pub recording_title: String,
    pub started_at: u64,
    pub at_ms: u64,
    pub text: String,
}

/// One numbered excerpt line.
#[derive(Debug, Clone)]
struct Excerpt {
    r: LineRef,
    speaker: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AskAnswer {
    pub question: String,
    /// One or two sentences to say to the client, when the answer is for them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    pub bullets: Vec<String>,
    pub source: Option<String>,
    pub source_verified: bool,
    pub not_in_kb: bool,
    pub check: Option<String>,
    /// The transcript lines used, in call order.
    pub refs: Vec<LineRef>,
    /// The saved answer it is, or came from (set by the caller, which has the saved answers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved: Option<crate::copilot::Approved>,
}

/// "Me", a named or numbered voice ("Alice, client", "Speaker 2") when the call's voices
/// are known, else the side.
fn speaker_label(line: &TranscriptLine, listen_only: bool, names: Option<&SpeakerNames>) -> String {
    match (line.speaker, line.voice, names) {
        (crate::audio::Speaker::Me, _, _) => "Me".into(),
        (_, Some(v), Some(names)) => crate::speakers::prompt_label(v, names),
        _ if listen_only => "Call".into(),
        _ => "Client".into(),
    }
}

/// How well a line matches the question: the share of the question's words it has.
fn score(question: &HashSet<String>, line: &str) -> f64 {
    if question.is_empty() {
        return 0.0;
    }
    let w = insights::words(line);
    question.intersection(&w).count() as f64 / question.len() as f64
}

fn excerpt(meta: &RecordingMeta, project_name: &str, line: &TranscriptLine, names: Option<&SpeakerNames>) -> Excerpt {
    let text: String = line.text.chars().take(MAX_LINE_CHARS).collect();
    Excerpt {
        speaker: speaker_label(line, meta.mode == crate::store::Mode::Listen, names),
        r: LineRef {
            project_id: meta.project_id.clone(),
            recording_id: meta.id.clone(),
            project_name: project_name.to_string(),
            recording_title: meta.title.clone(),
            started_at: meta.started_at,
            at_ms: line.start_ms,
            text,
        },
    }
}

/// The best matching lines of one recording, each with the line before it for context.
fn matching(lines: &[TranscriptLine], q: &HashSet<String>, keep: usize) -> Vec<usize> {
    let mut scored: Vec<(usize, f64)> = lines.iter().enumerate().map(|(i, l)| (i, score(q, &l.text))).filter(|(_, s)| *s > 0.0).collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut picked: Vec<usize> = Vec::new();
    for (i, _) in scored.into_iter().take(keep) {
        if i > 0 && !picked.contains(&(i - 1)) {
            picked.push(i - 1);
        }
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    picked.sort_unstable();
    picked
}

/// What a line costs in the request: its text (cut like `excerpt` does) and its label.
fn line_chars(line: &TranscriptLine) -> usize {
    line.text.chars().count().min(MAX_LINE_CHARS) + 40
}

fn call_chars(lines: &[TranscriptLine]) -> usize {
    lines.iter().map(line_chars).sum()
}

/// A whole call when it fits the budget. A longer one keeps the lines that match the
/// question, then its most recent lines until the budget is used.
fn whole_or_narrowed(lines: &[TranscriptLine], q: &HashSet<String>, budget: usize) -> Vec<usize> {
    if call_chars(lines) <= budget {
        return (0..lines.len()).collect();
    }
    let mut idx = matching(lines, q, MATCHED_LINES);
    let mut used: usize = idx.iter().map(|&i| line_chars(&lines[i])).sum();
    for i in (0..lines.len()).rev() {
        if idx.contains(&i) {
            continue;
        }
        used += line_chars(&lines[i]);
        if used > budget {
            break;
        }
        idx.push(i);
    }
    idx.sort_unstable();
    idx
}

/// Pick the transcript excerpts for a scope (no AI).
fn excerpts(store: &Store, scope: &Scope, question: &str) -> Vec<Excerpt> {
    let q = insights::words(question);
    let project_name = |id: &str| store.get_project(id).map(|p| p.name).unwrap_or_default();
    let meta_of = |p: &str, r: &str| store.list_recordings(p).ok().and_then(|l| l.into_iter().find(|m| m.id == r));
    match scope {
        Scope::Live { project_id, recording_id } | Scope::Recording { project_id, recording_id } => {
            let Some(meta) = meta_of(project_id, recording_id) else { return vec![] };
            let name = project_name(project_id);
            let spoken = |r: &str| -> (Vec<TranscriptLine>, SpeakerNames) {
                let lines = store.transcript(project_id, r).into_iter().filter(|l| !l.partial && !l.text.trim().is_empty()).collect();
                (lines, store.speaker_names(project_id, r))
            };
            // The prospect's other calls, newest first: whole while they fit, then only
            // the lines that match the question.
            let mut others: Vec<RecordingMeta> = store.list_recordings(project_id).unwrap_or_default().into_iter().filter(|m| m.id != *recording_id).collect();
            others.sort_by(|a, b| b.started_at.cmp(&a.started_at));
            let mut left = OTHER_CALLS_BUDGET_CHARS;
            let mut earlier: Vec<(u64, Vec<Excerpt>)> = Vec::new();
            for m in others.into_iter().take(MAX_OTHER_CALLS) {
                let (lines, names) = spoken(&m.id);
                let size = call_chars(&lines);
                let idx = if size <= left {
                    left -= size;
                    (0..lines.len()).collect()
                } else {
                    matching(&lines, &q, MATCHED_LINES)
                };
                if !idx.is_empty() {
                    earlier.push((m.started_at, idx.into_iter().map(|i| excerpt(&m, &name, &lines[i], Some(&names))).collect()));
                }
            }
            // In the order they happened; the call asked about comes last.
            earlier.sort_by_key(|(at, _)| *at);
            let mut out: Vec<Excerpt> = earlier.into_iter().flat_map(|(_, e)| e).collect();
            let (lines, names) = spoken(recording_id);
            out.extend(whole_or_narrowed(&lines, &q, CALL_BUDGET_CHARS).into_iter().map(|i| excerpt(&meta, &name, &lines[i], Some(&names))));
            out
        }
        Scope::AllCalls => {
            // Every call's best lines, then the best of all.
            let mut calls: Vec<(RecordingMeta, String)> = store
                .list_projects()
                .into_iter()
                .flat_map(|p| {
                    let name = p.project.name.clone();
                    store.list_recordings(&p.project.id).unwrap_or_default().into_iter().map(move |m| (m, name.clone()))
                })
                .collect();
            calls.sort_by(|a, b| b.0.started_at.cmp(&a.0.started_at));
            let mut scored: Vec<(f64, Excerpt)> = Vec::new();
            for (meta, name) in calls.into_iter().take(MAX_CALLS) {
                let lines: Vec<TranscriptLine> = store.transcript(&meta.project_id, &meta.id).into_iter().filter(|l| !l.partial).collect();
                for i in matching(&lines, &q, 3) {
                    scored.push((score(&q, &lines[i].text), excerpt(&meta, &name, &lines[i], None)));
                }
            }
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut out: Vec<Excerpt> = scored.into_iter().take(MATCHED_LINES * 2).map(|(_, e)| e).collect();
            out.sort_by(|a, b| (b.r.started_at, a.r.at_ms).cmp(&(a.r.started_at, b.r.at_ms)));
            out
        }
    }
}

fn date(ms: u64) -> String {
    chrono_like_date(ms)
}

/// "2026-11-10" from ms since 1970 (UTC), without a date library.
fn chrono_like_date(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// The request's user message: knowledge, numbered call excerpts, the question.
fn message(knowledge: Option<&str>, lines: &[Excerpt], question: &str, language: &str, scope: &Scope) -> String {
    // During a call, the knowledge sections are picked by what was just said too, like the
    // copilot's: a quick prompt's question ("handle the concern the client raised") names
    // nothing to search for by itself.
    let recent: Vec<&str> = if matches!(scope, Scope::Live { .. }) { lines.iter().rev().take(8).map(|e| e.r.text.as_str()).collect() } else { Vec::new() };
    // The call asked about (None across every call).
    let this_call = match scope {
        Scope::Live { recording_id, .. } | Scope::Recording { recording_id, .. } => Some(recording_id.as_str()),
        Scope::AllCalls => None,
    };
    let mut s = String::new();
    match knowledge {
        Some(k) if !k.trim().is_empty() => {
            let kb = KnowledgeBase::new(k);
            let block = if kb.is_whole() {
                format!("<knowledge_base>\n{}\n</knowledge_base>", k.trim())
            } else {
                let q = Query { latest: question, now_showing: None, recent: &recent, also: None };
                let ex = kb.excerpts(&q, EXCERPT_BUDGET_CHARS).unwrap_or_default();
                format!("<knowledge_base_excerpts>\n{ex}\n</knowledge_base_excerpts>")
            };
            s.push_str(&block);
            s.push_str("\n\n");
        }
        _ => s.push_str("<knowledge_base>\n(empty)\n</knowledge_base>\n\n"),
    }
    let what = match scope {
        Scope::Live { .. } => "the call in progress, marked \"this call\", and before it the earlier calls with the same prospect, each line with its date. Labels: Me is the salesperson; the others are the people on the call, by name when known",
        Scope::Recording { .. } => "one saved call, marked \"this call\", and the other calls with the same prospect, each line with its date. Labels: Me is the salesperson; the others are the people on the call, by name when known",
        Scope::AllCalls => "the salesperson's past calls (the lines that best match the question, newest calls first)",
    };
    s.push_str(&format!("<call_excerpts from=\"{what}\">\n"));
    if lines.is_empty() {
        s.push_str("(no matching lines)\n");
    }
    for (i, e) in lines.iter().enumerate() {
        let place = match this_call {
            None => format!("{} · {} · {} · ", e.r.project_name, date(e.r.started_at), clock(e.r.at_ms)),
            Some(id) if e.r.recording_id == id => format!("this call · {} · ", clock(e.r.at_ms)),
            Some(_) => format!("{} · {} · ", date(e.r.started_at), clock(e.r.at_ms)),
        };
        s.push_str(&format!("L{} [{place}{}] {}\n", i + 1, e.speaker, e.r.text.trim()));
    }
    s.push_str("</call_excerpts>\n\n");
    s.push_str(&format!("Question from the salesperson: {}\n\nAnswer language: {}", question.trim(), crate::copilot::prompt::language_name(language)));
    s
}

/// "LINES: L2, L7" → [1, 6] (0-based, within `count`).
fn parse_lines(text: &str, count: usize) -> Vec<usize> {
    let mut out: Vec<usize> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("LINES:"))
        .flat_map(|rest| rest.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.trim().trim_start_matches(['L', 'l']).parse::<usize>().ok()))
        .filter(|n| *n >= 1 && *n <= count)
        .map(|n| n - 1)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Ask: the excerpts are picked here, the AI writes the answer.
pub async fn ask(
    provider: &crate::copilot::Provider,
    store: &Store,
    knowledge: Option<&str>,
    saved: &[crate::copilot::SavedAnswer],
    scope: &Scope,
    question: &str,
    language: &str,
    style: Option<&str>,
) -> anyhow::Result<AskAnswer> {
    let question = question.trim();
    if question.is_empty() {
        anyhow::bail!("type a question");
    }
    let lines = excerpts(store, scope, question);
    answer(provider, knowledge, saved, lines, scope, question, language, style).await
}

/// The same request with the knowledge only, no call lines: a written answer for the client
/// (closer.rs) must come from the knowledge, not from what was said on a call.
pub async fn ask_knowledge(
    provider: &crate::copilot::Provider,
    knowledge: Option<&str>,
    saved: &[crate::copilot::SavedAnswer],
    question: &str,
    language: &str,
    style: Option<&str>,
) -> anyhow::Result<AskAnswer> {
    let question = question.trim();
    if question.is_empty() {
        anyhow::bail!("type a question");
    }
    let scope = Scope::Recording { project_id: String::new(), recording_id: String::new() };
    answer(provider, knowledge, saved, Vec::new(), &scope, question, language, style).await
}

async fn answer(
    provider: &crate::copilot::Provider,
    knowledge: Option<&str>,
    saved: &[crate::copilot::SavedAnswer],
    lines: Vec<Excerpt>,
    scope: &Scope,
    question: &str,
    language: &str,
    style: Option<&str>,
) -> anyhow::Result<AskAnswer> {
    // The saved questions first, numbered: a question that is one of them gets it (`SAVED: S4`).
    let user = crate::style::apply(crate::copilot::with_saved(&message(knowledge, &lines, question, language, scope), saved), style);
    let client = crate::copilot::anthropic::http_client();
    let started = std::time::Instant::now();
    let text = provider.complete(&client, crate::prompts::Task::Ask, &user, 500).await?;
    let mut parser = AnswerParser::default();
    parser.push(&text);
    parser.push("\n");
    let headings = knowledge.map(crate::copilot::prompt::headings).unwrap_or_default();
    let answer = match parser.state() {
        // A saved answer named by its number: its own words, its question the source.
        Parsed::Answer(a) if a.saved.is_some() => {
            let a = crate::copilot::resolve_saved(a, saved);
            AskAnswer { question: a.question.clone(), say: a.say.clone(), bullets: vec![], source: a.source.clone(), source_verified: !a.not_in_kb, not_in_kb: a.not_in_kb, check: None, refs: vec![], approved: None }
        }
        Parsed::Answer(a) => AskAnswer {
            question: if a.question.trim().is_empty() { question.to_string() } else { a.question.clone() },
            source_verified: a.source.as_deref().is_some_and(|s| crate::copilot::prompt::source_is_known(s, &headings)),
            source: a.source.clone(),
            say: a.say.clone(),
            not_in_kb: a.not_in_kb,
            check: a.check.clone(),
            refs: if a.not_in_kb { vec![] } else { parse_lines(&text, lines.len()).into_iter().map(|i| lines[i].r.clone()).collect() },
            bullets: a.bullets.clone(),
            approved: None,
        },
        _ => AskAnswer { question: question.to_string(), say: None, bullets: vec![], source: None, source_verified: false, not_in_kb: true, check: None, refs: vec![], approved: None },
    };
    // Counts only: never the question or what was said.
    log::info!(
        "ask ({}): {} call lines, {} characters sent, {} in {} ms",
        match scope {
            Scope::Live { .. } => "live",
            Scope::Recording { .. } => "recording",
            Scope::AllCalls => "all calls",
        },
        lines.len(),
        user.chars().count(),
        if answer.not_in_kb { "not in the knowledge" } else { "answered" },
        started.elapsed().as_millis()
    );
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Speaker;

    fn line(id: u64, speaker: Speaker, text: &str) -> TranscriptLine {
        TranscriptLine { id, speaker, text: text.into(), start_ms: id * 10_000, end_ms: id * 10_000 + 900, latency_ms: 0, partial: false, voice: None, voice_pending: false, voice_update: false, voice_fixed: false, voice_shares: Vec::new() }
    }

    #[test]
    fn picks_the_matching_lines_with_the_line_before() {
        let lines = vec![
            line(0, Speaker::Me, "Let me show you the dashboard."),
            line(1, Speaker::Client, "Nice. What about single sign-on?"),
            line(2, Speaker::Me, "We support SAML single sign-on with Okta."),
            line(3, Speaker::Client, "And pricing for twenty seats?"),
        ];
        let q = insights::words("Did they ask about single sign-on?");
        assert_eq!(matching(&lines, &q, 2), vec![0, 1, 2]);
    }

    #[test]
    fn a_call_that_fits_is_sent_whole_and_a_longer_one_keeps_matches_and_the_end() {
        let lines: Vec<TranscriptLine> = (0..10)
            .map(|i| line(i, Speaker::Client, if i == 1 { "We run everything on Kubernetes in Azure." } else { "Some other sentence about the weather today." }))
            .collect();
        let q = insights::words("Which stack do they run on, Kubernetes?");
        assert_eq!(whole_or_narrowed(&lines, &q, 10_000), (0..10).collect::<Vec<_>>(), "fits: every line, whatever its words");
        let one = line_chars(&lines[0]);
        // Room for about five lines: the match (with the line before it) and the latest ones.
        let kept = whole_or_narrowed(&lines, &q, one * 5);
        assert!(kept.contains(&1) && kept.contains(&9), "{kept:?}");
        assert!(!kept.contains(&4), "the middle goes first: {kept:?}");
    }

    #[test]
    fn voices_are_labelled_by_name_when_known() {
        let mut l = line(1, Speaker::Client, "We use Azure DevOps.");
        assert_eq!(speaker_label(&l, false, None), "Client");
        l.voice = Some(2);
        let names = SpeakerNames::default();
        assert_eq!(speaker_label(&l, false, Some(&names)), crate::speakers::prompt_label(2, &names));
        assert_eq!(speaker_label(&line(2, Speaker::Me, "Sure."), false, Some(&names)), "Me");
    }

    #[test]
    fn line_numbers_from_the_answer() {
        assert_eq!(parse_lines("Q: x\n- a\nLINES: L3, L1, l9\n", 5), vec![0, 2]);
        assert!(parse_lines("Q: x\n- a\n", 5).is_empty());
    }

    #[test]
    fn dates_without_a_library() {
        assert_eq!(chrono_like_date(0), "1970-01-01");
        assert_eq!(chrono_like_date(1_794_268_800_000), "2026-11-10");
    }
}
