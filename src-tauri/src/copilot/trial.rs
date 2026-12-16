//! "Test a question" (answer accuracy audit, step 2): what the copilot would show on a
//! call if a prospect asked this, without a call. The same knowledge, search, request and
//! checks as the live path (mod.rs), with one line of transcript: the question.
//!
//! The card is built like the live one (the figures, snippet and source checks). If those
//! checks change in mod.rs, change them here too.

use std::collections::HashSet;

use super::kb::{self, KnowledgeBase};
use super::prompt::{self, AnswerParser, ContextLine, MessageParts, Parsed};
use super::{anthropic, approved_for, keep_backed_numbers, Provider, SavedAnswer, Suggestion};

/// What a test shows: the card (none when the copilot would stay silent), and the
/// sections of the knowledge that were read for it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Trial {
    pub card: Option<Suggestion>,
    /// Titles of the sections sent with the request, file first: "Faq › Is there a free trial?".
    /// Empty when the knowledge is small enough to be read whole.
    pub sent: Vec<String>,
    /// The knowledge is read whole for every question.
    pub whole: bool,
    /// How long the answer took.
    pub ms: u64,
}

pub async fn try_question(provider: &Provider, knowledge_base: &str, saved: &[SavedAnswer], semantic: Option<&crate::semantic::Semantic>, question: &str, language: &str) -> anyhow::Result<Trial> {
    let question = question.trim();
    let mut kb = KnowledgeBase::new(knowledge_base);
    if let Some(s) = semantic {
        kb.attach_vectors(&crate::semantic::VectorCache::load(&s.knowledge_dir));
        kb.attach_asks(&crate::asks::vectors(&s.knowledge_dir));
    }
    let query_vec = semantic.filter(|_| kb.has_vectors()).and_then(|s| s.embedder.embed_query(question).ok());
    let q = kb::Query { latest: question, now_showing: None, recent: &[], also: None };
    let excerpts = kb.excerpts_with(&q, kb::EXCERPT_BUDGET_CHARS, query_vec.as_deref());
    let sent = kb.sent_titles(&q, kb::EXCERPT_BUDGET_CHARS, query_vec.as_deref());
    let transcript = [ContextLine { speaker_is_client: true, text: question, voice: None }];
    let user = prompt::user_message(&MessageParts {
        transcript: &transcript,
        already_answered: &[],
        ask: prompt::Ask::Latest(question),
        language,
        checklist_open: &[],
        earlier_summary: None,
        now_showing: None,
        listen_only: false,
        kb_excerpts: excerpts.as_deref(),
    });
    let kb_block = super::with_saved(&kb.system_block(), saved);
    let mut parser = AnswerParser::default();
    let started = std::time::Instant::now();
    provider
        .stream(&anthropic::http_client(), &kb_block, None, &user, false, false, |delta| {
            parser.push(delta);
            !matches!(parser.state(), Parsed::Malformed(_))
        })
        .await?;
    parser.finish();
    let ms = started.elapsed().as_millis() as u64;
    let card = match parser.state() {
        Parsed::Answer(a) if super::has_content(&a) => Some(card(&super::resolve_saved(a, saved), knowledge_base, saved, &kb, &kb_block, excerpts.as_deref(), question, ms)),
        _ => None,
    };
    Ok(Trial { card, sent, whole: kb.is_whole(), ms })
}

/// The finished card, with the live path's checks: figures the AI wasn't given are left
/// out, a snippet shows only when it is in the knowledge word for word, and the source
/// must be one of its headings.
fn card(a: &prompt::Answer, knowledge_base: &str, saved: &[SavedAnswer], kb: &KnowledgeBase, kb_block: &str, excerpts: Option<&str>, question: &str, ms: u64) -> Suggestion {
    let given = if kb.is_whole() { knowledge_base.to_string() } else { format!("{kb_block}\n{}", excerpts.unwrap_or("")) };
    let allowed: HashSet<String> = prompt::numbers_in(&given).into_iter().chain(prompt::numbers_in(question)).collect();
    // A saved answer named by its number: its own words, never checked or cut.
    let (say, mut bullets, numbers_removed) = if a.saved.is_some() { (a.say.clone(), Vec::new(), false) } else { keep_backed_numbers(a, true, &allowed) };
    let code = a.code.as_ref().filter(|c| !c.trim().is_empty());
    let verified = code.is_some_and(|c| prompt::code_in_knowledge(c, &prompt::flatten(knowledge_base)));
    if verified {
        bullets.truncate(2);
    }
    let headings = prompt::normalised(&prompt::headings(knowledge_base));
    Suggestion {
        id: 0,
        question: a.question.clone(),
        say,
        sensitive: crate::mastery::sensitive(&a.question),
        bullets,
        source: a.source.clone(),
        source_verified: a.source.as_deref().map(|s| prompt::source_in(s, &headings)).unwrap_or(false),
        not_in_kb: a.not_in_kb,
        done: true,
        latency_ms: ms,
        on_demand: false,
        check: a.check.clone(),
        code: if verified { code.cloned() } else { None },
        code_removed: code.is_some() && !verified,
        numbers_removed,
        unsourced_removed: false,
        feedback: None,
        shown_ms: None,
        quiet: false,
        changed: false,
        held: false,
            checked: None,
            approved: approved_for(a.source.as_deref(), saved, crate::display::now().exact),
    }
}
