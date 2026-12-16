//! Demo checklist: the steps to cover and discovery questions to ask in a call.
//!
//! A project holds the checklist template. Each recording takes a copy and
//! tracks which items were covered, ticked by the copilot or by hand. A manual
//! tick or untick always wins: the copilot never changes an item you touched.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// Something to show or explain in the demo.
    #[default]
    Step,
    /// A discovery question to ask the client.
    Question,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub kind: ItemKind,
    #[serde(default)]
    pub required: bool,
    /// "What counts as an answer" (build plan, card 4.3): optional, sent with
    /// the item so the copilot ticks it only when this is met.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TickBy {
    Ai,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemState {
    #[serde(flatten)]
    pub item: ChecklistItem,
    pub done: bool,
    /// Who last set it. `Manual` locks the item against copilot changes.
    pub by: Option<TickBy>,
    /// Position in the call (ms) when it was ticked.
    pub at_ms: Option<u64>,
    /// Started but not fully covered (a question asked, not yet answered), card 4.3.
    #[serde(default)]
    pub partly: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Summary {
    pub total: u32,
    pub done: u32,
    pub required_missed: u32,
    /// Partly covered, not done (card 4.3).
    #[serde(default)]
    pub partly: u32,
}

const MAX_ITEMS: usize = 40;
const MAX_TEXT: usize = 200;

/// Clean up a checklist from the editor: trimmed, no empty items, unique ids.
pub fn validate(items: Vec<ChecklistItem>) -> Result<Vec<ChecklistItem>> {
    let mut out: Vec<ChecklistItem> = Vec::new();
    for mut it in items {
        it.text = it.text.trim().chars().take(MAX_TEXT).collect();
        it.answer = it.answer.map(|a| a.trim().chars().take(MAX_TEXT).collect::<String>()).filter(|a| !a.is_empty());
        if it.text.is_empty() {
            continue;
        }
        if it.id.is_empty() || !it.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || out.iter().any(|o| o.id == it.id) {
            it.id = crate::store::new_id();
        }
        out.push(it);
    }
    if out.len() > MAX_ITEMS {
        bail!("a checklist can have at most {MAX_ITEMS} items");
    }
    Ok(out)
}

/// The checklist of a recording in progress (or saved).
#[derive(Debug, Default)]
pub struct LiveChecklist {
    pub items: Vec<ItemState>,
    pub(crate) path: Option<PathBuf>,
}

impl LiveChecklist {
    pub fn new(template: &[ChecklistItem], path: Option<PathBuf>) -> Self {
        let items = template
            .iter()
            .map(|item| ItemState { item: item.clone(), done: false, by: None, at_ms: None, partly: false })
            .collect();
        let c = Self { items, path };
        c.save();
        c
    }

    /// Items the copilot may still tick, with their 1-based number in the list.
    pub fn open_for_ai(&self) -> Vec<(usize, &ChecklistItem)> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.done && s.by != Some(TickBy::Manual))
            .map(|(i, s)| (i + 1, &s.item))
            .collect()
    }

    /// Tick the items the copilot reported covered (1-based numbers).
    /// Unknown numbers and items you set by hand are ignored. Returns true if anything changed.
    pub fn apply_ai(&mut self, numbers: &[usize], at_ms: u64) -> bool {
        let mut changed = false;
        for &n in numbers {
            if let Some(s) = n.checked_sub(1).and_then(|i| self.items.get_mut(i)) {
                if !s.done && s.by != Some(TickBy::Manual) {
                    s.done = true;
                    s.partly = false;
                    s.by = Some(TickBy::Ai);
                    s.at_ms = Some(at_ms);
                    changed = true;
                }
            }
        }
        if changed {
            self.save();
        }
        changed
    }

    /// Mark items the copilot reported partly covered (card 4.3): only items
    /// still open and not set by hand. Returns true if anything changed.
    pub fn apply_partly(&mut self, numbers: &[usize]) -> bool {
        let mut changed = false;
        for &n in numbers {
            if let Some(s) = n.checked_sub(1).and_then(|i| self.items.get_mut(i)) {
                if !s.done && !s.partly && s.by != Some(TickBy::Manual) {
                    s.partly = true;
                    changed = true;
                }
            }
        }
        if changed {
            self.save();
        }
        changed
    }

    /// Tick or untick by hand. Returns false if the id is unknown.
    pub fn set_manual(&mut self, id: &str, done: bool, at_ms: u64) -> bool {
        let Some(s) = self.items.iter_mut().find(|s| s.item.id == id) else { return false };
        s.done = done;
        s.partly = false;
        s.by = Some(TickBy::Manual);
        s.at_ms = done.then_some(at_ms);
        self.save();
        true
    }

    pub fn summary(&self) -> Summary {
        Summary {
            total: self.items.len() as u32,
            done: self.items.iter().filter(|s| s.done).count() as u32,
            required_missed: self.items.iter().filter(|s| s.item.required && !s.done).count() as u32,
            partly: self.items.iter().filter(|s| s.partly && !s.done).count() as u32,
        }
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            match serde_json::to_vec_pretty(&self.items) {
                Ok(bytes) => {
                    if crate::vault::write(p, bytes).is_err() {
                        log::error!("saving checklist to {} failed", p.display());
                    }
                }
                Err(e) => log::error!("serialising checklist failed: {e}"),
            }
        }
    }
}

