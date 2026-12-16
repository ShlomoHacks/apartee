//! Request replay: runs a real recording through the copilot's decisions and
//! prompt building, without calling the AI, and counts the requests per call-hour
//! and their size. Used to measure each saving before keeping it.
//!   APARTEE_DATA="$HOME/Library/Application Support/com.apartee.app" \
//!   APARTEE_REC=<project>/<recording> [APARTEE_EMBED_MODEL=<dir>] \
//!   cargo test --release --lib request_replay -- --ignored --nocapture

use std::collections::VecDeque;

use super::kb::{KnowledgeBase, Query, EXCERPT_BUDGET_CHARS};
use super::prompt::{self, Ask, ContextLine, MessageParts};
use super::*;

/// Characters per token for Claude Haiku 5.5's tokenizer on this kind of text
/// (its tokenizer counts about 30% more tokens than older ones).
const CHARS_PER_TOKEN: f64 = 3.1;

#[derive(Clone, Copy)]
pub struct Variant {
    pub name: &'static str,
    pub excerpt_budget: usize,
    pub checklist_every_ms: u64,
}

#[derive(Default, Debug)]
pub struct Totals {
    pub calls: usize,
    /// Of which checklist checks.
    pub checks: usize,
    pub system_chars: usize,
    pub user_chars: usize,
}

pub fn replay(d: &crate::store::RecordingDetail, kb: &KnowledgeBase, embed: Option<&crate::semantic::Embedder>, v: Variant) -> Totals {
    let names = &d.speakers;
    let listen = d.meta.mode == crate::store::Mode::Listen;
    let system = serde_json::to_string(&prompt::request_body("m", &kb.system_block(), None, "")["system"]).unwrap();
    let mut history: VecDeque<TranscriptLine> = VecDeque::new();
    let mut t = Totals::default();
    let has_checklist = !d.checklist.is_empty();
    let mut last_check_ms = 0u64;
    for line in d.lines.iter().filter(|l| !l.partial) {
        history.push_back(line.clone());
        trim_window(&mut history);
        if line.speaker != Speaker::Client || prompt::is_trivial(&line.text) || is_team(line, names) {
            // Your (or a teammate's) speech: a checklist check at most every CHECKLIST_EVERY.
            if has_checklist && !prompt::is_trivial(&line.text) && line.end_ms.saturating_sub(last_check_ms) >= v.checklist_every_ms {
                last_check_ms = line.end_ms;
                let window: Vec<&TranscriptLine> = history.iter().collect();
                let ctx_owned = context_of(&window, names);
                let ctx: Vec<ContextLine> = ctx_owned.iter().map(|(c, tx, vo)| ContextLine { speaker_is_client: *c, text: tx, voice: vo.as_deref() }).collect();
                let open: Vec<(usize, String, bool, Option<String>)> = d.checklist.iter().enumerate().map(|(i, it)| (i + 1, it.item.text.clone(), false, it.item.answer.clone())).collect();
                let user = prompt::user_message(&MessageParts {
                    transcript: &ctx,
                    already_answered: &[],
                    ask: Ask::ChecklistOnly,
                    language: &d.meta.language,
                    checklist_open: &open,
                    earlier_summary: None,
                    now_showing: None,
                    listen_only: listen,
                    kb_excerpts: None,
                });
                t.checks += 1;
                t.calls += 1;
                t.system_chars += system.len();
                t.user_chars += user.len();
            }
            continue;
        }
        let window: Vec<&TranscriptLine> = history.iter().collect();
        let ctx_owned = context_of(&window, names);
        let ctx: Vec<ContextLine> = ctx_owned.iter().map(|(c, tx, vo)| ContextLine { speaker_is_client: *c, text: tx, voice: vo.as_deref() }).collect();
        let recent: Vec<&str> = window.iter().rev().take(KB_QUERY_LINES).map(|l| l.text.as_str()).collect();
        let qv = embed.and_then(|e| e.embed_query(&line.text).ok());
        let excerpts = kb.excerpts_with(&Query { latest: &line.text, now_showing: None, recent: &recent, also: None }, v.excerpt_budget, qv.as_deref());
        let user = prompt::user_message(&MessageParts {
            transcript: &ctx,
            already_answered: &[],
            ask: Ask::Latest(&line.text),
            language: &d.meta.language,
            checklist_open: &[],
            earlier_summary: None,
            now_showing: None,
            listen_only: listen,
            kb_excerpts: excerpts.as_deref(),
        });
        t.calls += 1;
        t.system_chars += system.len();
        t.user_chars += user.len();
    }
    t
}

#[test]
#[ignore]
fn request_replay() {
    let root = std::path::PathBuf::from(std::env::var("APARTEE_DATA").unwrap());
    let store = crate::store::Store::new(root.clone());
    let kdir = root.join("knowledge");
    let doc = crate::knowledge::Knowledge::new(&kdir).combined().unwrap();
    let mut kb = KnowledgeBase::new(&doc);
    let embed = std::env::var("APARTEE_EMBED_MODEL").ok().map(|m| crate::semantic::Embedder::load(std::path::Path::new(&m)).unwrap());
    if embed.is_some() {
        kb.attach_vectors(&crate::semantic::VectorCache::load(&kdir));
    }
    let before = Variant { name: "before", excerpt_budget: 40_000, checklist_every_ms: 15_000 };
    let variants = [before, Variant { name: "now", excerpt_budget: EXCERPT_BUDGET_CHARS, checklist_every_ms: 60_000, ..before }];
    for p in store.list_projects() {
        for m in store.list_recordings(&p.project.id).unwrap_or_default() {
            let Ok(d) = store.get_recording(&p.project.id, &m.id) else { continue };
            let lines = d.lines.iter().filter(|l| !l.partial).count();
            if lines < 10 {
                continue;
            }
            let hours = d.lines.last().map(|l| l.end_ms).unwrap_or(1) as f64 / 3_600_000.0;
            eprintln!("\n{} · {} · {:?} · {} lines · {:.0} min · checklist {} · named voices {}", p.project.name, m.title, d.meta.mode, lines, hours * 60.0, d.checklist.len(), d.speakers.len());
            for v in variants {
                let t = replay(&d, &kb, embed.as_ref(), v);
                eprintln!(
                    "  {:<17} {:>4} calls ({:>3} checklist, {:>4.0}/h) · {:>5.0} tokens/call",
                    v.name,
                    t.calls,
                    t.checks,
                    t.calls as f64 / hours,
                    if t.calls > 0 { (t.system_chars + t.user_chars) as f64 / t.calls as f64 / CHARS_PER_TOKEN } else { 0.0 }
                );
            }
        }
    }
}

