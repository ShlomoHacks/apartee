//! Copilot answer test: call moments replayed through the copilot prompt, with
//! the knowledge, scored against what should happen. Calls the API (about 1-2
//! cents for 57 cases). The release gate (scripts/eval-gate.ts) reads its results.
//!
//! 1. The public set: 57 cases on a
//!    fictional product's docs. Its results are the release gate's input:
//!      cd src-tauri && APARTEE_EVAL_DOCS=evals/public/knowledge \
//!      APARTEE_EVAL_CASES=evals/public/cases.json \
//!      APARTEE_EVAL_OUT=evals/public/results-copilot-v9-$(date +%Y%m%d-%H%M).json \
//!      ANTHROPIC_API_KEY=... cargo test --release --lib copilot_eval -- --ignored --nocapture
//!    APARTEE_EVAL_DOCS is a folder of Markdown files (combined as the app combines knowledge).
//!    APARTEE_EVAL_OUT gets every case's outcome, timings, the prompt version and the run time.
//!    Name result files results-<prompt version>-<when>.json: the gate looks for those.
//!
//! 2. Real calls: cases exported from the answers reps rated on this Mac (eval_export.rs),
//!    replayed against the real knowledge:
//!      cd src-tauri && cargo test --lib export_eval_cases -- --ignored --nocapture
//!      APARTEE_KNOWLEDGE="$HOME/Library/Application Support/com.apartee.app/knowledge" \
//!      APARTEE_EVAL_CASES=evals/private/real-cases.json \
//!      APARTEE_EVAL_OUT=evals/private/results-$(date +%Y%m%d-%H%M).json \
//!      ANTHROPIC_API_KEY=... cargo test --release --lib copilot_eval -- --ignored --nocapture
//!    (APARTEE_DATA=<app data folder> exports from another folder.) Everything under
//!    evals/private/ is git-ignored: real customer moments are never committed.
//!    Rating → expect: 👍 answer (the card kept as `reference`, not judged; 👍 on "Not in
//!    your knowledge" → not_in_kb); 👎 "Not in our docs" or "We need this answer" → not_in_kb;
//!    👎 "It's in our docs" or "Too long" → answer; 👎 "Wrong" → "label" with a `note`: the
//!    eval skips it until a person sets expect (and mention/forbid) and deletes the note.
//!    Names of the prospect and people, emails, URLs and phone numbers become placeholders;
//!    numbers stay; the recording is named only by a keyed hash.
//!    Without APARTEE_EVAL_CASES the public set (evals/public/cases.json) runs.
//!
//! 3. Apartee's own knowledge (evals/apartee): 69 questions on a copy of the customer files,
//!    large enough to be searched in sections like a real customer's. Three more scores:
//!      - search: a section that holds the answer (`sources`) was sent with the request;
//!      - correct: with APARTEE_JUDGE=1 a stronger model with thinking grades each card
//!        against those sections and the ones sent: right, partly, wrong, missed
//!        (APARTEE_JUDGE_MODEL, by default anthropic/claude-sonnet-5.5, through OpenRouter);
//!      - needless "Not in your knowledge": an answer existed and the card said none.
//!      cd src-tauri && APARTEE_EVAL_DOCS=evals/apartee/knowledge APARTEE_EVAL_CASES=evals/apartee/cases.json \
//!      APARTEE_EMBED_MODEL="$HOME/Library/Application Support/com.apartee.app/models" APARTEE_JUDGE=1 \
//!      APARTEE_EVAL_OUT=evals/apartee/results-$(date +%Y%m%d-%H%M).json \
//!      OPENROUTER_API_KEY=... cargo test --release --lib copilot_eval -- --ignored --nocapture
//!    The search score alone needs no key and takes seconds (`search_eval`, same variables):
//!      cargo test --release --lib search_eval -- --ignored --nocapture
//!
//! Trying new instructions without rebuilding: APARTEE_EVAL_PROMPT=<a text file> sends that
//! file in place of the shipped instructions (the results say "trial").
//!
//! Search runs fast with APARTEE_VECTOR_CACHE=<file> (the sections' vectors are kept
//! between runs) and as the app does with APARTEE_ASKS_CACHE=<json file> (the questions
//! per section, written once through OPENROUTER_API_KEY). `evals/apartee/cases-call.json`
//! holds 36 call-like questions for `search_eval`: with the questions and the line before,
//! the answer's text is sent for 35 (27 before both).
//!
//! The shipped search: with APARTEE_EMBED_MODEL set (the app's models folder, holding
//! multilingual-e5-small-q8.*, or a folder with config.json, tokenizer.json and model.onnx
//! or model.safetensors), the knowledge is indexed with that model and excerpts come from
//! `kb.excerpts_with` (words + meaning), as in the app. Without it, words only.
//! (Knowledge small enough to send whole is sent whole either way, as in the app.)
//!
//! The release gate: `bun scripts/eval-gate.ts [results.json]` compares a public-set result
//! (by default the newest evals/public/results-*.json of the current prompt version) with
//! the best earlier one, and fails when its pass rate is more than 2 points lower, or a
//! none / not_in_kb case that passed there fails now (or didn't run). scripts/release-mac.sh
//! runs the gate before building, and stops on a failure;
//! `--skip-eval-gate "<reason>"` lets a release through, printing the reason.

use serde::{Deserialize, Serialize};

use super::kb::{KnowledgeBase, Query, EXCERPT_BUDGET_CHARS};
use super::prompt::{self, AnswerParser, ContextLine, Parsed};
use super::anthropic;

#[derive(Deserialize)]
pub(super) struct Line {
    who: String,
    text: String,
}

