//! The copilot prompt, the request body, and the parser for the model's
//! line-based answer. All pure, all unit tested.

use serde::Serialize;
use serde_json::{json, Value};

/// Bump when the prompt changes, so results can be compared across versions.
pub const PROMPT_VERSION: &str = "copilot-v14";

/// Instructions for the rolling summary of older conversation.
pub fn summary_message(previous: Option<&str>, lines: &[ContextLine]) -> String {
    let mut s = String::new();
    if let Some(p) = previous.map(str::trim).filter(|p| !p.is_empty()) {
        s.push_str("<previous_summary>\n");
        s.push_str(p);
        s.push_str("\n</previous_summary>\n\n");
    }
    s.push_str("<new_lines>\n");
    for l in lines {
        match l.voice {
            Some(v) if l.speaker_is_client => s.push_str(&format!("[{v}] ")),
            _ => s.push_str(if l.speaker_is_client { "[Client] " } else { "[Me] " }),
        }
        s.push_str(l.text.trim());
        s.push('\n');
    }
    s.push_str("</new_lines>");
    s
}

/// Request body. Instructions, the company knowledge base and the prospect
/// brief come first and are cached; the transcript (which changes every call)
/// comes after the cache breakpoint.
/// `kb_block` is the knowledge-base block from `kb::KnowledgeBase::system_block`.
/// With the instructions in it: for the developer evals (the app sends `data_body`, and
/// `Provider` puts the instructions first).
#[cfg(test)]
pub fn request_body(model: &str, kb_block: &str, prospect: Option<&str>, user_message: &str) -> Value {
    with_blocks(model, vec![json!({ "type": "text", "text": crate::prompts::instructions(crate::prompts::Task::Copilot) })], kb_block, prospect, user_message)
}

/// `request_body` in cited mode: the instructions for numbered sources.
#[cfg(test)]
pub fn request_body_cited(model: &str, kb_block: &str, prospect: Option<&str>, user_message: &str) -> Value {
    with_blocks(model, vec![json!({ "type": "text", "text": crate::prompts::instructions(crate::prompts::Task::CopilotCited) })], kb_block, prospect, user_message)
}

/// The same request without instructions, only this call's data (`Provider` puts the
/// instructions first).
pub fn data_body(model: &str, kb_block: &str, prospect: Option<&str>, user_message: &str) -> Value {
    with_blocks(model, Vec::new(), kb_block, prospect, user_message)
}

/// Room for the second pass: its thinking counts towards `max_tokens`.
pub const SECOND_PASS_MAX_TOKENS: u32 = 2_000;

/// The same request with thinking on, for the second pass (CTO audit, 17 Nov 2026: with
/// thinking the decision to answer is steady, 95% of real questions against 76%, at
/// about twice the delay).
pub fn data_body_thinking(model: &str, kb_block: &str, prospect: Option<&str>, user_message: &str) -> Value {
    let mut body = with_blocks(model, Vec::new(), kb_block, prospect, user_message);
    body["thinking"] = json!({ "type": "adaptive" });
    body["max_tokens"] = json!(SECOND_PASS_MAX_TOKENS);
    body
}

pub(super) fn with_blocks(model: &str, mut system: Vec<Value>, kb_block: &str, prospect: Option<&str>, user_message: &str) -> Value {
    system.push(json!({ "type": "text", "text": kb_block }));
    if let Some(p) = prospect.map(str::trim).filter(|p| !p.is_empty()) {
        system.push(json!({ "type": "text", "text": format!("<prospect_brief>\n{p}\n</prospect_brief>") }));
    }
    if let Some(last) = system.last_mut() {
        last["cache_control"] = json!({ "type": "ephemeral" });
    }
    json!({
        "model": model,
        "max_tokens": 700,
        "stream": true,
        // Latency over depth: no thinking, low effort.
        "thinking": { "type": "disabled" },
        "output_config": { "effort": "low" },
        "system": system,
        "messages": [ { "role": "user", "content": user_message } ]
    })
}

pub struct ContextLine<'a> {
    pub speaker_is_client: bool,
    pub text: &'a str,
    /// Separated voice label, e.g. "Speaker 2" or "Marc, our team".
    pub voice: Option<&'a str>,
}

pub fn language_name(code: &str) -> &'static str {
    match code {
        "fr" => "French",
        "es" => "Spanish",
        _ => "English",
    }
}

/// What a call is about.
pub enum Ask<'a> {
    /// New client words to check for a question.
    Latest(&'a str),
    /// Only checking checklist progress (no new client words).
    ChecklistOnly,
    /// The salesperson pressed "help me now".
    HelpNow,
}

