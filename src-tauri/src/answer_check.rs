//! The check after the call (answer accuracy audit, step 4): every answer card the
//! copilot showed is read again against the knowledge, with thinking on and no hurry,
//! to catch what the documents don't back. A card that fails goes to whoever keeps the
//! knowledge; accuracy no longer waits for someone to rate.
//!
//! The evidence is searched afresh for each card, with the question and the card's own
//! words (the live search only had the conversation), so a claim's section is found even
//! when the live request never saw it.

use crate::copilot::kb::{KnowledgeBase, Query};
use crate::copilot::Suggestion;

/// What one request's evidence may weigh (about 4K tokens).
pub const EVIDENCE_CHARS: usize = 16_000;
/// Room for the verdict; thinking counts towards the request's `max_tokens` .
pub const MAX_TOKENS: u32 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    /// Every fact on the card is written in the knowledge (or it rightly said the knowledge has none).
    Backed,
    /// Nothing contradicts it, but a fact on it wasn't found in the knowledge.
    Partly,
    /// The knowledge says the contrary, or the card answers another question.
    Wrong,
    /// The card said "Not in your knowledge" and the knowledge answers the question.
    Missed,
}

/// The verdict on one card.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Check {
    pub grade: Grade,
    /// The statements of the card the knowledge doesn't back, as quoted by the checker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_backed: Vec<String>,
    /// For a wrong or missed card: what the knowledge says instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// For a wrong or missed card: the heading of the section that says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// The card as the checker reads it.
pub fn card_text(s: &Suggestion) -> String {
    if s.not_in_kb {
        return "NOT IN KNOWLEDGE".into();
    }
    let mut out = String::new();
    // A saved answer shown word for word is what the rep read.
    match s.approved.as_ref().and_then(|a| a.text.as_deref()) {
        Some(exact) => out.push_str(&format!("SAY: {exact}\n")),
        None => {
            if let Some(say) = s.say.as_deref().filter(|t| !t.trim().is_empty()) {
                out.push_str(&format!("SAY: {say}\n"));
            }
            for b in &s.bullets {
                out.push_str(&format!("- {b}\n"));
            }
        }
    }
    if let Some(code) = &s.code {
        out.push_str(&format!("CODE:\n{code}\n"));
    }
    if let Some(c) = &s.check {
        out.push_str(&format!("CHECK (the card's own caution): {c}\n"));
    }
    out
}

/// The sections that best match the question and what the card states, as evidence.
pub fn evidence(kb: &KnowledgeBase, s: &Suggestion, embedder: Option<&crate::semantic::Embedder>) -> String {
    if let Some(whole) = kb.whole_text() {
        return whole.to_string();
    }
    let said = card_text(s);
    let both = format!("{}\n{said}", s.question);
    let query_vec = embedder.filter(|_| kb.has_vectors()).and_then(|e| e.embed_query(&both).ok());
    // The question weighs most; the card's own lines bring the sections of what it states.
    let lines: Vec<&str> = said.lines().collect();
    let q = Query { latest: &s.question, now_showing: None, recent: &lines, also: None };
    kb.excerpts_with(&q, EVIDENCE_CHARS, query_vec.as_deref()).unwrap_or_default()
}

/// The request's user message.
pub fn message(s: &Suggestion, evidence: &str) -> String {
    format!("Question: {}\n\nCard:\n{}\n<sections>\n{}\n</sections>", s.question.trim(), card_text(s), evidence.trim())
}

/// The checker's reply, read (pure). None when it carries no grade.
pub fn parse(reply: &str) -> Option<Check> {
    let mut grade = None;
    let mut not_backed = Vec::new();
    let mut says = None;
    let mut section = None;
    let mut in_list = false;
    for raw in reply.lines() {
        let line = raw.trim();
        if let Some(g) = line.strip_prefix("GRADE:") {
            grade = match g.trim().trim_matches(|c: char| !c.is_ascii_alphabetic()).to_ascii_uppercase().as_str() {
                "BACKED" => Some(Grade::Backed),
                "PARTLY" => Some(Grade::Partly),
                "WRONG" => Some(Grade::Wrong),
                "MISSED" => Some(Grade::Missed),
                _ => None,
            };
            in_list = false;
        } else if let Some(rest) = line.strip_prefix("NOT_BACKED:") {
            in_list = true;
            let rest = rest.trim().trim_start_matches("- ").trim();
            if !rest.is_empty() && !rest.eq_ignore_ascii_case("none") {
                not_backed.push(clean(rest));
            }
        } else if let Some(v) = line.strip_prefix("SAYS:") {
            says = Some(v.trim().to_string()).filter(|v| !v.is_empty());
            in_list = false;
        } else if let Some(v) = line.strip_prefix("SECTION:") {
            section = Some(v.trim().trim_start_matches('#').trim().to_string()).filter(|v| !v.is_empty());
            in_list = false;
        } else if in_list {
            if let Some(item) = line.strip_prefix("- ") {
                not_backed.push(clean(item));
            }
        }
    }
    let grade = grade?;
    // A backed card has nothing to list; a verdict's detail only goes with a failing grade.
    let failing = matches!(grade, Grade::Wrong | Grade::Missed);
    Some(Check {
        grade,
        not_backed: if grade == Grade::Backed { Vec::new() } else { not_backed.into_iter().filter(|s| !s.is_empty()).take(5).collect() },
        says: says.filter(|_| failing),
        section: section.filter(|_| failing),
    })
}

fn clean(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '“' || c == '”').trim().chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verdict_is_read() {
        let c = parse("GRADE: WRONG\nNOT_BACKED:\n- \"Nothing appears on the shared screen\"\n- The reminder is optional\nSAYS: The copilot is hidden from screen sharing by default; a setting can show it.\nSECTION: ## Can the prospect see the copilot?\n").unwrap();
        assert_eq!(c.grade, Grade::Wrong);
        assert_eq!(c.not_backed, vec!["Nothing appears on the shared screen", "The reminder is optional"]);
        assert_eq!(c.says.as_deref(), Some("The copilot is hidden from screen sharing by default; a setting can show it."));
        assert_eq!(c.section.as_deref(), Some("Can the prospect see the copilot?"));

        let c = parse("GRADE: BACKED\nNOT_BACKED: none\nSAYS: n/a").unwrap();
        assert_eq!(c, Check { grade: Grade::Backed, not_backed: vec![], says: None, section: None });
        assert_eq!(parse("GRADE: PARTLY\nNOT_BACKED: - \"SCIM on every plan\"").unwrap().not_backed, vec!["SCIM on every plan"]);
        assert_eq!(parse("GRADE: missed.\nSAYS: Notion isn't connected today.").unwrap().grade, Grade::Missed);
        assert!(parse("I think the card is fine.").is_none());
    }

    #[test]
    fn the_card_is_read_as_the_rep_saw_it() {
        let mut s = Suggestion { question: "SSO?".into(), say: Some("Yes, SAML.".into()), bullets: vec!["Okta".into()], check: Some("SCIM".into()), ..Default::default() };
        assert_eq!(card_text(&s), "SAY: Yes, SAML.\n- Okta\nCHECK (the card's own caution): SCIM\n");
        s.approved = Some(crate::copilot::Approved { text: Some("Not yet.".into()), at: 1 });
        assert_eq!(card_text(&s), "SAY: Not yet.\nCHECK (the card's own caution): SCIM\n", "a saved answer shown word for word is what was read");
        s.not_in_kb = true;
        assert_eq!(card_text(&s), "NOT IN KNOWLEDGE");
    }
}
