//! Views across all projects: the home overview, the open-questions inbox
//! (what the copilot couldn't answer, grouped), and search in every call.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::copilot::kb::tokenize;
use crate::knowledge::{Knowledge, LearnedAnswer};
use crate::store::{RecordingMeta, Store};

/// Two questions are the same when their words overlap this much.
pub(crate) const SAME_QUESTION: f64 = 0.5;
const WEEK_MS: u64 = 7 * 24 * 3_600_000;

#[derive(Debug, Clone, Serialize)]
pub struct RecentRecording {
    #[serde(flatten)]
    pub meta: RecordingMeta,
    pub project_name: String,
    /// Questions in it the copilot couldn't answer and nobody has answered since.
    pub open_questions: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct WeekStats {
    pub recordings: usize,
    pub minutes: u64,
    /// Client questions the copilot handled this week, and how many it could answer.
    pub questions: usize,
    pub answered: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub recent: Vec<RecentRecording>,
    pub week: WeekStats,
    pub open_questions: usize,
    /// The most asked open questions.
    pub top_open: Vec<QuestionGroup>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QuestionStatus {
    Open,
    Answered,
    Dismissed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Asked {
    pub project_id: String,
    pub project_name: String,
    pub recording_id: String,
    pub recording_title: String,
    pub at: u64,
    /// The wording this time.
    pub question: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionGroup {
    /// Stable id (the first wording's words), used to dismiss it.
    pub key: String,
    /// The latest wording.
    pub question: String,
    /// Every time it was asked, newest first.
    pub asked: Vec<Asked>,
    pub status: QuestionStatus,
    pub learned: Option<LearnedAnswer>,
    /// All questions only: how many of `asked` the copilot answered from the knowledge.
    #[serde(default)]
    pub answered: usize,
    /// All questions only: the copilot's latest answer from the knowledge (what to say, else its points).
    #[serde(default)]
    pub answer: Option<String>,
    /// Where that answer came from.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub project_id: String,
    pub project_name: String,
    pub recording_id: String,
    pub recording_title: String,
    pub started_at: u64,
    /// "transcript" or "suggestion".
    pub kind: &'static str,
    pub at_ms: u64,
    pub text: String,
}

pub fn words(text: &str) -> HashSet<String> {
    tokenize(text).into_iter().collect()
}

pub fn similarity(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(b).count() as f64 / a.union(b).count() as f64
}

fn key_of(w: &HashSet<String>) -> String {
    let mut v: Vec<&str> = w.iter().map(String::as_str).collect();
    v.sort_unstable();
    v.join(" ")
}

fn dismissed_path(knowledge_dir: &Path) -> PathBuf {
    knowledge_dir.join("dismissed.json")
}

pub fn dismissed(knowledge_dir: &Path) -> HashSet<String> {
    crate::vault::read(&dismissed_path(knowledge_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Mark a question as not needing an answer (e.g. small talk), or reopen it.
pub fn set_dismissed(knowledge_dir: &Path, key: &str, dismiss: bool) -> anyhow::Result<()> {
    let mut set = dismissed(knowledge_dir);
    if dismiss {
        set.insert(key.to_string());
    } else {
        set.remove(key);
    }
    std::fs::create_dir_all(knowledge_dir)?;
    crate::vault::write(&dismissed_path(knowledge_dir), serde_json::to_vec_pretty(&set)?)?;
    Ok(())
}

/// Every recording of every project, newest first, with its project's name.
fn all_recordings(store: &Store) -> Vec<(RecordingMeta, String)> {
    let mut out: Vec<(RecordingMeta, String)> = store
        .list_projects()
        .into_iter()
        .flat_map(|p| {
            let name = p.project.name.clone();
            store.list_recordings(&p.project.id).unwrap_or_default().into_iter().map(move |r| (r, name.clone()))
        })
        .collect();
    out.sort_by_key(|(r, _)| std::cmp::Reverse(r.started_at));
    out
}

/// What the copilot couldn't answer, across all calls, with similar questions merged.
/// The questions the copilot couldn't answer from the knowledge, grouped (most asked first).
pub fn questions(store: &Store, knowledge_dir: &Path) -> Vec<QuestionGroup> {
    group_questions(store, knowledge_dir, false)
}

/// Every question prospects asked on calls, answered from the knowledge or not, grouped the same
/// way (most recent first). Not the rep's own asks (the Ask box, quick prompts).
pub fn all_questions(store: &Store, knowledge_dir: &Path) -> Vec<QuestionGroup> {
    let mut out = group_questions(store, knowledge_dir, true);
    out.sort_by(|a, b| b.asked[0].at.cmp(&a.asked[0].at));
    out
}

fn group_questions(store: &Store, knowledge_dir: &Path, all: bool) -> Vec<QuestionGroup> {
    let learned = Knowledge::new(knowledge_dir).learned();
    let learned_words: Vec<(HashSet<String>, &LearnedAnswer)> = learned.iter().map(|l| (words(&l.question), l)).collect();
    let dismissed = dismissed(knowledge_dir);

    // Oldest first, so the key is the first wording and stays stable.
    // With each time asked: the copilot's answer from the knowledge, when it gave one.
    let mut asked: Vec<(Asked, HashSet<String>, Option<(String, Option<String>)>)> = Vec::new();
    for (r, project_name) in all_recordings(store).into_iter().rev() {
        for s in store.suggestions(&r.project_id, &r.id) {
            let wanted = if all { !s.on_demand } else { s.not_in_kb };
            if !wanted || s.question.trim().is_empty() {
                continue;
            }
            let answer = (!s.not_in_kb)
                .then(|| s.say.as_deref().map(str::trim).filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| s.bullets.join("\n")))
                .filter(|a| !a.trim().is_empty())
                .map(|a| (a, s.source.clone()));
            let w = words(&s.question);
            if w.is_empty() {
                continue;
            }
            asked.push((
                Asked {
                    project_id: r.project_id.clone(),
                    project_name: project_name.clone(),
                    recording_id: r.id.clone(),
                    recording_title: r.title.clone(),
                    at: r.started_at,
                    question: s.question.trim().to_string(),
                },
                w,
                answer,
            ));
        }
    }

    let mut groups: Vec<(HashSet<String>, QuestionGroup)> = Vec::new();
    for (a, w, answer) in asked {
        let best = groups
            .iter_mut()
            .map(|(gw, g)| (similarity(gw, &w), gw, g))
            .filter(|(sim, _, _)| *sim >= SAME_QUESTION)
            .max_by(|x, y| x.0.total_cmp(&y.0));
        let g = match best {
            Some((_, gw, g)) => {
                gw.extend(w);
                g.question = a.question.clone();
                g.asked.push(a);
                g
            }
            None => {
                let key = key_of(&w);
                groups.push((
                    w,
                    QuestionGroup { key, question: a.question.clone(), asked: vec![a], status: QuestionStatus::Open, learned: None, answered: 0, answer: None, source: None },
                ));
                &mut groups.last_mut().unwrap().1
            }
        };
        // Oldest first: the last answer seen is the latest.
        if let Some((text, source)) = answer {
            g.answered += 1;
            g.answer = Some(text);
            g.source = source;
        }
    }

    let mut out: Vec<QuestionGroup> = groups
        .into_iter()
        .map(|(gw, mut g)| {
            g.asked.reverse();
            g.learned = learned_words
                .iter()
                .map(|(lw, l)| (similarity(lw, &gw).max(similarity(lw, &words(&g.question))), l))
                .filter(|(sim, _)| *sim >= SAME_QUESTION)
                .max_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, l)| (*l).clone());
            g.status = if g.learned.is_some() {
                QuestionStatus::Answered
            } else if dismissed.contains(&g.key) {
                QuestionStatus::Dismissed
            } else {
                QuestionStatus::Open
            };
            g
        })
        .collect();
    // Most asked first, then most recent.
    out.sort_by(|a, b| b.asked.len().cmp(&a.asked.len()).then(b.asked[0].at.cmp(&a.asked[0].at)));
    out
}

pub fn overview(store: &Store, knowledge_dir: &Path) -> Overview {
    let now = crate::store::now_ms();
    let recordings = all_recordings(store);
    let qs = questions(store, knowledge_dir);
    let open: Vec<&QuestionGroup> = qs.iter().filter(|q| q.status == QuestionStatus::Open).collect();
    let mut open_by_recording: HashMap<&str, usize> = HashMap::new();
    for q in &open {
        let mut seen = HashSet::new();
        for a in &q.asked {
            if seen.insert(a.recording_id.as_str()) {
                *open_by_recording.entry(a.recording_id.as_str()).or_default() += 1;
            }
        }
    }

    let mut week = WeekStats::default();
    for (r, _) in recordings.iter().filter(|(r, _)| now.saturating_sub(r.started_at) <= WEEK_MS) {
        week.recordings += 1;
        week.minutes += r.ended_at.map(|e| e.saturating_sub(r.started_at) / 60_000).unwrap_or(0);
        for s in store.suggestions(&r.project_id, &r.id).iter().filter(|s| !s.on_demand) {
            week.questions += 1;
            if !s.not_in_kb {
                week.answered += 1;
            }
        }
    }

    Overview {
        recent: recordings
            .iter()
            .take(8)
            .map(|(r, name)| RecentRecording { open_questions: open_by_recording.get(r.id.as_str()).copied().unwrap_or(0), meta: r.clone(), project_name: name.clone() })
            .collect(),
        week,
        open_questions: open.len(),
        top_open: open.into_iter().take(5).cloned().collect(),
    }
}

/// Lines and suggestions containing every word of `query`, newest call first.
pub fn search(store: &Store, query: &str, limit: usize) -> Vec<SearchHit> {
    let terms: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).filter(|w| w.len() >= 2).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let matches = |text: &str| {
        let t = text.to_lowercase();
        terms.iter().all(|w| t.contains(w.as_str()))
    };
    let mut out = Vec::new();
    for (r, project_name) in all_recordings(store) {
        let hit = |kind: &'static str, at_ms: u64, text: String| SearchHit {
            project_id: r.project_id.clone(),
            project_name: project_name.clone(),
            recording_id: r.id.clone(),
            recording_title: r.title.clone(),
            started_at: r.started_at,
            kind,
            at_ms,
            text,
        };
        for s in store.suggestions(&r.project_id, &r.id) {
            if matches(&s.question) {
                out.push(hit("suggestion", 0, s.question.clone()));
            }
        }
        for l in store.transcript(&r.project_id, &r.id) {
            if matches(&l.text) {
                out.push(hit("transcript", l.start_ms, l.text));
            }
        }
        if out.len() >= limit {
            break;
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copilot::Suggestion;

    fn suggestion(id: u64, question: &str, not_in_kb: bool) -> Suggestion {
        Suggestion {
            id,
            question: question.into(),
            say: None,
            sensitive: false,
            bullets: vec![],
            source: None,
            source_verified: false,
            not_in_kb,
            done: true,
            latency_ms: 0,
            on_demand: false,
            check: None,
            code: None,
            code_removed: false,
            numbers_removed: false,
            unsourced_removed: false,
            feedback: None,
            shown_ms: None,
            quiet: false,
            changed: false,
            held: false,
            checked: None,
            approved: None,
        }
    }

    #[test]
    fn all_questions_include_answered_ones_but_not_the_reps_own() {
        let root = std::env::temp_dir().join("apartee-insights-all-test");
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::new(root.clone());
        let kdir = root.join("knowledge");
        let p = store.create_project("Acme").unwrap();
        let w = store.start_recording(&p.id, crate::store::Mode::Call, "en", Some("Demo")).unwrap();
        let mut answered = suggestion(0, "Does it integrate with Salesforce?", false);
        answered.say = Some("Yes, a native connector.".into());
        answered.source = Some("integrations.md".into());
        w.add_suggestion(&answered);
        w.add_suggestion(&suggestion(1, "Can you scan Bitbucket Server on-prem?", true));
        let mut own = suggestion(2, "What should I ask next?", false);
        own.on_demand = true;
        w.add_suggestion(&own);
        w.finish(None).unwrap();

        let all = all_questions(&store, &kdir);
        assert_eq!(all.len(), 2, "the rep's own ask is left out: {all:#?}");
        let sf = all.iter().find(|q| q.question.contains("Salesforce")).unwrap();
        assert_eq!((sf.answered, sf.answer.as_deref(), sf.source.as_deref()), (1, Some("Yes, a native connector."), Some("integrations.md")));
        let bb = all.iter().find(|q| q.question.contains("Bitbucket")).unwrap();
        assert_eq!((bb.answered, bb.answer.as_deref()), (0, None));
        // The unanswered list is unchanged: only the one not in the knowledge.
        assert_eq!(questions(&store, &kdir).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn similar_questions_merge_and_learned_answers_close_them() {
        let root = std::env::temp_dir().join("apartee-insights-test");
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::new(root.clone());
        let kdir = root.join("knowledge");
        let a = store.create_project("Norvant").unwrap();
        let b = store.create_project("Acme").unwrap();
        for (p, qs) in [
            (&a, vec![("Do you offer secure or hardened container images?", true), ("Does it integrate with Salesforce?", false)]),
            (&b, vec![("Do you offer secure, hardened, or minimalistic container images?", true), ("How do you deduplicate findings across projects?", true)]),
        ] {
            let w = store.start_recording(&p.id, crate::store::Mode::Call, "en", Some("Demo")).unwrap();
            for (i, (q, nk)) in qs.iter().enumerate() {
                w.add_suggestion(&suggestion(i as u64, q, *nk));
            }
            w.finish(None).unwrap();
            // "Latest wording" compares recording times: keep the two apart.
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let qs = questions(&store, &kdir);
        assert_eq!(qs.len(), 2, "the two hardened-images questions are one: {qs:#?}");
        assert_eq!(qs[0].asked.len(), 2);
        assert!(qs[0].question.contains("minimalistic"), "latest wording");
        assert!(qs.iter().all(|q| q.status == QuestionStatus::Open));

        Knowledge::new(&kdir).put_learned(None, "Do you offer hardened container images?", "No, we scan yours.", None, None).unwrap();
        let dedup_key = qs[1].key.clone();
        set_dismissed(&kdir, &dedup_key, true).unwrap();
        let qs = questions(&store, &kdir);
        assert_eq!(qs[0].status, QuestionStatus::Answered);
        assert_eq!(qs[1].status, QuestionStatus::Dismissed);

        let o = overview(&store, &kdir);
        assert_eq!(o.open_questions, 0);
        assert_eq!(o.week.recordings, 2);
        assert_eq!((o.week.questions, o.week.answered), (4, 1));
        assert_eq!(o.recent[0].project_name, "Acme");

        let hits = search(&store, "salesforce", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].project_name, "Norvant");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Prints the questions inbox for real data (APARTEE_DATA = the app's data folder).
#[cfg(test)]
#[test]
#[ignore]
fn print_real_questions() {
    let root = PathBuf::from(std::env::var("APARTEE_DATA").unwrap());
    let store = Store::new(root.clone());
    for q in questions(&store, &root.join("knowledge")) {
        eprintln!("{:?} x{} | {}", q.status, q.asked.len(), q.question);
        for a in q.asked.iter().skip(1) {
            eprintln!("      also: {}", a.question);
        }
    }
    let o = overview(&store, &root.join("knowledge"));
    eprintln!("week: {:?}, open {}", o.week, o.open_questions);
}