pub struct MessageParts<'a> {
    pub transcript: &'a [ContextLine<'a>],
    pub already_answered: &'a [String],
    pub ask: Ask<'a>,
    pub language: &'a str,
    /// Checklist items not yet covered: (1-based number, text, is a question).
    /// Number, text, is a question, "what counts as an answer" (card 4.3).
    pub checklist_open: &'a [(usize, String, bool, Option<String>)],
    /// Summary of the call before the transcript window.
    pub earlier_summary: Option<&'a str>,
    /// What the salesperson says is being demoed now (set in the live view).
    pub now_showing: Option<&'a str>,
    /// Listen-only recording: voices are not separated.
    pub listen_only: bool,
    /// Knowledge-base sections picked for this call (large files only).
    pub kb_excerpts: Option<&'a str>,
}

pub fn user_message(p: &MessageParts) -> String {
    let mut s = String::new();
    if let Some(ex) = p.kb_excerpts {
        s.push_str("<knowledge_base_excerpts>\n");
        s.push_str(ex.trim());
        s.push_str("\n</knowledge_base_excerpts>\n\n");
    }
    if let Some(sum) = p.earlier_summary.map(str::trim).filter(|x| !x.is_empty()) {
        s.push_str("<earlier_in_the_call>\n");
        s.push_str(sum);
        s.push_str("\n</earlier_in_the_call>\n\n");
    }
    s.push_str("<transcript>\n");
    for l in p.transcript {
        match l.voice {
            Some(v) if l.speaker_is_client => {
                s.push('[');
                s.push_str(v);
                s.push_str("] ");
            }
            _ => s.push_str(if !l.speaker_is_client { "[Me] " } else if p.listen_only { "[Call] " } else { "[Client] " }),
        }
        s.push_str(l.text.trim());
        s.push('\n');
    }
    s.push_str("</transcript>\n\n<already_answered>\n");
    for q in p.already_answered {
        s.push_str("- ");
        s.push_str(q);
        s.push('\n');
    }
    s.push_str("</already_answered>\n\n");
    if !p.checklist_open.is_empty() {
        s.push_str("<checklist_not_yet_covered>\n");
        for (n, text, question, answer) in p.checklist_open {
            let counts = answer.as_deref().map(str::trim).filter(|a| !a.is_empty()).map(|a| format!(" (counts when: {a})")).unwrap_or_default();
            s.push_str(&format!("{n}. {}{}{counts}\n", if *question { "[question] " } else { "" }, text.trim()));
        }
        s.push_str("</checklist_not_yet_covered>\n\n");
    }
    if p.listen_only {
        s.push_str("Listen-only recording: voices are not separated.\n");
    }
    if let Some(topic) = p.now_showing.map(str::trim).filter(|t| !t.is_empty()) {
        s.push_str(&format!("Now showing: {topic}\n"));
    }
    match p.ask {
        Ask::Latest(latest) => s.push_str(&format!(
            "{} latest words: \"{}\"\n",
            if p.listen_only { "Call's" } else { "Client's" },
            latest.trim()
        )),
        Ask::ChecklistOnly => s.push_str("No new words from the client: answer NONE, then the DONE line if any item is covered.\n"),
        Ask::HelpNow => s.push_str("The salesperson pressed \"help me now\".\n"),
    }
    s.push_str(&format!("Answer language: {}", language_name(p.language)));
    s
}

/// Numbers from a "DONE: 2, 5" line.
pub fn parse_done(line: &str) -> Option<Vec<usize>> {
    parse_numbers(line, "DONE:")
}

/// "PARTLY: 3" (card 4.3): items started but not fully covered.
/// "SAVED: S4" (or "SAVED: 4", "SAVED: [S4]") gives 4 (pure).
pub fn parse_saved(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("SAVED:")?.trim().trim_start_matches('[').trim_end_matches(['.', ']']);
    let rest = rest.strip_prefix('S').or_else(|| rest.strip_prefix('s')).unwrap_or(rest);
    rest.trim().parse().ok().filter(|n| *n > 0)
}

pub fn parse_partly(line: &str) -> Option<Vec<usize>> {
    parse_numbers(line, "PARTLY:")
}

fn parse_numbers(line: &str, prefix: &str) -> Option<Vec<usize>> {
    let rest = line.strip_prefix(prefix)?;
    Some(rest.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.trim().parse().ok()).collect())
}