/// Load a recording's saved checklist state.
pub fn load_state(path: &Path) -> Vec<ItemState> {
    crate::vault::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// A starting point for a new project, editable.
pub fn starter() -> Vec<ChecklistItem> {
    let item = |text: &str, kind: ItemKind, required: bool| ChecklistItem { id: crate::store::new_id(), text: text.into(), kind, required, answer: None };
    vec![
        item("What problem are you trying to solve, and why now?", ItemKind::Question, true),
        item("Which tools do you use today for this?", ItemKind::Question, false),
        item("Who else is involved in the decision?", ItemKind::Question, true),
        item("Show the main workflow end to end", ItemKind::Step, true),
        item("Show the integration with their main tool", ItemKind::Step, false),
        item("Cover security and compliance", ItemKind::Step, false),
        item("Present pricing", ItemKind::Step, false),
        item("Agree on next steps and a date", ItemKind::Step, true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<ChecklistItem> {
        vec![
            ChecklistItem { id: "a".into(), text: "Show routing".into(), kind: ItemKind::Step, required: true, answer: None },
            ChecklistItem { id: "b".into(), text: "Ask about volume".into(), kind: ItemKind::Question, required: false, answer: None },
            ChecklistItem { id: "c".into(), text: "Next steps".into(), kind: ItemKind::Step, required: true, answer: None },
        ]
    }

    #[test]
    fn ai_ticks_by_number_and_manual_wins() {
        let mut c = LiveChecklist::new(&items(), None);
        assert_eq!(c.open_for_ai().iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!(c.apply_ai(&[2, 9], 5_000)); // 9 is unknown: ignored
        assert!(c.items[1].done && c.items[1].by == Some(TickBy::Ai));
        assert!(!c.apply_ai(&[2], 6_000), "already done");

        // You untick an AI tick: the copilot must not tick it again.
        assert!(c.set_manual("b", false, 7_000));
        assert!(!c.apply_ai(&[2], 8_000));
        assert!(!c.items[1].done);
        assert_eq!(c.open_for_ai().iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![1, 3]);
        assert!(!c.set_manual("zzz", true, 0));
    }

    #[test]
    fn summary_counts_missed_required_items() {
        let mut c = LiveChecklist::new(&items(), None);
        c.apply_ai(&[1], 1_000);
        assert_eq!(c.summary(), Summary { total: 3, done: 1, required_missed: 1, partly: 0 });
        // Partly covered (card 4.3): open items only, not set by hand; a tick clears it.
        assert!(c.apply_partly(&[3, 99]));
        assert!(!c.apply_partly(&[3]));
        assert_eq!(c.summary().partly, 1);
        assert!(c.apply_ai(&[3], 9));
        assert!(!c.items[2].partly);
    }

    #[test]
    fn validate_trims_drops_empty_and_fixes_ids() {
        let v = validate(vec![
            ChecklistItem { id: "x".into(), text: "  Demo  ".into(), kind: ItemKind::Step, required: false, answer: None },
            ChecklistItem { id: "x".into(), text: "Dup id".into(), kind: ItemKind::Step, required: false, answer: None },
            ChecklistItem { id: "".into(), text: "   ".into(), kind: ItemKind::Step, required: false, answer: None },
        ])
        .unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].text, "Demo");
        assert_ne!(v[0].id, v[1].id);
        assert!(validate((0..41).map(|i| ChecklistItem { id: format!("i{i}"), text: "t".into(), kind: ItemKind::Step, required: false, answer: None }).collect()).is_err());
    }

    #[test]
    fn state_is_saved_and_reloaded() {
        let p = std::env::temp_dir().join("apartee-checklist-test.json");
        let mut c = LiveChecklist::new(&items(), Some(p.clone()));
        c.apply_ai(&[3], 42_000);
        let loaded = load_state(&p);
        assert_eq!(loaded.len(), 3);
        assert!(loaded[2].done && loaded[2].at_ms == Some(42_000));
        let _ = std::fs::remove_file(p);
    }
}

// ---------------------------------------------------------------- written from the knowledge (card 10.3)

/// What to look for in the knowledge for each kind of call.
fn draft_query(kind: &str) -> &'static str {
    match kind {
        "discovery" => "customers problems use cases who it is for pains goals pricing decision",
        "technical" => "architecture security integrations deployment api data sso compliance requirements",
        _ => "product features workflow demo integrations differentiators customers pricing",
    }
}

pub fn draft_kind_name(kind: &str) -> &'static str {
    match kind {
        "discovery" => "a discovery call (finding out needs, budget, who decides)",
        "technical" => "a technical deep-dive (architecture, integrations, security review)",
        _ => "a product demo",
    }
}