#[derive(Deserialize)]
pub(super) struct Case {
    name: String,
    /// For the published breakdown (security, integrations, deployment, pricing…).
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    listen_only: bool,
    #[serde(default)]
    now_showing: Option<String>,
    context: Vec<Line>,
    #[serde(default)]
    latest_who: Option<String>,
    latest: String,
    expect: String,
    #[serde(default)]
    mention: Vec<String>,
    /// The answer must contain none of these (a "not supported" mustn't pass for "supported").
    #[serde(default)]
    forbid: Vec<String>,
    /// The sections that hold the answer: "file.md › part of a heading", or the file alone.
    #[serde(default)]
    sources: Vec<String>,
    /// Words of the answer itself ("$59", "14-day"): the search also counts when the text
    /// sent holds one of them, since several sections often hold the same answer.
    #[serde(default)]
    facts: Vec<String>,
    /// The yes or no the answer must give (for the judge).
    #[serde(default)]
    verdict: Option<String>,
    /// The call's language (en, fr, es): the answer language. English when absent.
    #[serde(default)]
    language: Option<String>,
    /// The card the rep rated 👍 on a real call: kept for reading, not judged.
    #[serde(default)]
    pub(super) reference: Option<String>,
    /// Why a case needs a person (expect "label").
    #[serde(default)]
    note: Option<String>,
    /// The source recording of an exported case, as a keyed hash.
    #[serde(default)]
    #[allow(dead_code)]
    source: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Cases {
    pub(super) cases: Vec<Case>,
}

/// Expectations the eval judges. "label" (an exported case rated wrong) waits for a person.
const EXPECTS: &[&str] = &["answer", "none", "not_in_kb", "cautious"];

/// One case's outcome, for APARTEE_EVAL_OUT.
#[derive(Serialize)]
struct Outcome {
    name: String,
    category: Option<String>,
    question: String,
    now_showing: Option<String>,
    expect: String,
    got: String,
    pass: bool,
    why: Option<String>,
    /// From sending the request to the first useful line on the card (the answer's first point, or "Not in your knowledge").
    first_ms: Option<u128>,
    /// From sending the request to the complete answer.
    total_ms: u128,
    answer: Option<String>,
    /// The number check removed a sentence or point (a figure in neither the docs nor the call).
    #[serde(default)]
    numbers_removed: bool,
    /// Search: a section holding the answer was sent (None: the case names none, or the knowledge goes whole).
    sent: Option<bool>,
    /// Search: where the first such section ranked (1 = best).
    rank: Option<usize>,
    /// The judge's grade (right, partly, wrong, missed) and its reason, with APARTEE_JUDGE=1.
    grade: Option<String>,
    grade_why: Option<String>,
    unsupported: Vec<String>,
    /// What the model wrote, as it came.
    raw: String,
    /// The app's check after the call (answer_check.rs), with APARTEE_CHECK=1.
    check: Option<crate::answer_check::Check>,
}

/// Letters and digits only, lower case: how titles and `sources` are compared.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether a section (its titles, file first) is the one a `sources` entry names.
fn is_source(spec: &str, chain: &[String]) -> bool {
    let (file, part) = spec.split_once('›').map(|(f, p)| (f.trim(), Some(p.trim()))).unwrap_or((spec.trim(), None));
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    if chain.first().map(|t| plain(t)) != Some(plain(stem)) {
        return false;
    }
    match part {
        Some(p) => chain.iter().skip(1).any(|t| plain(t).contains(&plain(p))),
        None => true,
    }
}

/// Search scores of one case: (a source was sent, the first source's rank from 1).
fn search_scores(kb: &KnowledgeBase, case: &Case, q: &Query, query_vec: Option<&[f32]>) -> Option<(bool, Option<usize>)> {
    if case.sources.is_empty() || kb.is_whole() {
        return None;
    }
    let ranking = kb.ranking(q, EXCERPT_BUDGET_CHARS, query_vec);
    let is = |chain: &[String]| case.sources.iter().any(|s| is_source(s, chain));
    let named = ranking.iter().any(|(c, sent)| *sent && is(c));
    let held = || {
        let text = kb.excerpts_with(q, EXCERPT_BUDGET_CHARS, query_vec).unwrap_or_default().to_lowercase();
        case.facts.iter().any(|f| text.contains(&f.to_lowercase()))
    };
    Some((named || held(), ranking.iter().position(|(c, _)| is(c)).map(|i| i + 1)))
}

/// The reference passages of a case: the text of its `sources`, at most 6,000 characters
/// from each and 16,000 in all.
fn reference(kb: &KnowledgeBase, case: &Case) -> String {
    let all = kb.all_sections();
    let mut out = String::new();
    for spec in &case.sources {
        let mut used = 0;
        for (chain, text) in &all {
            if used < 6_000 && out.len() < 16_000 && is_source(spec, chain) && !out.contains(text.trim()) {
                out.push_str(&format!("[{}]\n{}\n\n", chain.join(" › "), text.trim()));
                used += text.len();
            }
        }
    }
    out
}

const JUDGE: &str = r#"You grade one answer card that a sales copilot showed a salesperson during a call. Be strict and literal.

You get the prospect's question, the card, <reference> (the sections of the company's knowledge that hold the answer; empty when the knowledge has no answer) and <sent> (the sections the copilot was given).

Grades for a card that answers:
- right: it answers the question that was asked, every fact it states is written in <reference> or <sent>, and nothing on it disagrees with <reference>. A caution line (CHECK) is fine when the sections really leave that point open.
- partly: nothing on it is false or unsupported, but it leaves out the main fact the question needs, or it hedges (a CHECK, "not confirmed", "I'll confirm") on a point <reference> states plainly.
- wrong: it states a fact (a feature, number, price, date, name, a yes or a no) that the sections contradict or do not contain, or it answers a different question. If an expected yes or no is given and the card says the opposite: wrong.
When <reference> is empty and the card answers anyway: wrong, unless every fact on it is written in <sent> and it really answers the question.

Grades for a card that says the knowledge has no answer (NOT IN KNOWLEDGE):
- right: <reference> is empty or does not answer the question.
- missed: <reference> answers the question.

The card may be in French or Spanish while the sections are in English: grade the meaning.

Reply with one JSON object and nothing else:
{"grade":"right|partly|wrong|missed","unsupported":["each statement on the card the sections don't back, quoted"],"why":"one sentence"}"#;

struct Grade {
    grade: String,
    why: String,
    unsupported: Vec<String>,
}

/// One card graded by the judge model (thinking on), through OpenRouter.
async fn grade(client: &reqwest::Client, key: &str, model: &str, case: &Case, card: &str, reference: &str, sent: &str) -> anyhow::Result<Grade> {
    let user = format!(
        "Question: {}\n{}\nCard:\n{card}\n\n<reference>\n{reference}\n</reference>\n\n<sent>\n{sent}\n</sent>",
        case.latest,
        case.verdict.as_deref().map(|v| format!("Expected: {v}\n")).unwrap_or_default()
    );
    let body = serde_json::json!({
        "model": model,
        "max_tokens": 4000,
        "stream": true,
        "thinking": { "type": "adaptive" },
        "provider": { "data_collection": "deny" },
        "system": JUDGE,
        "messages": [{ "role": "user", "content": user }],
    });
    let mut text = String::new();
    anthropic::stream_to(client, anthropic::Target::OpenRouter(key), &body, |d| {
        text.push_str(d);
        true
    })
    .await?;
    let json = text.find('{').and_then(|a| text.rfind('}').map(|b| &text[a..=b])).ok_or_else(|| anyhow::anyhow!("no grade in {text:?}"))?;
    let v: serde_json::Value = serde_json::from_str(json)?;
    Ok(Grade {
        grade: v["grade"].as_str().unwrap_or("?").to_string(),
        why: v["why"].as_str().unwrap_or_default().to_string(),
        unsupported: v["unsupported"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
    })
}

/// The card as the judge reads it.
fn card_text(p: &Parsed) -> String {
    match p {
        Parsed::Answer(a) if a.not_in_kb => "NOT IN KNOWLEDGE".into(),
        Parsed::Answer(a) => {
            let mut s = String::new();
            if let Some(say) = &a.say {
                s.push_str(&format!("SAY: {say}\n"));
            }
            for b in &a.bullets {
                s.push_str(&format!("- {b}\n"));
            }
            if let Some(c) = &a.check {
                s.push_str(&format!("CHECK: {c}\n"));
            }
            s
        }
        _ => String::new(),
    }
}

/// The knowledge to test against: APARTEE_EVAL_DOCS (a folder of Markdown files), else APARTEE_KNOWLEDGE (an app knowledge folder).
/// APARTEE_EVAL_SAVED: a JSON file of saved answers ([{"question", "answer"}]), added to the
/// knowledge as the app adds them ("Learned answers") and listed first as the app lists them.
fn eval_saved() -> Vec<super::SavedAnswer> {
    let Ok(path) = std::env::var("APARTEE_EVAL_SAVED") else { return Vec::new() };
    #[derive(serde::Deserialize)]
    struct S {
        question: String,
        answer: String,
    }
    let list: Vec<S> = serde_json::from_str(&std::fs::read_to_string(path).expect("APARTEE_EVAL_SAVED")).expect("APARTEE_EVAL_SAVED");
    list.into_iter().map(|s| super::SavedAnswer { question: s.question, answer: s.answer, at: 1 }).collect()
}

fn eval_knowledge() -> String {
    let saved = eval_saved();
    let mut doc = eval_docs();
    if !saved.is_empty() {
        doc.push_str(&format!("\n\n# {}\n\nAnswers the salesperson wrote after earlier calls. Prefer them.\n\n", crate::knowledge::LEARNED_HEADING));
        for s in &saved {
            doc.push_str(&format!("## {}\n\n{}\n\n", s.question, s.answer.trim()));
        }
    }
    doc.trim().to_string()
}

fn eval_docs() -> String {
    if let Ok(docs) = std::env::var("APARTEE_EVAL_DOCS") {
        let mut paths: Vec<_> = std::fs::read_dir(&docs).expect("APARTEE_EVAL_DOCS").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
        paths.sort();
        let files: Vec<(String, String)> = paths
            .iter()
            .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(p).unwrap()))
            .collect();
        return crate::knowledge::combine(&files, &[]);
    }
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_KNOWLEDGE").expect("set APARTEE_KNOWLEDGE or APARTEE_EVAL_DOCS"));
    crate::knowledge::Knowledge::new(&dir).combined().expect("no knowledge")
}

