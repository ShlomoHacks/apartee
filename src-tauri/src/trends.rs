//! What comes up across calls: the questions prospects ask most, the concerns
//! and objections they raise (recap risks), and the competitors they mention.
//! Similar wordings are grouped by meaning (the local search model) when it is
//! loaded, by shared words otherwise. Local only, no AI call.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::insights::{similarity, words};
use crate::store::Store;

/// Same topic: the search model's own threshold (Embedder::same_meaning), or share of words.
const SAME_WORDS: f64 = 0.45;
const TOP: usize = 15;
const DAY_MS: u64 = 86_400_000;

#[derive(Debug, Clone, Serialize)]
pub struct Topic {
    /// The latest wording.
    pub label: String,
    /// Other wordings, most recent first (up to 3).
    pub variants: Vec<String>,
    /// Calls where it came up.
    pub calls: usize,
    pub prospects: Vec<String>,
    pub last_at: u64,
    /// Questions only: times the copilot found the answer in your knowledge.
    pub answered: usize,
    pub times: usize,
    /// The latest call where it came up.
    pub project_id: String,
    pub recording_id: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Trends {
    pub days: u32,
    pub calls: usize,
    pub by_meaning: bool,
    pub questions: Vec<Topic>,
    pub concerns: Vec<Topic>,
    pub competitors: Vec<Topic>,
}

#[derive(Clone)]
struct Item {
    text: String,
    recording_id: String,
    project_id: String,
    prospect: String,
    at: u64,
    answered: bool,
}

/// `days` = 0: every call.
pub fn trends(store: &Store, embedder: Option<&crate::semantic::Embedder>, days: u32, now: u64) -> Trends {
    let since = if days == 0 { 0 } else { now.saturating_sub(days as u64 * DAY_MS) };
    let (mut questions, mut concerns, mut competitors) = (Vec::new(), Vec::new(), Vec::new());
    let mut calls = 0;
    for p in store.list_projects() {
        let recaps: HashMap<String, crate::recap::Recap> = store.recaps(&p.project.id).into_iter().map(|(_, id, _, r)| (id, r)).collect();
        for r in store.list_recordings(&p.project.id).unwrap_or_default() {
            if r.started_at < since {
                continue;
            }
            calls += 1;
            let item = |text: &str, answered: bool| Item {
                text: text.trim().to_string(),
                recording_id: r.id.clone(),
                project_id: p.project.id.clone(),
                prospect: p.project.name.clone(),
                at: r.started_at,
                answered,
            };
            for s in store.suggestions(&p.project.id, &r.id) {
                if s.question.trim().len() >= 8 {
                    questions.push(item(&s.question, !s.not_in_kb));
                }
            }
            if let Some(recap) = recaps.get(&r.id) {
                concerns.extend(recap.risks.iter().filter(|t| meaningful(t)).map(|t| item(t, false)));
                competitors.extend(recap.competitors.iter().filter(|t| meaningful(t)).map(|t| item(&competitor_name(t), false)));
            }
        }
    }
    Trends {
        days,
        calls,
        by_meaning: embedder.is_some(),
        questions: group(questions, embedder),
        concerns: group(concerns, embedder),
        // Names: exact grouping is right ("Snyk" vs "Wiz" are close in meaning).
        competitors: group(competitors, None),
    }
}

fn meaningful(t: &str) -> bool {
    let t = t.trim();
    t.len() >= 2 && t != "-" && !t.eq_ignore_ascii_case("none")
}

/// "Snyk: they use it for SCA today" -> "Snyk".
fn competitor_name(t: &str) -> String {
    let t = t.trim();
    let cut = t.find([':', '(', '–', '—', ',']).unwrap_or(t.len());
    let cut = t.find(" - ").map(|i| i.min(cut)).unwrap_or(cut);
    t[..cut].trim().to_string()
}

fn group(mut items: Vec<Item>, embedder: Option<&crate::semantic::Embedder>) -> Vec<Topic> {
    // Oldest first, so later wordings become the label.
    items.sort_by_key(|i| i.at);
    let vectors: Option<Vec<Vec<f32>>> = embedder.and_then(|e| {
        let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
        e.embed_similar(&texts).ok()
    });
    let same_meaning = embedder.map(|e| e.same_meaning()).unwrap_or(1.0);
    struct G {
        centroid: Vec<f32>,
        words: HashSet<String>,
        members: Vec<usize>,
    }
    let mut groups: Vec<G> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let w = words(&it.text);
        let best = groups
            .iter_mut()
            .map(|g| {
                let score = match &vectors {
                    Some(v) => crate::semantic::dot(&g.centroid, &v[i]) as f64 / same_meaning as f64,
                    None => similarity(&g.words, &w) / SAME_WORDS,
                };
                (score, g)
            })
            .filter(|(s, _)| *s >= 1.0)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, g)) => {
                if let Some(v) = &vectors {
                    let n = g.members.len() as f32;
                    let c: Vec<f32> = g.centroid.iter().zip(&v[i]).map(|(a, b)| (a * n + b) / (n + 1.0)).collect();
                    let norm = c.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
                    g.centroid = c.into_iter().map(|x| x / norm).collect();
                }
                g.words.extend(w);
                g.members.push(i);
            }
            None => groups.push(G { centroid: vectors.as_ref().map(|v| v[i].clone()).unwrap_or_default(), words: w, members: vec![i] }),
        }
    }
    let mut out: Vec<Topic> = groups
        .into_iter()
        .map(|g| {
            let m: Vec<&Item> = g.members.iter().rev().map(|&i| &items[i]).collect();
            let latest = m[0];
            let mut variants: Vec<String> = Vec::new();
            for it in &m[1..] {
                if !it.text.eq_ignore_ascii_case(&latest.text) && !variants.iter().any(|v| v.eq_ignore_ascii_case(&it.text)) && variants.len() < 3 {
                    variants.push(it.text.clone());
                }
            }
            let mut prospects: Vec<String> = Vec::new();
            for it in &m {
                if !prospects.contains(&it.prospect) {
                    prospects.push(it.prospect.clone());
                }
            }
            Topic {
                label: latest.text.clone(),
                variants,
                calls: m.iter().map(|i| i.recording_id.as_str()).collect::<HashSet<_>>().len(),
                prospects,
                last_at: latest.at,
                answered: m.iter().filter(|i| i.answered).count(),
                times: m.len(),
                project_id: latest.project_id.clone(),
                recording_id: latest.recording_id.clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| b.calls.cmp(&a.calls).then(b.times.cmp(&a.times)).then(b.last_at.cmp(&a.last_at)));
    out.truncate(TOP);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(text: &str, rec: &str, at: u64) -> Item {
        Item { text: text.into(), recording_id: rec.into(), project_id: "p".into(), prospect: "Acme".into(), at, answered: false }
    }

    #[test]
    fn similar_wordings_group_and_count_calls() {
        let g = group(
            vec![
                it("Do you support single sign-on with Okta?", "r1", 1),
                it("Does it support Okta single sign-on?", "r2", 2),
                it("What does it cost per seat?", "r2", 3),
                it("Do you support single sign-on with Okta", "r2", 4),
            ],
            None,
        );
        assert_eq!(g[0].calls, 2);
        assert_eq!(g[0].times, 3);
        assert_eq!(g[0].label, "Do you support single sign-on with Okta");
        assert_eq!(g.len(), 2);
    }

    #[test]
    fn competitor_names_are_cut_from_notes() {
        assert_eq!(competitor_name("Snyk: used today for SCA"), "Snyk");
        assert_eq!(competitor_name("Wiz (evaluating)"), "Wiz");
        assert_eq!(competitor_name("GitHub Advanced Security - piloting"), "GitHub Advanced Security");
    }
}

/// On the real app data (read only):
///   APARTEE_DATA="$HOME/Library/Application Support/com.apartee.app" [APARTEE_EMBED_MODEL=<dir>]
#[cfg(test)]
#[test]
#[ignore]
fn trends_on_real_data() {
    let root = std::path::PathBuf::from(std::env::var("APARTEE_DATA").unwrap());
    let store = Store::new(root.clone());
    let embed = std::env::var("APARTEE_EMBED_MODEL").ok().map(|m| crate::semantic::Embedder::load(std::path::Path::new(&m)).unwrap());
    let t0 = std::time::Instant::now();
    let tr = trends(&store, embed.as_ref(), 0, crate::store::now_ms());
    eprintln!("{} calls · by meaning {} · {:?}", tr.calls, tr.by_meaning, t0.elapsed());
    for (name, list) in [("QUESTIONS", &tr.questions), ("CONCERNS", &tr.concerns), ("COMPETITORS", &tr.competitors)] {
        eprintln!("== {name}");
        for t in list.iter().take(8) {
            eprintln!("  {} calls · {}x · {} | also: {}", t.calls, t.times, t.label.chars().take(90).collect::<String>(), t.variants.iter().map(|v| v.chars().take(50).collect::<String>()).collect::<Vec<_>>().join(" / "));
        }
    }
    for p in store.list_projects() {
        let b = crate::prepare::brief(&store, &root, &root.join("knowledge"), &p.project.id, crate::store::now_ms()).unwrap();
        eprintln!("PREP {}: {} calls, owed {}, next {}, open q {}, checklist left {}, competitors {:?}, cards {}", b.project_name, b.calls, b.owed.len(), b.next_steps.len(), b.open_questions.len(), b.checklist_left.len(), b.competitors, b.battlecards.len());
    }
}