/// The request: the kind of call, the knowledge excerpts, the prospect brief if any.
pub fn draft_message(kind: &str, knowledge: Option<&str>, prospect: Option<&str>, language: &str) -> String {
    let mut s = format!("Kind of call: {}\n\n", draft_kind_name(kind));
    if let Some(k) = knowledge.filter(|k| !k.trim().is_empty()) {
        let kb = crate::copilot::kb::KnowledgeBase::new(k);
        let q = draft_query(kind);
        // A small knowledge base goes whole; a large one as the sections matching the kind of call.
        let ex = kb.excerpts(&crate::copilot::kb::Query { latest: q, now_showing: None, recent: &[], also: None }, 14_000).unwrap_or_else(|| k.chars().take(14_000).collect());
        if !ex.trim().is_empty() {
            s.push_str("<knowledge_base_excerpts>\n");
            s.push_str(ex.trim());
            s.push_str("\n</knowledge_base_excerpts>\n\n");
        }
    }
    if let Some(p) = prospect.filter(|p| !p.trim().is_empty()) {
        s.push_str("<prospect_brief>\n");
        s.push_str(p.trim());
        s.push_str("\n</prospect_brief>\n\n");
    }
    s.push_str(&format!("Write in: {}", crate::copilot::prompt::language_name(language)));
    s
}

/// "- [question] [required] text | counts when: …" lines into items (at most 12).
pub fn parse_draft(reply: &str) -> Vec<ChecklistItem> {
    let mut out = Vec::new();
    for line in reply.lines() {
        let Some(rest) = line.trim().strip_prefix("- ").or_else(|| line.trim().strip_prefix("* ")) else { continue };
        let (mut text, answer) = match rest.split_once("| counts when:").or_else(|| rest.split_once("|counts when:")) {
            Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string()).filter(|b| !b.is_empty())),
            None => (rest.trim().to_string(), None),
        };
        let mut kind = ItemKind::Step;
        let mut required = false;
        loop {
            let lower = text.to_lowercase();
            if lower.starts_with("[question]") {
                kind = ItemKind::Question;
                text = text[10..].trim().to_string();
            } else if lower.starts_with("[step]") {
                text = text[6..].trim().to_string();
            } else if lower.starts_with("[required]") {
                required = true;
                text = text[10..].trim().to_string();
            } else {
                break;
            }
        }
        if text.is_empty() {
            continue;
        }
        out.push(ChecklistItem { id: crate::store::new_id(), text, kind, required, answer });
        if out.len() == 12 {
            break;
        }
    }
    validate(out).unwrap_or_default()
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    #[test]
    fn reads_the_written_checklist() {
        let reply = "Here you go:\n- [question] [required] What problem are they solving? | counts when: they name a problem\n- [step] Show SSO with Okta | counts when: SSO is shown working\n- [Step] [Required] Agree next steps\n-\n";
        let items = parse_draft(reply);
        assert_eq!(items.len(), 3);
        assert_eq!((items[0].kind, items[0].required), (ItemKind::Question, true));
        assert_eq!(items[0].text, "What problem are they solving?");
        assert_eq!(items[0].answer.as_deref(), Some("they name a problem"));
        assert_eq!((items[1].kind, items[1].required, items[1].text.as_str()), (ItemKind::Step, false, "Show SSO with Okta"));
        assert_eq!((items[2].required, items[2].answer.as_deref()), (true, None));
    }

    #[test]
    fn the_request_carries_the_knowledge_and_the_kind_of_call() {
        let kb = "# Security\n## Single sign-on\nSAML with Okta and Entra ID.\n# Pricing\nPer seat.";
        let m = draft_message("technical", Some(kb), None, "fr");
        assert!(m.contains("technical deep-dive") && m.contains("Okta") && m.ends_with("Write in: French"));
    }
}
