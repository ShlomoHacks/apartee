//! The questions each section of the knowledge answers, as a prospect would ask them
//! aloud (answer accuracy audit, step 5). The AI writes them once per section, in
//! batches, after the knowledge is indexed; the search then matches what was said on the
//! call against them too. A vague spoken question ("what are we talking about per rep?")
//! is far from a page of documentation and close to another question ("how much is it
//! per person?"). Measured on 36 call-like questions: the answer's text was sent for 35
//! with them, 30 without.
//!
//! Kept beside the knowledge: `asks.json` (section key → questions) and the questions'
//! meaning vectors in `asks-embeddings.bin`, both encrypted like the rest.

use std::collections::HashMap;
use std::path::Path;

use crate::copilot::kb::KnowledgeBase;
use crate::semantic::{text_key, Embedder, VectorCache};

const FILE: &str = "asks.json";
pub const VECTORS_FILE: &str = "asks-embeddings.bin";
/// Sections sent in one request.
pub const BATCH: usize = 8;
/// What of each section the AI reads (the start says what it is about).
const SECTION_CHARS: usize = 1_200;
/// A section shorter than this holds too little to ask about.
const MIN_SECTION_CHARS: usize = 80;
/// Questions kept per section.
const PER_SECTION: usize = 5;
pub const MAX_TOKENS: u32 = 900;

/// Section key (`semantic::text_key` of its embedding text) → its questions. An empty
/// list is remembered too: the section was read and has nothing to ask about.
pub type Asks = HashMap<u64, Vec<String>>;

pub fn load(knowledge_dir: &Path) -> Asks {
    let raw: HashMap<String, Vec<String>> = crate::vault::read(&knowledge_dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    raw.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect()
}

fn save(knowledge_dir: &Path, asks: &Asks) -> anyhow::Result<()> {
    let raw: HashMap<String, &Vec<String>> = asks.iter().map(|(k, v)| (k.to_string(), v)).collect();
    crate::vault::write(&knowledge_dir.join(FILE), serde_json::to_vec(&raw)?)?;
    Ok(())
}

/// The request for one batch: the sections, numbered from 1.
pub fn message(sections: &[&str]) -> String {
    sections.iter().enumerate().map(|(i, t)| format!("[{}]\n{}\n\n", i + 1, t.chars().take(SECTION_CHARS).collect::<String>())).collect()
}

/// The reply read (pure): for each of the `n` sections, its questions ("3: can we try it first?").
pub fn parse(reply: &str, n: usize) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new(); n];
    for line in reply.lines() {
        let Some((number, question)) = line.trim().split_once(':') else { continue };
        let Ok(i) = number.trim().trim_matches(|c| c == '[' || c == ']').parse::<usize>() else { continue };
        let q = question.trim();
        if i >= 1 && i <= n && !q.is_empty() && out[i - 1].len() < PER_SECTION {
            out[i - 1].push(q.chars().take(200).collect());
        }
    }
    out
}

/// The sections still without questions: (key, text).
pub fn missing(kb: &KnowledgeBase, asks: &Asks) -> Vec<(u64, String)> {
    kb.embedding_texts().into_iter().filter(|t| t.trim().len() >= MIN_SECTION_CHARS).map(|t| (text_key(&t), t)).filter(|(k, _)| !asks.contains_key(k)).collect()
}