const FILLERS: &[&str] = &[
    "ok", "okay", "yeah", "yes", "yep", "no", "right", "sure", "great", "cool", "thanks", "thank you",
    "perfect", "exactly", "mm-hmm", "uh-huh", "got it", "i see", "nice", "oui", "non", "d'accord",
    "merci", "parfait", "super", "exactement", "très bien", "ok merci", "ah ok",
];

/// Segments not worth an API call: very short, or pure filler.
pub fn is_trivial(text: &str) -> bool {
    let cleaned: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' || c == '-' || c == ' ' { c } else { ' ' })
        .collect();
    let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = normalized.split(' ').filter(|w| !w.is_empty()).count();
    // A short segment ending in "?" can still be a question ("Is it SOC 2?").
    if text.trim_end().ends_with('?') && words >= 2 {
        return false;
    }
    words < 3 || FILLERS.contains(&normalized.as_str())
}

/// Headings of a Markdown file, used to check the model's SOURCE line.
pub fn headings(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .filter_map(|l| {
            let t = l.trim_start();
            if t.starts_with('#') {
                Some(t.trim_start_matches('#').trim().to_string()).filter(|h| !h.is_empty())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn norm(s: &str) -> String {
    s.to_lowercase()
        .replace('&', " and ")
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// True when the cited source matches a real heading of the knowledge base.
pub fn source_is_known(source: &str, headings: &[String]) -> bool {
    source_in(source, &normalised(headings))
}

/// The headings normalised once, for checking every streamed answer against them (audit C.7).
pub fn normalised(headings: &[String]) -> Vec<String> {
    headings.iter().map(|h| norm(h)).filter(|h| !h.is_empty()).collect()
}

/// `source_is_known` with headings already `normalised`.
pub fn source_in(source: &str, normalised: &[String]) -> bool {
    let s = norm(source);
    !s.is_empty() && normalised.iter().any(|h| *h == s || s.contains(h.as_str()) || h.contains(&s))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Answer {
    pub question: String,
    /// What the salesperson says now: one or two spoken sentences (the SAY line).
    pub say: Option<String>,
    pub bullets: Vec<String>,
    pub source: Option<String>,
    pub not_in_kb: bool,
    /// What the knowledge base does not confirm for the feature discussed.
    pub check: Option<String>,
    /// A code block copied from the knowledge base (build plan, card 3.7).
    pub code: Option<String>,
    /// The saved answer the question is (`SAVED: S4` gives 4): the app shows its words, the
    /// model writes none.
    pub saved: Option<usize>,
    /// Cited mode: the numbered sources the SAY line cites, and each bullet's (same order as
    /// `bullets`). Always empty outside cited mode. Never shown.
    #[serde(skip)]
    pub say_cites: Vec<usize>,
    #[serde(skip)]
    pub bullet_cites: Vec<Vec<usize>>,
}

/// Take the source numbers out of a line: "SAML with Okta [4, 7]." gives ("SAML with Okta.",
/// [4, 7]). Only brackets holding nothing but numbers count, wherever they are in the line.
pub fn strip_citations(text: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut cites: Vec<usize> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(len) = rest[open..].find(']') else { break };
        let inner = &rest[open + 1..open + len];
        let numbers_only = inner.chars().any(|c| c.is_ascii_digit()) && inner.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | ';' | ' '));
        if numbers_only {
            for n in inner.split(|c: char| !c.is_ascii_digit()).filter_map(|d| d.parse::<usize>().ok()) {
                if !cites.contains(&n) {
                    cites.push(n);
                }
            }
            // The space before the bracket goes with it: "Okta [4]." reads "Okta.".
            out.push_str(rest[..open].trim_end());
        } else {
            out.push_str(&rest[..open + len + 1]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    (out.trim().to_string(), cites)
}

/// The numbers a sentence may state in cited mode: those of the sections it cites, plus
/// those said on the call or in the prospect brief (`context`).
pub fn cited_numbers(cites: &[usize], sources: &[String], context: &std::collections::HashSet<String>) -> Option<std::collections::HashSet<String>> {
    let valid: Vec<&String> = cites.iter().filter_map(|n| n.checked_sub(1).and_then(|i| sources.get(i))).collect();
    if valid.is_empty() {
        return None;
    }
    let mut allowed = context.clone();
    for s in valid {
        allowed.extend(numbers_in(s));
    }
    Some(allowed)
}

const MAX_CODE_LINES: usize = 40;
const MAX_CODE_CHARS: usize = 2_000;

/// The numbers a text states (prices, limits, counts, versions, percentages), each in one
/// spelling (pure): "1,500", "1.500", "1 500" and "1500" are 1500; "99.9" and "99,9" are
/// 99.9 (never 999); "2.0" is 2; "1,500.50" is 1500.5; a version keeps its dots ("14.4.1").
/// A dot or comma before exactly three digits groups thousands, unless the number starts
/// with 0 ("0.125") or already has its decimals. A space groups only before exactly three
/// digits ("1 500 €").
pub fn numbers_in(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let digit = |k: usize| c.get(k).is_some_and(|d| d.is_ascii_digit());
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !c[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut whole = String::new();
        // The parts after a decimal point (several for a version: 14.4.1).
        let mut decimals: Vec<String> = Vec::new();
        loop {
            let start = i;
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
            let run: String = c[start..i].iter().collect();
            match decimals.last_mut() {
                Some(d) => d.push_str(&run),
                None => whole.push_str(&run),
            }
            if i >= c.len() {
                break;
            }
            let three = (1..=3).all(|k| digit(i + k)) && !digit(i + 4);
            if matches!(c[i], '.' | ',') && digit(i + 1) {
                if three && decimals.is_empty() && !whole.starts_with('0') {
                    // "1,500": thousands.
                } else {
                    decimals.push(String::new());
                }
                i += 1;
            } else if matches!(c[i], ' ' | '\u{a0}' | '\u{202f}') && three && decimals.is_empty() {
                i += 1;
            } else {
                break;
            }
        }
        // 2.0 is 2, 1.50 is 1.5; a version (two dots or more) stays as written.
        if decimals.len() == 1 {
            let d = decimals[0].trim_end_matches('0').to_string();
            decimals = if d.is_empty() { vec![] } else { vec![d] };
        }
        out.push(if decimals.is_empty() { whole } else { format!("{whole}.{}", decimals.join(".")) });
    }
    out
}

/// Every number this text states is in `allowed` (pure).
pub fn numbers_backed(text: &str, allowed: &std::collections::HashSet<String>) -> bool {
    numbers_in(text).iter().all(|n| allowed.contains(n))
}

/// A spoken line cut into sentences, each with its end mark (pure).
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (k, ch) in chars.iter().enumerate() {
        cur.push(*ch);
        if matches!(ch, '.' | '!' | '?') && chars.get(k + 1).is_none_or(|n| n.is_whitespace()) {
            out.push(cur.trim().to_string());
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Whitespace-insensitive: is this snippet word for word in the knowledge base?
pub fn code_in_knowledge(code: &str, knowledge_flat: &str) -> bool {
    let flat = flatten(code);
    !flat.is_empty() && knowledge_flat.contains(&flat)
}

/// Text with every run of whitespace made one space (for `code_in_knowledge`).
pub fn flatten(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    /// Still deciding (no complete first line yet).
    Pending,
    /// The model said there is nothing to answer.
    NoQuestion,
    /// A question was detected; the answer grows as lines arrive.
    Answer(Answer),
    /// The first line is not in the expected format.
    Malformed(String),
}

/// Incremental parser for the model's streamed output.
#[derive(Default)]
pub struct AnswerParser {
    buf: String,
    answer: Option<Answer>,
    no_question: bool,
    malformed: Option<String>,
    /// Checklist items reported covered.
    pub done_items: Vec<usize>,
    /// Checklist items reported partly covered (card 4.3).
    pub partly_items: Vec<usize>,
    /// Inside a ``` block (its lines are kept as they are, not trimmed).
    in_code: bool,
}

const MAX_BULLETS: usize = 3;

impl AnswerParser {
    /// Feed a text delta. Returns true when something visible changed.
    pub fn push(&mut self, delta: &str) -> bool {
        self.buf.push_str(delta);
        let mut changed = false;
        while let Some(pos) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=pos).collect();
            changed |= self.line(line.trim_end_matches(['\n', '\r']));
        }
        // "NONE" usually arrives without a trailing newline: decide as soon as possible.
        if self.answer.is_none() && !self.no_question && self.buf.trim() == "NONE" {
            self.no_question = true;
            changed = true;
        }
        changed
    }

    /// End of stream: process the last line.
    pub fn finish(&mut self) -> bool {
        let rest = std::mem::take(&mut self.buf);
        self.line(rest.trim())
    }

    fn line(&mut self, raw: &str) -> bool {
        // A code block's lines keep their indentation (card 3.7).
        if self.in_code {
            if raw.trim() == "```" {
                self.in_code = false;
                return true;
            }
            if let Some(code) = self.answer.as_mut().and_then(|a| a.code.as_mut()) {
                if code.lines().count() < MAX_CODE_LINES && code.len() + raw.len() < MAX_CODE_CHARS {
                    if !code.is_empty() {
                        code.push('\n');
                    }
                    code.push_str(raw.trim_end());
                }
            }
            return true;
        }
        let line = raw.trim();
        if let Some(nums) = parse_done(line) {
            self.done_items.extend(nums);
            return false;
        }
        if let Some(nums) = parse_partly(line) {
            self.partly_items.extend(nums);
            return false;
        }
        if line.is_empty() || self.no_question || self.malformed.is_some() {
            return false;
        }
        let Some(ans) = self.answer.as_mut() else {
            if line == "NONE" {
                self.no_question = true;
            } else if let Some(q) = line.strip_prefix("Q:") {
                self.answer = Some(Answer { question: q.trim().to_string(), ..Default::default() });
            } else if line == "NOT_IN_KB" {
                // The model sometimes writes NOT_IN_KB before the question: still that card.
                self.answer = Some(Answer { not_in_kb: true, ..Default::default() });
            } else if let Some(n) = parse_saved(line) {
                self.answer = Some(Answer { saved: Some(n), ..Default::default() });
            } else {
                self.malformed = Some(line.to_string());
            }
            return true;
        };
        if let (Some(q), true) = (line.strip_prefix("Q:"), ans.question.is_empty()) {
            ans.question = q.trim().to_string();
            return true;
        }
        if let Some(b) = line.strip_prefix("- ").or_else(|| line.strip_prefix("• ")) {
            if ans.bullets.len() < MAX_BULLETS && !ans.not_in_kb {
                let (text, cites) = strip_citations(b.trim());
                ans.bullets.push(text);
                ans.bullet_cites.push(cites);
                return true;
            }
        } else if let Some(say) = line.strip_prefix("SAY:") {
            let (text, cites) = strip_citations(say.trim());
            ans.say = Some(text).filter(|s| !s.is_empty());
            ans.say_cites = cites;
            return true;
        } else if let Some(c) = line.strip_prefix("CHECK:") {
            ans.check = Some(c.trim().to_string()).filter(|c| !c.is_empty());
            return true;
        } else if let Some(n) = parse_saved(line) {
            ans.saved = Some(n);
            return true;
        } else if let Some(src) = line.strip_prefix("SOURCE:") {
            // Cited mode: a model may copy the section's number with its heading.
            ans.source = Some(strip_citations(src.trim()).0);
            return true;
        } else if line == "NONE" && ans.say.is_none() && ans.bullets.is_empty() && ans.check.is_none() && !ans.not_in_kb {
            // "Q: …" then "NONE": the model restated the question and found nothing to answer.
            self.answer = None;
            self.no_question = true;
            return true;
        } else if line == "NOT_IN_KB" {
            ans.not_in_kb = true;
            ans.bullets.clear();
            ans.bullet_cites.clear();
            ans.code = None;
            return true;
        } else if line.starts_with("```") && ans.code.is_none() && !ans.not_in_kb {
            ans.code = Some(String::new());
            self.in_code = true;
            return true;
        }
        false
    }

    pub fn state(&self) -> Parsed {
        if self.no_question {
            Parsed::NoQuestion
        } else if let Some(m) = &self.malformed {
            Parsed::Malformed(m.clone())
        } else if let Some(a) = &self.answer {
            Parsed::Answer(a.clone())
        } else {
            Parsed::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_saved_answer_is_read_by_its_number() {
        let mut p = AnswerParser::default();
        p.push("Q: Can you introduce yourself?\nSAVED: S12\n");
        match p.state() {
            Parsed::Answer(a) => assert_eq!((a.question.as_str(), a.saved, a.say), ("Can you introduce yourself?", Some(12), None)),
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_saved("SAVED: [S3]."), Some(3));
        assert_eq!(parse_saved("SAVED: 7"), Some(7));
        assert_eq!(parse_saved("SAVED: S0"), None);
        assert_eq!(parse_saved("SAVED: none"), None);
        let mut p = AnswerParser::default();
        p.push("SAVED: S2\nQ: Who are you?\n");
        assert!(matches!(p.state(), Parsed::Answer(a) if a.saved == Some(2) && a.question == "Who are you?"));
    }

    #[test]
    fn not_in_kb_written_before_the_question_is_still_that_card() {
        let mut p = AnswerParser::default();
        p.push("NOT_IN_KB\nQ: Will you sign a HIPAA BAA?\nSAY: I'll confirm that and come back to you.\n");
        p.finish();
        let Parsed::Answer(a) = p.state() else { panic!("{:?}", p.state()) };
        assert!(a.not_in_kb);
        assert_eq!(a.question, "Will you sign a HIPAA BAA?");
        assert_eq!(a.say.as_deref(), Some("I'll confirm that and come back to you."));
    }

    #[test]
    fn a_question_then_none_is_no_card() {
        let mut p = AnswerParser::default();
        p.push("Q: Is the knowledge base in French?\nNONE");
        p.finish();
        assert!(matches!(p.state(), Parsed::NoQuestion));
        let mut p = AnswerParser::default();
        p.push("Q: Do you support SSO?\nSAY: Yes.\nNONE\n");
        p.finish();
        assert!(matches!(p.state(), Parsed::Answer(a) if a.say.as_deref() == Some("Yes.")), "an answer already written stays");
    }

    #[test]
    fn source_numbers_are_read_and_never_shown() {
        assert_eq!(strip_citations("SAML with Okta [4, 7]."), ("SAML with Okta.".to_string(), vec![4, 7]));
        assert_eq!(strip_citations("Yes [2]. On every plan [2][9]"), ("Yes. On every plan".to_string(), vec![2, 9]));
        assert_eq!(strip_citations("Use the [beta] flag"), ("Use the [beta] flag".to_string(), vec![]));
        assert_eq!(strip_citations("No source here."), ("No source here.".to_string(), vec![]));

        let mut p = AnswerParser::default();
        p.push("Q: Do you support SSO?\nSAY: Yes, with SAML on every paid plan. [4]\n- SAML 2.0 with Okta [4]\n- SCIM on Enterprise\nSOURCE: [4] Single sign-on\n");
        let Parsed::Answer(a) = p.state() else { panic!() };
        assert_eq!(a.say.as_deref(), Some("Yes, with SAML on every paid plan."));
        assert_eq!(a.say_cites, vec![4]);
        assert_eq!(a.bullets, vec!["SAML 2.0 with Okta", "SCIM on Enterprise"]);
        assert_eq!(a.bullet_cites, vec![vec![4], vec![]]);
        assert_eq!(a.source.as_deref(), Some("Single sign-on"));

        let sources = vec!["## SSO\nSAML with Okta, 5 providers.".to_string()];
        let context: std::collections::HashSet<String> = ["200".to_string()].into();
        assert!(cited_numbers(&[], &sources, &context).is_none(), "no source");
        assert!(cited_numbers(&[5], &sources, &context).is_none(), "a number that was never given");
        let allowed = cited_numbers(&[1], &sources, &context).unwrap();
        assert!(allowed.contains("5") && allowed.contains("200") && !allowed.contains("49"));
    }


    #[test]
    fn data_requests_carry_no_instructions() {
        use crate::prompts::{instructions, Task};
        let body = data_body("m", "<knowledge_base>kb</knowledge_base>", Some("brief"), "<transcript></transcript>");
        let system = body["system"].as_array().unwrap();
        assert_eq!(system.len(), 2, "knowledge base and brief only");
        assert!(!body.to_string().contains(&instructions(Task::Copilot)[..60]));
        assert!(system.last().unwrap().get("cache_control").is_some());
        let simple = crate::copilot::anthropic::simple_body("m", "u", 100);
        assert!(simple.get("system").is_none());
    }

    use super::*;

    fn parse_all(chunks: &[&str]) -> Parsed {
        let mut p = AnswerParser::default();
        for c in chunks {
            p.push(c);
        }
        p.finish();
        p.state()
    }

    #[test]
    fn parses_a_streamed_answer_in_odd_chunks() {
        let got = parse_all(&["Q: Do you inte", "grate with Salesforce?\n- Yes, native", " connector.\n- Syncs every 5 min", "utes.\nSOURCE: Integr", "ations"]);
        assert_eq!(
            got,
            Parsed::Answer(Answer {
                question: "Do you integrate with Salesforce?".into(),
                say: None,
                bullets: vec!["Yes, native connector.".into(), "Syncs every 5 minutes.".into()],
                source: Some("Integrations".into()),
                not_in_kb: false,
                check: None,
                code: None,
                saved: None,
                say_cites: vec![],
                bullet_cites: vec![vec![], vec![]],
            })
        );
    }

    #[test]
    fn none_is_detected_before_end_of_stream() {
        let mut p = AnswerParser::default();
        assert!(!p.push("NO"));
        assert_eq!(p.state(), Parsed::Pending);
        assert!(p.push("NE"));
        assert_eq!(p.state(), Parsed::NoQuestion);
    }

    #[test]
    fn not_in_kb_clears_bullets() {
        let got = parse_all(&["Q: Are you FedRAMP certified?\nNOT_IN_KB"]);
        match got {
            Parsed::Answer(a) => {
                assert!(a.not_in_kb);
                assert!(a.bullets.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn caps_bullets_at_three_and_flags_malformed_output() {
        match parse_all(&["Q: x\n- a\n- b\n- c\n- d\nSOURCE: Pricing"]) {
            Parsed::Answer(a) => assert_eq!(a.bullets, vec!["a", "b", "c"]),
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_all(&["Sure! Here is the answer"]), Parsed::Malformed("Sure! Here is the answer".into()));
    }

    #[test]
    fn trivial_segments_are_skipped() {
        for t in ["Ok.", "Yeah, yeah.", "D'accord.", "Merci.", "Thank you", "Hmm"] {
            assert!(is_trivial(t), "{t}");
        }
        for t in ["Is it SOC 2?", "How much does it cost per user", "Est-ce que ça marche avec HubSpot ?"] {
            assert!(!is_trivial(t), "{t}");
        }
    }

    #[test]
    fn code_block_kept_as_is_and_checked_against_the_knowledge() {
        let got = parse_all(&["Q: How do I set the region?\n- Set it in the config file\n```\nregion: eu-west-1\n  retries: 3\n```\nSOURCE: Config\n"]);
        match got {
            Parsed::Answer(a) => {
                assert_eq!(a.bullets, vec!["Set it in the config file"]);
                assert_eq!(a.code.as_deref(), Some("region: eu-west-1\n  retries: 3"));
                assert_eq!(a.source.as_deref(), Some("Config"));
                let kb = flatten("## Config\n\nExample:\n\n    region: eu-west-1\n    retries: 3\n");
                assert!(code_in_knowledge(a.code.as_deref().unwrap(), &kb));
                assert!(!code_in_knowledge("region: us-east-1", &kb));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn source_check_matches_headings_loosely() {
        let kb = "# Acme\n## Integrations\nSalesforce...\n### Security and compliance\nSOC 2\n";
        let h = headings(kb);
        assert_eq!(h, vec!["Acme", "Integrations", "Security and compliance"]);
        assert!(source_is_known("Integrations", &h));
        assert!(source_is_known("security & compliance", &h));
        assert!(!source_is_known("Pricing", &h));
        assert!(!source_is_known("", &h));
    }

    #[test]
    fn request_puts_cache_breakpoint_after_knowledge_base_and_no_sampling_params() {
        let body = request_body("claude-haiku-5-5", "# KB\nfacts", None, "hello");
        let system = body["system"].as_array().unwrap();
        assert!(system[0].get("cache_control").is_none());
        assert_eq!(system[1]["cache_control"]["type"], "ephemeral");
        assert!(system[1]["text"].as_str().unwrap().contains("facts"));
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body.get("temperature").is_none());
        assert_eq!(body["thinking"]["type"], "disabled");
    }

    #[test]
    fn prospect_brief_goes_after_the_company_file_with_the_cache_breakpoint() {
        let body = request_body("claude-haiku-5-5", "# KB\nfacts", Some("# BofA\n## Attendees\nJane"), "hello");
        let system = body["system"].as_array().unwrap();
        assert_eq!(system.len(), 3);
        assert!(system[1].get("cache_control").is_none());
        assert!(system[2]["text"].as_str().unwrap().starts_with("<prospect_brief>"));
        assert_eq!(system[2]["cache_control"]["type"], "ephemeral");
        // An empty brief is left out.
        assert_eq!(request_body("m", "kb", Some("  "), "u")["system"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn user_message_labels_speakers_and_language() {
        let lines = [
            ContextLine { speaker_is_client: false, text: "Let me show you the dashboard.", voice: None },
            ContextLine { speaker_is_client: true, text: "Does it work with HubSpot?", voice: None },
        ];
        let answered = ["Is it SOC 2?".to_string()];
        let open = [(2, "Show the routing".to_string(), false, None), (4, "Ask about volume".to_string(), true, Some("a number of tickets per month".to_string()))];
        let m = user_message(&MessageParts {
            transcript: &lines,
            already_answered: &answered,
            ask: Ask::Latest("Does it work with HubSpot?"),
            language: "fr",
            checklist_open: &open,
            earlier_summary: Some("- They use Zendesk today"),
            now_showing: Some("Repo Health"),
            listen_only: false,
            kb_excerpts: None,
        });
        assert!(m.contains("Now showing: Repo Health"));
        assert!(m.starts_with("<earlier_in_the_call>\n- They use Zendesk today"));
        assert!(m.contains("[Me] Let me show you the dashboard."));
        assert!(m.contains("[Client] Does it work with HubSpot?"));
        assert!(m.contains("- Is it SOC 2?"));
        assert!(m.contains("2. Show the routing\n4. [question] Ask about volume (counts when: a number of tickets per month)"));
        assert!(m.ends_with("Answer language: French"));
    }

    #[test]
    fn say_line_is_parsed_before_the_bullets_and_kept_with_not_in_kb() {
        match parse_all(&["Q: Okta SSO?\nSAY: Yes, Okta works out of the box, ", "and on Enterprise we sync users too.\n- SAML 2.0\nSOURCE: SSO"]) {
            Parsed::Answer(a) => {
                assert_eq!(a.say.as_deref(), Some("Yes, Okta works out of the box, and on Enterprise we sync users too."));
                assert_eq!(a.bullets, vec!["SAML 2.0"]);
            }
            other => panic!("{other:?}"),
        }
        match parse_all(&["Q: FedRAMP?\nNOT_IN_KB\nSAY: Good question, I'll get you a precise answer by tomorrow."]) {
            Parsed::Answer(a) => {
                assert!(a.not_in_kb);
                assert!(a.say.is_some_and(|s| s.starts_with("Good question")));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn check_line_is_parsed_into_the_answer() {
        let got = parse_all(&["Q: Does Repo Health support Azure DevOps?\n- Azure Repos is a supported source control connector\nCHECK: Azure DevOps support in Repo Health\nSOURCE: Source Control\n"]);
        match got {
            Parsed::Answer(a) => {
                assert_eq!(a.check.as_deref(), Some("Azure DevOps support in Repo Health"));
                assert_eq!(a.bullets.len(), 1);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn separated_voices_are_labelled_by_name_and_side() {
        let lines = [
            ContextLine { speaker_is_client: true, text: "Let me show Repo Health.", voice: Some("Marc, our team") },
            ContextLine { speaker_is_client: true, text: "Do you support Azure DevOps?", voice: Some("Speaker 3") },
            ContextLine { speaker_is_client: false, text: "Good question.", voice: None },
        ];
        let m = user_message(&MessageParts {
            transcript: &lines,
            already_answered: &[],
            ask: Ask::Latest("Do you support Azure DevOps?"),
            language: "en",
            checklist_open: &[],
            earlier_summary: None,
            now_showing: None,
            listen_only: true,
            kb_excerpts: None,
        });
        assert!(m.contains("[Marc, our team] Let me show Repo Health."));
        assert!(m.contains("[Speaker 3] Do you support Azure DevOps?"));
        assert!(m.contains("[Me] Good question."));
    }

    #[test]
    fn listen_only_labels_every_voice_as_call() {
        let lines = [ContextLine { speaker_is_client: true, text: "So you're using GitHub also?", voice: None }];
        let m = user_message(&MessageParts {
            transcript: &lines,
            already_answered: &[],
            ask: Ask::Latest("So you're using GitHub also?"),
            language: "en",
            checklist_open: &[],
            earlier_summary: None,
            now_showing: None,
            listen_only: true,
            kb_excerpts: None,
        });
        assert!(m.contains("[Call] So you're using GitHub also?"));
        assert!(!m.contains("[Client]"));
        assert!(m.contains("Listen-only recording"));
    }

    #[test]
    fn done_line_is_parsed_after_an_answer_or_none() {
        let mut p = AnswerParser::default();
        p.push("NONE\nDONE: 2, 5");
        p.finish();
        assert_eq!(p.state(), Parsed::NoQuestion);
        assert_eq!(p.done_items, vec![2, 5]);
        let mut p = AnswerParser::default();
        p.push("Q: Price?\n- $59 per agent\nSOURCE: Pricing\nDONE: 7\n");
        assert_eq!(p.done_items, vec![7]);
        match p.state() {
            Parsed::Answer(a) => assert_eq!(a.bullets, vec!["$59 per agent"]),
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_done("DONE:"), Some(vec![]));
        assert_eq!(parse_done("SOURCE: x"), None);
        assert_eq!(parse_partly("PARTLY: 3, 4"), Some(vec![3, 4]));
        assert_eq!(parse_partly("DONE: 3"), None);
        let mut p = AnswerParser::default();
        p.push("NONE\nDONE: 2\nPARTLY: 5\n");
        assert_eq!((p.done_items.clone(), p.partly_items.clone()), (vec![2], vec![5]));
    }
}
