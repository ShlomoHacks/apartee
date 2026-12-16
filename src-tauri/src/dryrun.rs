//! The onboarding's dry run (product plan item 4, "a first correct answer within 7 days"):
//! up to three questions answered from the knowledge by the answer path a call uses, with
//! no audio. The questions come first from the saved answers (questions asked on calls),
//! then from the knowledge's headings.



use serde::Serialize;
use tauri::State;

use crate::{ask, knowledge, AppState};

/// How many questions the dry run answers.
pub const COUNT: usize = 3;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DryQuestion {
    /// The question as asked (`saved`), or the heading to ask about (`heading`): the
    /// interface words it ("What about <heading>?") in the rep's language.
    pub text: String,
    /// "saved" or "heading".
    pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct DryRun {
    pub questions: Vec<DryQuestion>,
    /// There are knowledge files or saved answers on this Mac.
    pub knowledge: bool,
    /// Answers can be asked for: an AI is chosen.
    pub ai: bool,
}

/// Headings that name a part of a document, not something a prospect asks about.
const GENERIC: &[&str] = &[
    "overview", "introduction", "intro", "summary", "contents", "table of contents", "toc", "faq", "faqs", "appendix", "notes", "references", "glossary", "about",
    "about this document", "background", "conclusion", "next steps", "contact", "contacts", "changelog", "index", "resources", "links", "sommaire", "résumé",
    "introducción", "resumen", "índice",
];

fn usable_heading(h: &str) -> bool {
    let h = h.trim().trim_end_matches(':').trim();
    let words = h.split_whitespace().count();
    let n = crate::copilot::prompt::norm(h);
    (1..=10).contains(&words) && h.chars().count() <= 80 && n.chars().any(|c| c.is_alphabetic()) && !GENERIC.contains(&n.as_str())
}

/// Up to `count` questions: the saved answers' questions first (newest first), then one
/// heading per file in turn (so three questions don't all come from one file). No repeats.
/// Pure, for tests: `saved` is (question, saved at), `files` each file's headings in order.
pub fn pick(saved: &[(String, u64)], files: &[Vec<String>], count: usize) -> Vec<DryQuestion> {
    let mut out: Vec<DryQuestion> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |text: &str, kind: &'static str, out: &mut Vec<DryQuestion>| {
        let text = text.trim().trim_end_matches(':').trim();
        let key = crate::copilot::prompt::norm(text);
        if key.is_empty() || seen.contains(&key) || out.len() >= count {
            return;
        }
        seen.push(key);
        out.push(DryQuestion { text: text.to_string(), kind });
    };
    let mut saved: Vec<&(String, u64)> = saved.iter().collect();
    saved.sort_by(|a, b| b.1.cmp(&a.1));
    for (q, _) in saved {
        take(q, "saved", &mut out);
    }
    let lists: Vec<Vec<&String>> = files.iter().map(|f| f.iter().filter(|h| usable_heading(h)).collect()).collect();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for list in &lists {
            if let Some(h) = list.get(i) {
                take(h, "heading", &mut out);
            }
        }
    }
    out
}

/// A file's own headings, outside code blocks, in order.
fn file_headings(text: &str) -> Vec<String> {
    let mut in_code = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if !in_code && t.starts_with('#') {
            let h = t.trim_start_matches('#');
            if h.starts_with(' ') && !h.trim().is_empty() {
                out.push(h.trim().to_string());
            }
        }
    }
    out
}

#[tauri::command(async)]
pub fn dry_run_questions(state: State<'_, AppState>) -> DryRun {
    let k = knowledge::Knowledge::new(&state.knowledge_dir());
    let learned = k.learned();
    let saved: Vec<(String, u64)> = learned.iter().map(|l| (l.question.clone(), l.created_at)).collect();
    let files: Vec<Vec<String>> = k.files_with_text().iter().map(|(_, text)| file_headings(text)).collect();
    let has_files = !files.is_empty();
    let ai = crate::current_provider(&state).is_some();
    DryRun { questions: pick(&saved, &files, COUNT), knowledge: has_files || !learned.is_empty(), ai }
}

/// One dry-run question answered from the knowledge only, as on a call (no call lines).
#[tauri::command]
pub async fn dry_run_answer(state: State<'_, AppState>, question: String) -> Result<ask::AskAnswer, String> {
    let provider = crate::current_provider(&state).ok_or(crate::no_provider())?;
    let language = crate::shortcut::load_prefs(&state.data_dir).ui_language;
    let knowledge = knowledge::Knowledge::new(&state.knowledge_dir()).combined();
    let style = crate::style::load(&state.data_dir).block();
    let saved = knowledge::Knowledge::new(&state.knowledge_dir()).saved_answers();
    let a = ask::ask_knowledge(&provider, knowledge.as_deref(), &saved, &question, &language, style.as_deref()).await.map_err(|e| format!("{e:#}"))?;
    Ok(a)
}

/// 👍 / 👎 on a dry-run answer: nothing is kept (it was a usage count).
#[tauri::command(async)]
pub fn dry_run_rate(rating: String) -> Result<(), String> {
    if rating != "up" && rating != "down" {
        return Err("unknown rating".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn saved_answers_come_first_newest_first() {
        let saved = vec![("Do you support SSO?".to_string(), 10), ("Where is data hosted?".to_string(), 20)];
        let files = vec![s(&["Pricing", "Integrations"])];
        let q = pick(&saved, &files, 3);
        assert_eq!(q[0], DryQuestion { text: "Where is data hosted?".into(), kind: "saved" });
        assert_eq!(q[1], DryQuestion { text: "Do you support SSO?".into(), kind: "saved" });
        assert_eq!(q[2], DryQuestion { text: "Pricing".into(), kind: "heading" });
        assert_eq!(q.len(), 3);
    }

    #[test]
    fn headings_when_no_saved_answers_one_file_at_a_time() {
        let files = vec![s(&["Overview", "Single sign-on", "Data retention"]), s(&["Introduction", "Pricing tiers:"]), s(&["SOC 2"])];
        let q = pick(&[], &files, 3);
        let texts: Vec<&str> = q.iter().map(|d| d.text.as_str()).collect();
        // Generic headings are skipped; the first usable heading of each file in turn.
        assert_eq!(texts, ["Single sign-on", "Pricing tiers", "SOC 2"]);
        assert!(q.iter().all(|d| d.kind == "heading"));
    }

    #[test]
    fn no_repeats_and_nothing_without_knowledge() {
        let saved = vec![("Pricing?".to_string(), 1)];
        let files = vec![s(&["Pricing", "pricing", "A heading that is far too long to be a question anyone would ask about on a call"])];
        let q = pick(&saved, &files, 3);
        assert_eq!(q.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["Pricing?"]);
        assert!(pick(&[], &[], 3).is_empty());
    }

    #[test]
    fn headings_outside_code_blocks() {
        let text = "# Security\n\nText\n```\n# not a heading\n```\n## Single sign-on\n#hashtag";
        assert_eq!(file_headings(text), ["Security", "Single sign-on"]);
    }
}