/// Write the questions of the sections that have none yet, a batch at a time, saving as
/// it goes; `go_on` is asked before each batch (false: stop, the rest waits for the next
/// time). Returns how many sections were read. Sections no longer in the knowledge are
/// dropped from the file.
pub async fn update(provider: &crate::copilot::Provider, knowledge_dir: &Path, kb: &KnowledgeBase, mut go_on: impl FnMut() -> bool) -> anyhow::Result<usize> {
    let mut asks = load(knowledge_dir);
    let current: std::collections::HashSet<u64> = kb.embedding_texts().iter().map(|t| text_key(t)).collect();
    let before = asks.len();
    asks.retain(|k, _| current.contains(k));
    let mut dirty = asks.len() != before;
    let todo = missing(kb, &asks);
    let client = crate::copilot::anthropic::patient_client();
    let (mut done, mut failures) = (0, 0);
    for batch in todo.chunks(BATCH) {
        if !go_on() {
            break;
        }
        let texts: Vec<&str> = batch.iter().map(|(_, t)| t.as_str()).collect();
        match provider.complete(&client, crate::prompts::Task::SectionQuestions, &message(&texts), MAX_TOKENS).await {
            Ok(reply) => {
                for ((key, _), questions) in batch.iter().zip(parse(&reply, batch.len())) {
                    asks.insert(*key, questions);
                }
                done += batch.len();
                dirty = true;
                failures = 0;
                if done % (BATCH * 10) == 0 {
                    save(knowledge_dir, &asks)?;
                }
            }
            Err(e) => {
                log::warn!("section questions: a batch failed: {e:#}");
                failures += 1;
                // The month's AI limit, or offline: the rest waits for the next indexing.
                if failures >= 3 {
                    break;
                }
            }
        }
        // Well under the server's limit per minute, and gentle beside a call starting.
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    }
    if dirty {
        save(knowledge_dir, &asks)?;
    }
    Ok(done)
}

/// The vectors of every question (computed for the new ones and kept in their own
/// file), by section key: what `KnowledgeBase::attach_asks` takes.
pub fn index(embedder: &Embedder, knowledge_dir: &Path) -> anyhow::Result<usize> {
    let asks = load(knowledge_dir);
    let mut cache = VectorCache::load_file(knowledge_dir, VECTORS_FILE);
    let questions: Vec<&String> = asks.values().flatten().collect();
    let keys: Vec<u64> = questions.iter().map(|q| text_key(q)).collect();
    let mut new = 0;
    for q in &questions {
        let k = text_key(q);
        if !cache.vectors.contains_key(&k) {
            cache.vectors.insert(k, embedder.embed_query(q)?);
            new += 1;
        }
    }
    let wanted: std::collections::HashSet<u64> = keys.iter().copied().collect();
    if new > 0 || cache.vectors.keys().any(|k| !wanted.contains(k)) {
        cache.save(&keys)?;
    }
    Ok(new)
}

/// What a call loads: each section's question vectors, by section key.
pub fn vectors(knowledge_dir: &Path) -> HashMap<u64, Vec<Vec<f32>>> {
    let asks = load(knowledge_dir);
    if asks.is_empty() {
        return HashMap::new();
    }
    let cache = VectorCache::load_file(knowledge_dir, VECTORS_FILE);
    asks.into_iter().map(|(section, qs)| (section, qs.iter().filter_map(|q| cache.vectors.get(&text_key(q)).cloned()).collect())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reply_is_read_by_section_number() {
        let reply = "1: how much is it per person?\n1: is there a discount if we pay yearly?\n[2]: can we try it before signing anything?\n3:\nnot a line\n9: out of range\n2: is the trial free?";
        let got = parse(reply, 3);
        assert_eq!(got[0], vec!["how much is it per person?", "is there a discount if we pay yearly?"]);
        assert_eq!(got[1], vec!["can we try it before signing anything?", "is the trial free?"]);
        assert!(got[2].is_empty(), "a section with nothing to ask about");
        let many: String = (0..9).map(|i| format!("1: question {i}?\n")).collect();
        assert_eq!(parse(&many, 1)[0].len(), PER_SECTION);
    }

    #[test]
    fn sections_are_numbered_and_cut() {
        let long = "x".repeat(5_000);
        let m = message(&["## Pricing\n$59 a seat.", &long]);
        assert!(m.starts_with("[1]\n## Pricing\n$59 a seat.\n\n[2]\n"));
        assert!(m.len() < 1_400);
    }
}