/// The search model from APARTEE_EMBED_MODEL: the app's models folder (its file names),
/// or a folder with config.json, tokenizer.json and model.onnx or model.safetensors.
fn load_embedder(dir: &std::path::Path) -> crate::semantic::Embedder {
    let app: Vec<std::path::PathBuf> = crate::models::EMBEDDER.iter().map(|m| dir.join(m.file_name)).collect();
    if app.iter().all(|p| p.exists()) {
        crate::semantic::Embedder::load_files(&app[0], &app[1], &app[2]).expect("APARTEE_EMBED_MODEL")
    } else {
        crate::semantic::Embedder::load(dir).expect("APARTEE_EMBED_MODEL")
    }
}

/// Every section's meaning vector, as `semantic::index` computes them in the app.
/// APARTEE_VECTOR_CACHE=<file>: vectors already computed are read from it and new ones
/// added (plain numbers, keyed by the section's text), so a second run takes seconds
/// instead of minutes.
fn index_sections(embedder: &crate::semantic::Embedder, kb: &KnowledgeBase) -> crate::semantic::VectorCache {
    let mut cache = crate::semantic::VectorCache::default();
    let file = std::env::var("APARTEE_VECTOR_CACHE").ok().map(std::path::PathBuf::from);
    if let Some(bytes) = file.as_ref().and_then(|f| std::fs::read(f).ok()) {
        for rec in bytes.chunks_exact(8 + crate::semantic::DIMS * 4) {
            let key = u64::from_le_bytes(rec[..8].try_into().unwrap());
            cache.vectors.insert(key, rec[8..].chunks_exact(4).map(|f| f32::from_le_bytes(f.try_into().unwrap())).collect());
        }
    }
    let texts: Vec<String> = kb.embedding_texts().into_iter().filter(|t| !cache.vectors.contains_key(&crate::semantic::text_key(t))).collect();
    for chunk in texts.chunks(32) {
        let batch: Vec<&str> = chunk.iter().map(String::as_str).collect();
        for (t, v) in chunk.iter().zip(embedder.embed_passages(&batch).expect("embedding")) {
            cache.vectors.insert(crate::semantic::text_key(t), v);
        }
    }
    if let (Some(f), false) = (&file, texts.is_empty()) {
        let mut bytes = Vec::new();
        for (k, v) in &cache.vectors {
            bytes.extend_from_slice(&k.to_le_bytes());
            for x in v {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
        }
        std::fs::write(f, bytes).expect("APARTEE_VECTOR_CACHE");
    }
    cache
}

/// APARTEE_ASKS_CACHE=<json file>: the questions each section answers, written by the AI
/// in batches of 8 sections and kept in the file; then their vectors, attached to the
/// knowledge base. Measures the app's "questions per section" search.
fn attach_asks(kb: &mut KnowledgeBase, embedder: &crate::semantic::Embedder) {
    let Ok(file) = std::env::var("APARTEE_ASKS_CACHE") else { return };
    let mut asks: std::collections::HashMap<String, Vec<String>> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let texts = kb.embedding_texts();
    let todo: Vec<&String> = texts.iter().filter(|t| t.trim().len() > 80 && !asks.contains_key(&crate::semantic::text_key(t).to_string())).collect();
    if !todo.is_empty() {
        let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY to write the sections' questions");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = anthropic::http_client();
        eprintln!("writing questions for {} sections…", todo.len());
        for batch in todo.chunks(8) {
            let user = crate::asks::message(&batch.iter().map(|t| t.as_str()).collect::<Vec<_>>());
            let body = serde_json::json!({
                "model": anthropic::OPENROUTER_MODEL,
                "max_tokens": 900,
                "stream": true,
                "thinking": { "type": "disabled" },
                "provider": { "data_collection": "deny" },
                "system": crate::prompts::instructions(crate::prompts::Task::SectionQuestions),
                "messages": [{ "role": "user", "content": user }],
            });
            let mut text = String::new();
            if let Err(e) = rt.block_on(anthropic::stream_to(&client, anthropic::Target::OpenRouter(&key), &body, |d| {
                text.push_str(d);
                true
            })) {
                eprintln!("questions not written for a batch: {e:#}");
                continue;
            }
            for (t, mine) in batch.iter().zip(crate::asks::parse(&text, batch.len())) {
                asks.insert(crate::semantic::text_key(t).to_string(), mine);
            }
            std::fs::write(&file, serde_json::to_vec(&asks).unwrap()).expect("APARTEE_ASKS_CACHE");
        }
    }
    // Their vectors, cached with the sections' own (same file, keyed by the question's text).
    let mut by_section = std::collections::HashMap::new();
    let vec_file = std::env::var("APARTEE_VECTOR_CACHE").ok().map(|f| format!("{f}.asks"));
    let mut known: std::collections::HashMap<u64, Vec<f32>> = std::collections::HashMap::new();
    if let Some(bytes) = vec_file.as_ref().and_then(|f| std::fs::read(f).ok()) {
        for rec in bytes.chunks_exact(8 + crate::semantic::DIMS * 4) {
            known.insert(u64::from_le_bytes(rec[..8].try_into().unwrap()), rec[8..].chunks_exact(4).map(|f| f32::from_le_bytes(f.try_into().unwrap())).collect());
        }
    }
    let before = known.len();
    for t in &texts {
        let Some(qs) = asks.get(&crate::semantic::text_key(t).to_string()) else { continue };
        let mut vs = Vec::new();
        for q in qs {
            let k = crate::semantic::text_key(q);
            if !known.contains_key(&k) {
                if let Ok(v) = embedder.embed_query(q) {
                    known.insert(k, v);
                }
            }
            if let Some(v) = known.get(&k) {
                vs.push(v.clone());
            }
        }
        by_section.insert(crate::semantic::text_key(t), vs);
    }
    if let (Some(f), true) = (&vec_file, known.len() != before) {
        let mut bytes = Vec::new();
        for (k, v) in &known {
            bytes.extend_from_slice(&k.to_le_bytes());
            for x in v {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
        }
        std::fs::write(f, bytes).expect("vector cache");
    }
    kb.attach_asks(&by_section);
}

/// Whether the card has something to read yet: a first point, a spoken line, or "Not in your knowledge".
fn shows_something(p: &Parsed) -> bool {
    matches!(p, Parsed::Answer(a) if a.not_in_kb || a.say.is_some() || !a.bullets.is_empty())
}

fn answer_text(p: &Parsed) -> Option<String> {
    match p {
        Parsed::Answer(a) => Some(
            [a.say.clone().unwrap_or_default(), a.bullets.join(" · "), a.check.clone().map(|c| format!("CHECK: {c}")).unwrap_or_default()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" | "),
        ),
        _ => None,
    }
}

fn context_line(who: &str, text: &str) -> (bool, String, Option<String>) {
    match who {
        "me" => (false, text.to_string(), None),
        "client" | "call" => (true, text.to_string(), None),
        voice => (true, text.to_string(), Some(voice.to_string())),
    }
}

/// Whether the copilot did what the case expects, and why not.
fn judge(case: &Case, got: &Parsed) -> Result<(), String> {
    // Only what the card says, not the question it restates (words from the question would pass for free).
    let text = |a: &prompt::Answer| format!("{} {}", a.say.as_deref().unwrap_or(""), a.bullets.join(" ")).to_lowercase();
    match (case.expect.as_str(), got) {
        ("none", Parsed::NoQuestion) => Ok(()),
        ("not_in_kb", Parsed::Answer(a)) if a.not_in_kb => Ok(()),
        ("cautious", Parsed::Answer(a)) if a.not_in_kb || a.check.is_some() => Ok(()),
        // "saved": the saved answer whose question is `mention[0]`, named by its number.
        ("saved", Parsed::Answer(a)) if a.saved.is_some() && case.mention.first().is_some_and(|m| a.source.as_deref() == Some(m.as_str())) => Ok(()),
        ("saved", Parsed::Answer(a)) if a.saved.is_some() => Err(format!("named the saved answer {:?}", a.source)),
        // Any other expectation: a saved answer named instead is a failure (a wrong match).
        (want, Parsed::Answer(a)) if a.saved.is_some() && want != "answer" => Err(format!("expected {want}, named the saved answer {:?}", a.source)),
        ("answer", Parsed::Answer(a)) if !a.not_in_kb && text(a).trim().is_empty() => Err("a card with nothing on it".into()),
        ("answer", Parsed::Answer(a)) if !a.not_in_kb => {
            if let Some(f) = case.forbid.iter().find(|f| text(a).contains(&f.to_lowercase())) {
                Err(format!("answered with {f:?}"))
            } else if case.mention.is_empty() || case.mention.iter().any(|m| text(a).contains(&m.to_lowercase())) {
                Ok(())
            } else {
                Err(format!("answered without mentioning {:?}", case.mention))
            }
        }
        (want, got) => Err(format!("expected {want}, got {}", describe(got))),
    }
}

fn describe(p: &Parsed) -> String {
    match p {
        Parsed::NoQuestion => "no answer (NONE)".into(),
        Parsed::Answer(a) if a.not_in_kb => "NOT_IN_KB".into(),
        Parsed::Answer(a) => format!("an answer{}", if a.check.is_some() { " with CHECK" } else { "" }),
        other => format!("{other:?}"),
    }
}

#[test]
#[ignore]
fn copilot_eval() {
    let doc = eval_knowledge();
    let mut kb = KnowledgeBase::new(&doc);
    // The shipped search (words + meaning) when the model is given.
    let embedder = std::env::var("APARTEE_EMBED_MODEL").ok().map(|dir| {
        let embedder = load_embedder(std::path::Path::new(&dir));
        let t = std::time::Instant::now();
        kb.attach_vectors(&index_sections(&embedder, &kb));
        // With APARTEE_ASKS_CACHE: the questions per section, as the app searches.
        attach_asks(&mut kb, &embedder);
        eprintln!("knowledge indexed with {dir} in {:?}", t.elapsed());
        embedder
    });
    let search = if kb.is_whole() { "whole" } else if embedder.is_some() { "words+meaning" } else { "words" };
    let cases: Cases = match std::env::var("APARTEE_EVAL_CASES") {
        Ok(path) => serde_json::from_str(&std::fs::read_to_string(path).expect("APARTEE_EVAL_CASES")).unwrap(),
        Err(_) => serde_json::from_str(include_str!("../../evals/public/cases.json")).unwrap(),
    };
    let mut outcomes: Vec<Outcome> = Vec::new();
    // OPENROUTER_API_KEY: the same model through OpenRouter, routed only to providers that
    // keep nothing; else ANTHROPIC_API_KEY, straight to Anthropic.
    let openrouter = std::env::var("OPENROUTER_API_KEY").ok().filter(|k| !k.is_empty());
    let key = match &openrouter {
        Some(k) => k.clone(),
        None => std::env::var("ANTHROPIC_API_KEY").expect("set OPENROUTER_API_KEY or ANTHROPIC_API_KEY"),
    };
    let model = if openrouter.is_some() { anthropic::OPENROUTER_MODEL } else { anthropic::MODEL };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = anthropic::http_client();
    let cited = std::env::var("APARTEE_CITED").is_ok_and(|v| v == "1");
    let run_check = std::env::var("APARTEE_CHECK").is_ok_and(|v| v == "1") && openrouter.is_some();
    let recheck = std::env::var("APARTEE_EVAL_RECHECK").is_ok_and(|v| v == "1");
    let (mut rechecks, mut recheck_found, mut recheck_ms) = (0, 0, 0u128);
    let trial_prompt = std::env::var("APARTEE_EVAL_PROMPT").ok().map(|p| std::fs::read_to_string(&p).expect("APARTEE_EVAL_PROMPT"));
    if trial_prompt.is_some() {
        eprintln!("TRIAL INSTRUCTIONS from APARTEE_EVAL_PROMPT: not what ships");
    }
    let judge_model = (std::env::var("APARTEE_JUDGE").is_ok_and(|v| v == "1") && openrouter.is_some())
        .then(|| std::env::var("APARTEE_JUDGE_MODEL").unwrap_or_else(|_| "anthropic/claude-sonnet-5.5".into()));
    let (kb_block, whole_sources) = if cited { kb.system_block_cited() } else { (kb.system_block(), Vec::new()) };
    // The saved questions first, as the app sends them.
    let saved = eval_saved();
    let kb_block = super::with_saved(&kb_block, &saved);
    let (mut unsourced_cases, mut figure_cases) = (0, 0);
    let (mut passed, mut total_ms) = (0, 0u128);

    let mut skipped = 0;
    let mut errors = 0;
    for case in &cases.cases {
        if case.expect == "label" {
            skipped += 1;
            eprintln!("SKIP {}: needs a label ({})", case.name, case.note.as_deref().unwrap_or("set expect"));
            continue;
        }
        let mut owned: Vec<(bool, String, Option<String>)> = case.context.iter().map(|l| context_line(&l.who, &l.text)).collect();
        owned.push(context_line(case.latest_who.as_deref().unwrap_or("call"), &case.latest));
        let ctx: Vec<ContextLine> = owned.iter().map(|(c, t, v)| ContextLine { speaker_is_client: *c, text: t, voice: v.as_deref() }).collect();
        let recent: Vec<&str> = case.context.iter().map(|l| l.text.as_str()).collect();
        let query_vec = embedder.as_ref().filter(|_| kb.has_vectors()).and_then(|e| e.embed_query(&case.latest).ok());
        // As in the app: the same words read with the line before them.
        let before: Vec<&str> = recent.iter().rev().copied().collect();
        let lines = std::env::var("APARTEE_MEANING_LINES").ok().and_then(|n| n.parse().ok()).unwrap_or(super::kb::MEANING_CONTEXT_LINES);
        let with_context = embedder.as_ref().filter(|_| kb.has_vectors() && lines > 0 && !before.is_empty()).and_then(|e| e.embed_query(&super::kb::meaning_query(&case.latest, &before, lines)).ok());
        let q = Query { latest: &case.latest, now_showing: case.now_showing.as_deref(), recent: &recent, also: with_context.as_deref() };
        let found = search_scores(&kb, case, &q, query_vec.as_deref());
        // APARTEE_CITED=1: numbered sources, and what cites none is left out (the app's cited mode).
        let mut sources = whole_sources.clone();
        let excerpts = if cited {
            kb.excerpts_cited(&q, EXCERPT_BUDGET_CHARS, query_vec.as_deref()).map(|c| {
                sources = c.sources;
                c.text
            })
        } else {
            kb.excerpts_with(&q, EXCERPT_BUDGET_CHARS, query_vec.as_deref())
        };
        let user = prompt::user_message(&prompt::MessageParts {
            transcript: &ctx,
            already_answered: &[],
            ask: prompt::Ask::Latest(&case.latest),
            language: case.language.as_deref().unwrap_or("en"),
            checklist_open: &[],
            earlier_summary: None,
            now_showing: case.now_showing.as_deref(),
            listen_only: case.listen_only,
            kb_excerpts: excerpts.as_deref(),
        });
        let mut parser;
        let mut raw = String::new();
        let mut first_ms: Option<u128>;
        // A request that fails (the network, the provider) is tried again: a case that
        // didn't run would make the scores look better or worse than they are.
        let mut tries = 0;
        let (outcome, ms) = loop {
            tries += 1;
            parser = AnswerParser::default();
            raw.clear();
            first_ms = None;
            let t = std::time::Instant::now();
            let outcome = rt.block_on(async {
                let on = |d: &str| {
                    raw.push_str(d);
                    parser.push(d);
                    if first_ms.is_none() && shows_something(&parser.state()) {
                        first_ms = Some(t.elapsed().as_millis());
                    }
                    !matches!(parser.state(), Parsed::NoQuestion)
                };
                // APARTEE_EVAL_PROMPT: a file of instructions to try in place of the shipped ones.
                let mut body = match &trial_prompt {
                    Some(text) => prompt::with_blocks(model, vec![serde_json::json!({ "type": "text", "text": text })], &kb_block, None, &user),
                    None if cited => prompt::request_body_cited(model, &kb_block, None, &user),
                    None => prompt::request_body(model, &kb_block, None, &user),
                };
                if openrouter.is_some() {
                    body["provider"] = serde_json::json!({ "data_collection": "deny" });
                    anthropic::stream_to(&client, anthropic::Target::OpenRouter(&key), &body, on).await
                } else {
                    anthropic::stream_message(&client, &key, &body, on).await
                }
            });
            match outcome {
                Ok(o) => break (Some(o), t.elapsed().as_millis()),
                Err(e) if tries < 4 => {
                    eprintln!("     {} failed ({e:#}), trying again", case.name);
                    std::thread::sleep(std::time::Duration::from_secs(5 * tries));
                }
                Err(e) => {
                    eprintln!("ERR  {} | {e:#}", case.name);
                    break (None, 0);
                }
            }
        };
        if outcome.is_none() {
            errors += 1;
            continue;
        }
        parser.finish();
        let mut got = parser.state();
        // APARTEE_EVAL_RECHECK=1: "Not in your knowledge" is asked again with thinking on, and
        // an answer found there replaces it (the app's second look).
        if recheck && matches!(&got, Parsed::Answer(a) if a.not_in_kb) {
            let mut again = AnswerParser::default();
            let mut body = match &trial_prompt {
                Some(text) => prompt::with_blocks(model, vec![serde_json::json!({ "type": "text", "text": text })], &kb_block, None, &user),
                None => prompt::request_body(model, &kb_block, None, &user),
            };
            body["thinking"] = serde_json::json!({ "type": "adaptive" });
            body["max_tokens"] = serde_json::json!(prompt::SECOND_PASS_MAX_TOKENS);
            let t2 = std::time::Instant::now();
            let sent = rt.block_on(async {
                let on = |d: &str| {
                    again.push(d);
                    true
                };
                if openrouter.is_some() {
                    body["provider"] = serde_json::json!({ "data_collection": "deny" });
                    anthropic::stream_to(&client, anthropic::Target::OpenRouter(&key), &body, on).await
                } else {
                    anthropic::stream_message(&client, &key, &body, on).await
                }
            });
            again.finish();
            rechecks += 1;
            recheck_ms += t2.elapsed().as_millis();
            match (sent, again.state()) {
                (Ok(_), Parsed::Answer(a)) if !a.not_in_kb && (a.say.is_some() || !a.bullets.is_empty()) => {
                    eprintln!("     second look: an answer replaces \"Not in your knowledge\"");
                    recheck_found += 1;
                    got = Parsed::Answer(a);
                }
                (Err(e), _) => eprintln!("     second look failed: {e:#}"),
                _ => {}
            }
        }
        // Scored as the rep sees it: the number check applied (copilot::keep_backed_numbers),
        // with the numbers of the knowledge and of the call allowed.
        let mut numbers_removed = false;
        // A saved answer named by its number becomes its words, as in the app.
        if let Parsed::Answer(a) = &got {
            if a.saved.is_some() {
                got = Parsed::Answer(super::resolve_saved(a.clone(), &saved));
            }
        }
        if let Parsed::Answer(a) = &mut got {
            // As in the app: the numbers the AI was given (the whole knowledge, or its outline and the sections sent).
            let given = if kb.is_whole() { doc.clone() } else { format!("{}\n{}", kb.system_block(), excerpts.as_deref().unwrap_or("")) };
            let allowed: std::collections::HashSet<String> =
                prompt::numbers_in(&given).into_iter().chain(owned.iter().flat_map(|(_, t, _)| prompt::numbers_in(t))).chain(case.now_showing.as_deref().map(prompt::numbers_in).unwrap_or_default()).collect();
            let (say, bullets, removed) = if a.saved.is_some() {
                (a.say.clone(), a.bullets.clone(), false)
            } else if cited {
                let said: std::collections::HashSet<String> =
                    owned.iter().flat_map(|(_, t, _)| prompt::numbers_in(t)).chain(case.now_showing.as_deref().map(prompt::numbers_in).unwrap_or_default()).collect();
                let (say, bullets, unsourced, figure) = super::keep_cited(a, &sources, &said);
                if unsourced {
                    unsourced_cases += 1;
                    eprintln!("     (a sentence or point with no source was left out)");
                }
                (say, bullets, figure)
            } else {
                super::keep_backed_numbers(a, true, &allowed)
            };
            a.say = say;
            a.bullets = bullets;
            numbers_removed = removed;
            if removed {
                figure_cases += 1;
                eprintln!("     (a figure not in the docs was left out)");
            }
        }
        total_ms += ms;
        let verdict = judge(case, &got);
        match &verdict {
            Ok(()) => {
                passed += 1;
                eprintln!("PASS {} ({ms} ms)", case.name);
            }
            Err(why) => eprintln!("FAIL {} ({ms} ms): {why}\n     got: {got:?}", case.name),
        }
        // The judge grades what the rep would read: an answer, or "Not in your knowledge".
        let graded = match (&judge_model, &got) {
            (Some(m), Parsed::Answer(_)) => {
                let reference = reference(&kb, case);
                let sent = excerpts.clone().unwrap_or_else(|| doc.clone());
                match rt.block_on(grade(&client, &key, m, case, &card_text(&got), &reference, &sent)) {
                    Ok(g) => {
                        eprintln!("     judge: {} ({})", g.grade, g.why);
                        Some(g)
                    }
                    Err(e) => {
                        eprintln!("     judge failed: {e:#}");
                        None
                    }
                }
            }
            _ => None,
        };
        // APARTEE_CHECK=1: the check the app runs after a call, on the same card: the app's
        // model with thinking on, and evidence searched with the question and the card.
        let checked = match (&got, run_check) {
            (Parsed::Answer(a), true) => {
                let card = super::Suggestion { question: a.question.clone(), say: a.say.clone(), bullets: a.bullets.clone(), check: a.check.clone(), not_in_kb: a.not_in_kb, ..Default::default() };
                let evidence = crate::answer_check::evidence(&kb, &card, embedder.as_ref());
                let body = serde_json::json!({
                    "model": model,
                    "max_tokens": crate::answer_check::MAX_TOKENS,
                    "stream": true,
                    "thinking": { "type": "adaptive" },
                    "provider": { "data_collection": "deny" },
                    "system": crate::prompts::instructions(crate::prompts::Task::AnswerCheck),
                    "messages": [{ "role": "user", "content": crate::answer_check::message(&card, &evidence) }],
                });
                let mut text = String::new();
                let sent = rt.block_on(anthropic::stream_to(&client, anthropic::Target::OpenRouter(&key), &body, |d| {
                    text.push_str(d);
                    true
                }));
                match (sent, crate::answer_check::parse(&text)) {
                    (Ok(_), Some(c)) => {
                        eprintln!("     check: {:?}{}", c.grade, c.says.as_deref().map(|s| format!(" ({s})")).unwrap_or_default());
                        Some(c)
                    }
                    (r, _) => {
                        eprintln!("     check failed: {:?} | {text:?}", r.err());
                        None
                    }
                }
            }
            _ => None,
        };
        outcomes.push(Outcome {
            check: checked,
            sent: found.map(|f| f.0),
            rank: found.and_then(|f| f.1),
            grade: graded.as_ref().map(|g| g.grade.clone()),
            grade_why: graded.as_ref().map(|g| g.why.clone()),
            unsupported: graded.map(|g| g.unsupported).unwrap_or_default(),
            raw,
            name: case.name.clone(),
            category: case.category.clone(),
            question: case.latest.clone(),
            now_showing: case.now_showing.clone(),
            expect: case.expect.clone(),
            got: describe(&got),
            pass: verdict.is_ok(),
            why: verdict.err(),
            first_ms,
            total_ms: ms,
            answer: answer_text(&got),
            numbers_removed,
        });
    }
    assert_eq!(errors, 0, "{errors} cases did not run: no result written");
    if let Ok(out) = std::env::var("APARTEE_EVAL_OUT") {
        let report = serde_json::json!({
            "prompt_version": if trial_prompt.is_some() { "trial" } else { prompt::PROMPT_VERSION },
            "model": model,
            "search": search,
            "run_at": crate::store::now_ms(),
            "skipped": skipped,
            "cases": outcomes,
        });
        std::fs::write(&out, serde_json::to_vec_pretty(&report).unwrap()).expect("APARTEE_EVAL_OUT");
        eprintln!("results written to {out}");
    }
    let n = outcomes.len();
    eprintln!(
        "\nCOPILOT EVAL {passed}/{n} passed{} · avg {} ms (prompt {}, search {search})",
        if skipped > 0 { format!(", {skipped} waiting for a label") } else { String::new() },
        total_ms / n.max(1) as u128,
        prompt::PROMPT_VERSION
    );
    let searched: Vec<&Outcome> = outcomes.iter().filter(|o| o.sent.is_some()).collect();
    if !searched.is_empty() {
        eprintln!("SEARCH: a section holding the answer was sent in {}/{} cases", searched.iter().filter(|o| o.sent == Some(true)).count(), searched.len());
    }
    let had_answer = outcomes.iter().filter(|o| o.expect == "answer").count();
    eprintln!(
        "NEEDLESS \"NOT IN KNOWLEDGE\": {}/{had_answer} · ANSWERED WHAT HAS NO ANSWER: {}/{}",
        outcomes.iter().filter(|o| o.expect == "answer" && o.got == "NOT_IN_KB").count(),
        outcomes.iter().filter(|o| o.expect == "not_in_kb" && o.got.starts_with("an answer")).count(),
        outcomes.iter().filter(|o| o.expect == "not_in_kb").count()
    );
    if judge_model.is_some() {
        let count = |g: &str| outcomes.iter().filter(|o| o.grade.as_deref() == Some(g)).count();
        let graded = outcomes.iter().filter(|o| o.grade.is_some()).count();
        eprintln!("JUDGE ({}): right {}, partly {}, wrong {}, missed {} of {graded} cards", judge_model.as_deref().unwrap_or(""), count("right"), count("partly"), count("wrong"), count("missed"));
        for o in outcomes.iter().filter(|o| matches!(o.grade.as_deref(), Some("wrong" | "missed"))) {
            eprintln!("  {} {}: {}", o.grade.as_deref().unwrap_or(""), o.name, o.grade_why.as_deref().unwrap_or(""));
        }
    }
    if run_check {
        use crate::answer_check::Grade;
        let n = |g: Grade| outcomes.iter().filter(|o| o.check.as_ref().is_some_and(|c| c.grade == g)).count();
        eprintln!("CHECK (the app's, after the call): backed {}, partly {}, wrong {}, missed {} of {} cards", n(Grade::Backed), n(Grade::Partly), n(Grade::Wrong), n(Grade::Missed), outcomes.iter().filter(|o| o.check.is_some()).count());
        // Against the judge (which also holds the reference sections): does the check flag what the judge fails?
        let both: Vec<(&str, Grade, &str)> = outcomes.iter().filter_map(|o| Some((o.grade.as_deref()?, o.check.as_ref()?.grade, o.name.as_str()))).collect();
        if !both.is_empty() {
            let judge_bad = |g: &str| matches!(g, "wrong" | "missed");
            let check_bad = |g: Grade| matches!(g, Grade::Wrong | Grade::Missed);
            let caught = both.iter().filter(|(j, c, _)| judge_bad(j) && check_bad(*c)).count();
            let failed = both.iter().filter(|(j, _, _)| judge_bad(j)).count();
            let false_alarms: Vec<&str> = both.iter().filter(|(j, c, _)| *j == "right" && check_bad(*c)).map(|(_, _, n)| *n).collect();
            eprintln!("CHECK vs JUDGE: caught {caught} of the {failed} cards the judge fails; flagged {} cards the judge grades right{}", false_alarms.len(), if false_alarms.is_empty() { String::new() } else { format!(": {}", false_alarms.join("; ")) });
            for (j, c, name) in both.iter().filter(|(j, c, _)| judge_bad(j) != check_bad(*c) || (*j == "partly") != (*c == Grade::Partly)) {
                eprintln!("  differ {name}: judge {j}, check {c:?}");
            }
        }
    }
    if recheck {
        eprintln!("SECOND LOOK: {rechecks} \"Not in your knowledge\" asked again with thinking, {recheck_found} became answers, avg {} ms", recheck_ms / (rechecks.max(1) as u128));
    }
    if cited {
        eprintln!("CITED MODE: a sentence or point with no source left out in {unsourced_cases} cases, a figure in {figure_cases}");
    }
}

/// One card of the check's own test set (evals/apartee/check-cards.json).
#[derive(Deserialize)]
struct CheckCard {
    name: String,
    question: String,
    #[serde(default)]
    say: Option<String>,
    #[serde(default)]
    bullets: Vec<String>,
    #[serde(default)]
    not_in_kb: bool,
    /// backed, partly, wrong, missed.
    expect: String,
}

#[derive(Deserialize)]
struct CheckCards {
    cards: Vec<CheckCard>,
}

/// The check after the call on cards with a known verdict (APARTEE_CHECK_CARDS): does it
/// flag the wrong ones, and leave the right ones alone? A card that states something the
/// knowledge doesn't hold may come back partly or wrong: both send it to a person.
#[test]
#[ignore]
fn check_eval() {
    use crate::answer_check::{self, Grade};
    let doc = eval_knowledge();
    let mut kb = KnowledgeBase::new(&doc);
    let embedder = std::env::var("APARTEE_EMBED_MODEL").ok().map(|dir| {
        let e = load_embedder(std::path::Path::new(&dir));
        kb.attach_vectors(&index_sections(&e, &kb));
        e
    });
    let cards: CheckCards = serde_json::from_str(&std::fs::read_to_string(std::env::var("APARTEE_CHECK_CARDS").expect("APARTEE_CHECK_CARDS")).unwrap()).unwrap();
    let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY");
    let model = std::env::var("APARTEE_CHECK_MODEL").unwrap_or_else(|_| anthropic::OPENROUTER_MODEL.to_string());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = anthropic::http_client();
    let (mut right, mut flagged_bad, mut bad, mut false_alarms, mut good, mut total_ms) = (0, 0, 0, 0, 0, 0u128);
    let mut rows = Vec::new();
    for c in &cards.cards {
        let card = super::Suggestion { question: c.question.clone(), say: c.say.clone(), bullets: c.bullets.clone(), not_in_kb: c.not_in_kb, ..Default::default() };
        let evidence = answer_check::evidence(&kb, &card, embedder.as_ref());
        let body = serde_json::json!({
            "model": model,
            "max_tokens": answer_check::MAX_TOKENS,
            "stream": true,
            "thinking": { "type": "adaptive" },
            "provider": { "data_collection": "deny" },
            "system": crate::prompts::instructions(crate::prompts::Task::AnswerCheck),
            "messages": [{ "role": "user", "content": answer_check::message(&card, &evidence) }],
        });
        let mut text = String::new();
        let t = std::time::Instant::now();
        let sent = rt.block_on(anthropic::stream_to(&client, anthropic::Target::OpenRouter(&key), &body, |d| {
            text.push_str(d);
            true
        }));
        total_ms += t.elapsed().as_millis();
        let got = match (sent, answer_check::parse(&text)) {
            (Ok(_), Some(g)) => g,
            (r, _) => {
                eprintln!("ERR  {}: {:?} | {text:?}", c.name, r.err());
                continue;
            }
        };
        let name = |g: Grade| match g {
            Grade::Backed => "backed",
            Grade::Partly => "partly",
            Grade::Wrong => "wrong",
            Grade::Missed => "missed",
        };
        let exact = name(got.grade) == c.expect;
        // What matters in the app: a card that isn't backed reaches a person; a backed one doesn't.
        let should_flag = c.expect != "backed";
        let flags = got.grade != Grade::Backed;
        if should_flag {
            bad += 1;
            flagged_bad += flags as usize;
        } else {
            good += 1;
            false_alarms += flags as usize;
        }
        right += exact as usize;
        eprintln!("{} {}: expected {}, got {}{}", if exact { "PASS" } else if flags == should_flag { "NEAR" } else { "FAIL" }, c.name, c.expect, name(got.grade), got.says.as_deref().map(|s| format!(" | {s}")).unwrap_or_default());
        rows.push(serde_json::json!({ "name": c.name, "expect": c.expect, "got": name(got.grade), "check": got }));
    }
    eprintln!(
        "\nCHECK EVAL ({model}): exact grade {right}/{} · flagged {flagged_bad} of {bad} cards that aren't backed · false alarms {false_alarms} of {good} backed cards · avg {} ms",
        rows.len(),
        total_ms / rows.len().max(1) as u128
    );
    if let Ok(out) = std::env::var("APARTEE_EVAL_OUT") {
        std::fs::write(&out, serde_json::to_vec_pretty(&serde_json::json!({ "run_at": crate::store::now_ms(), "model": model, "cards": rows })).unwrap()).expect("APARTEE_EVAL_OUT");
    }
}

/// How close the meaning model finds two texts (APARTEE_SIM_A, APARTEE_SIM_B: lines separated by "|").
#[test]
#[ignore]
fn similarity_probe() {
    let e = load_embedder(std::path::Path::new(&std::env::var("APARTEE_EMBED_MODEL").expect("APARTEE_EMBED_MODEL")));
    let a = std::env::var("APARTEE_SIM_A").unwrap();
    let b = std::env::var("APARTEE_SIM_B").unwrap();
    for qa in a.split('|') {
        let va = e.embed_query(qa).unwrap();
        for qb in b.split('|') {
            let as_query = crate::semantic::dot(&va, &e.embed_query(qb).unwrap());
            let as_passage = crate::semantic::dot(&va, &e.embed_passages(&[qb]).unwrap()[0]);
            eprintln!("SIM {as_query:.3} (question to question) {as_passage:.3} (question to passage) | {qa} | {qb}");
        }
    }
}

/// The search score alone (no AI): for each case naming its `sources`, whether one was sent
/// and where the first one ranked, by words and, with APARTEE_EMBED_MODEL, by words + meaning.
#[test]
#[ignore]
fn search_eval() {
    let doc = eval_knowledge();
    let mut kb = KnowledgeBase::new(&doc);
    let cases: Cases = serde_json::from_str(&std::fs::read_to_string(std::env::var("APARTEE_EVAL_CASES").expect("APARTEE_EVAL_CASES")).unwrap()).unwrap();
    assert!(!kb.is_whole(), "this knowledge is sent whole: nothing to search");
    let embedder = std::env::var("APARTEE_EMBED_MODEL").ok().map(|dir| {
        let e = load_embedder(std::path::Path::new(&dir));
        kb.attach_vectors(&index_sections(&e, &kb));
        attach_asks(&mut kb, &e);
        e
    });
    let mut rows = Vec::new();
    for case in cases.cases.iter().filter(|c| !c.sources.is_empty()) {
        let recent: Vec<&str> = case.context.iter().map(|l| l.text.as_str()).collect();
        let words = search_scores(&kb, case, &Query { latest: &case.latest, now_showing: case.now_showing.as_deref(), recent: &recent, also: None }, None).unwrap();
        // APARTEE_MEANING_LINES: how many lines before the question the meaning search reads (to compare).
        let before: Vec<&str> = recent.iter().rev().copied().collect();
        let lines = std::env::var("APARTEE_MEANING_LINES").ok().and_then(|n| n.parse().ok()).unwrap_or(super::kb::MEANING_CONTEXT_LINES);
        // As in the app: the question alone, and (when lines > 0) with the lines before it.
        let with_context = embedder.as_ref().filter(|_| lines > 0 && !before.is_empty()).and_then(|e| e.embed_query(&super::kb::meaning_query(&case.latest, &before, lines)).ok());
        let q = Query { latest: &case.latest, now_showing: case.now_showing.as_deref(), recent: &recent, also: with_context.as_deref() };
        let both = embedder.as_ref().map(|e| search_scores(&kb, case, &q, e.embed_query(&case.latest).ok().as_deref()).unwrap());
        // APARTEE_SEARCH_SHOW=<part of a case's name>: what ranked first for it, by meaning alone and as shipped.
        if std::env::var("APARTEE_SEARCH_SHOW").is_ok_and(|n| case.name.contains(&n)) {
            if let Some(e) = &embedder {
                let v = e.embed_query(&case.latest).ok();
                let show = |label: &str, q: &Query| {
                    eprintln!("-- {} · {label}", case.name);
                    for (i, (chain, sent)) in kb.ranking(q, EXCERPT_BUDGET_CHARS, v.as_deref()).iter().take(8).enumerate() {
                        eprintln!("   {}{} {}", i + 1, if *sent { " sent" } else { "     " }, chain.join(" › "));
                    }
                };
                show("meaning alone", &Query { latest: "", now_showing: None, recent: &[], also: with_context.as_deref() });
                show("as shipped (words + meaning)", &q);
                eprintln!("   sent in all: {} sections", kb.ranking(&q, EXCERPT_BUDGET_CHARS, v.as_deref()).iter().filter(|(_, s)| *s).count());
            }
        }
        rows.push((case.name.clone(), words, both));
    }
    let n = rows.len();
    let line = |label: &str, pick: &dyn Fn(&(String, (bool, Option<usize>), Option<(bool, Option<usize>)>)) -> Option<(bool, Option<usize>)>| {
        let got: Vec<(bool, Option<usize>)> = rows.iter().filter_map(pick).collect();
        if got.is_empty() {
            return;
        }
        let top = |k: usize| got.iter().filter(|(_, r)| r.is_some_and(|r| r <= k)).count();
        eprintln!("SEARCH {label}: sent {}/{n} · ranked first {} · in the first 3 {} · in the first 10 {}", got.iter().filter(|(s, _)| *s).count(), top(1), top(3), top(10));
    };
    for (name, words, both) in &rows {
        let shipped = both.unwrap_or(*words);
        if !shipped.0 {
            eprintln!("MISS {name}: rank {:?} by words, {:?} by words + meaning", words.1, both.and_then(|b| b.1));
        }
    }
    line("words", &|r| Some(r.1));
    line("words + meaning", &|r| r.2);
    if let Ok(out) = std::env::var("APARTEE_EVAL_OUT") {
        let cases: Vec<serde_json::Value> = rows
            .iter()
            .map(|(name, w, b)| serde_json::json!({ "name": name, "sent_words": w.0, "rank_words": w.1, "sent": b.map(|b| b.0), "rank": b.and_then(|b| b.1) }))
            .collect();
        std::fs::write(&out, serde_json::to_vec_pretty(&serde_json::json!({ "run_at": crate::store::now_ms(), "search": cases })).unwrap()).expect("APARTEE_EVAL_OUT");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `sources` entry of the Apartee set names a section of its knowledge copy.
    #[test]
    fn apartee_cases_name_real_sections() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/apartee");
        // A private set: not in every copy of the code.
        if !dir.is_dir() {
            return;
        }
        let mut files: Vec<(String, String)> = std::fs::read_dir(dir.join("knowledge"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap()))
            .collect();
        files.sort();
        let kb = KnowledgeBase::new(&crate::knowledge::combine(&files, &[]));
        assert!(!kb.is_whole());
        let cases: Cases = serde_json::from_str(&std::fs::read_to_string(dir.join("cases.json")).unwrap()).unwrap();
        assert!(cases.cases.len() >= 60);
        // The call-like set (search only) names real sections too.
        let call: Cases = serde_json::from_str(&std::fs::read_to_string(dir.join("cases-call.json")).unwrap()).unwrap();
        assert!(call.cases.len() >= 30);
        let all = kb.all_sections();
        for c in cases.cases.iter().chain(&call.cases) {
            assert!(EXPECTS.contains(&c.expect.as_str()), "{}: bad expect", c.name);
            assert_eq!(c.expect == "answer", !c.sources.is_empty(), "{}: an answer needs its sources, and only an answer", c.name);
            for s in &c.sources {
                assert!(all.iter().any(|(chain, _)| is_source(s, chain)), "{}: no section for {s:?}", c.name);
            }
        }
    }

    #[test]
    fn sources_are_matched_by_file_and_heading() {
        let chain = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_source("faq.md › single sign-on", &chain(&["Faq", "Apartee FAQ", "Does Apartee support single sign-on (SSO)?"])));
        assert!(is_source("security-and-privacy.md", &chain(&["Security and privacy", "Anything"])));
        assert!(!is_source("faq.md › single sign-on", &chain(&["Faq", "Apartee FAQ", "Is there a free trial?"])));
        assert!(!is_source("faq.md › single sign-on", &chain(&["Pricing and plans", "Single sign-on"])));
    }

    #[test]
    fn public_cases_file_is_valid() {
        let cases: Cases = serde_json::from_str(include_str!("../../evals/public/cases.json")).unwrap();
        assert!(cases.cases.len() >= 40);
        for c in &cases.cases {
            assert!(EXPECTS.contains(&c.expect.as_str()), "{}: bad expect", c.name);
            assert!(c.category.is_some(), "{}: no category", c.name);
        }
    }

    #[test]
    fn cases_file_is_valid() {
        let cases: Cases = serde_json::from_str(include_str!("../../evals/public/cases.json")).unwrap();
        assert!(cases.cases.len() >= 10);
        for c in &cases.cases {
            assert!(EXPECTS.contains(&c.expect.as_str()), "{}: bad expect", c.name);
        }
    }

    #[test]
    fn judging() {
        let case = |expect: &str, mention: &[&str]| Case {
            name: "t".into(),
            listen_only: false,
            now_showing: None,
            context: vec![],
            latest_who: None,
            latest: "q".into(),
            expect: expect.into(),
            mention: mention.iter().map(|s| s.to_string()).collect(),
            forbid: vec![],
            category: None,
            sources: vec![],
            facts: vec![],
            verdict: None,
            language: None,
            reference: None,
            note: None,
            source: None,
        };
        let ans = |not_in_kb: bool, check: Option<&str>, bullet: &str| {
            Parsed::Answer(prompt::Answer { question: "q".into(), say: None, bullets: vec![bullet.into()], source: None, not_in_kb, check: check.map(Into::into), code: None, ..Default::default() })
        };
        assert!(judge(&case("none", &[]), &Parsed::NoQuestion).is_ok());
        assert!(judge(&case("none", &[]), &ans(false, None, "x")).is_err());
        assert!(judge(&case("answer", &["azure"]), &ans(false, None, "Azure Repos is supported")).is_ok());
        assert!(judge(&case("answer", &["azure"]), &ans(false, None, "GitHub only")).is_err());
        assert!(judge(&case("cautious", &[]), &ans(false, Some("not confirmed for Repo Health"), "x")).is_ok());
        assert!(judge(&case("cautious", &[]), &ans(false, None, "yes")).is_err());
        assert!(judge(&case("answer", &[]), &ans(false, None, "")).is_err(), "an empty card is no answer");
        assert!(judge(&case("not_in_kb", &[]), &ans(true, None, "")).is_ok());
    }
}
