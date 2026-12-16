//! Answers the rep already knows (user feedback, 12 November 2026): instead of a full
//! answer card, the copilot shows a one-line chip ("You know this · Show") for questions
//! the rep has mastered. Kept on this Mac only, per person.
//!
//! A question becomes quiet in three ways:
//! - the rep presses "I know this" on its card;
//! - the rep accepts a proposal after answering it well on 3 calls;
//! - "Quiet answers for what I know" is on (off by default): mastered ones go quiet by themselves.
//!
//! "Answered well" comes from the recap (ANSWER_CHECKS: what the rep said matches the
//! documented answer), and only counts when the rep started answering before the card
//! appeared, or within 1.5 s of it: too soon to have read it.
//!
//! Safeguards: pricing, security and compliance, roadmap and legal questions are never quiet;
//! learned mastery lapses after 60 days without a good answer; one wrong or partial answer
//! brings the full card back; and a card whose documented answer changed since the rep
//! mastered it is shown in full, marked as changed.

use crate::insights::{similarity, words};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "mastery.json";
const DAY: u64 = 86_400_000;
/// Calls with a good answer before a question counts as mastered.
pub const CALLS_NEEDED: usize = 3;
/// Learned mastery lapses after this long without a good answer.
const EXPIRES_MS: u64 = 60 * DAY;
/// A declined proposal comes back after this long.
const PROPOSE_AGAIN_MS: u64 = 30 * DAY;
/// Topics with nothing to keep are dropped after this long.
const PRUNE_MS: u64 = 90 * DAY;
/// Word overlap for "the same question" and "the same answer".
const SAME_QUESTION: f64 = 0.5;
const SAME_ANSWER: f64 = 0.45;
/// Started answering at most this long after the card appeared: too soon to have read it.
pub const READ_MARGIN_MS: u64 = 1_500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Topic {
    pub id: String,
    pub question: String,
    /// Other wordings of the same question, matched before.
    #[serde(default)]
    pub variants: Vec<String>,
    /// The documented answer when it was last confirmed (to see if it changed since).
    #[serde(default)]
    pub answer: String,
    /// "I know this", pressed by the rep.
    #[serde(default)]
    pub known: bool,
    /// Shown as a chip (known, or a proposal the rep accepted).
    #[serde(default)]
    pub quiet: bool,
    /// Calls where the rep answered it well before the card, since the last miss.
    #[serde(default)]
    pub calls: Vec<Hit>,
    #[serde(default)]
    pub declined_at: Option<u64>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hit {
    pub recording_id: String,
    pub at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Mastery {
    /// "Quiet answers for what I know": mastered questions go quiet without asking.
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub topics: Vec<Topic>,
}

/// What the recap says of the rep's own answer to a question the copilot answered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Correct,
    Partly,
    Wrong,
    NotAnswered,
}

impl Verdict {
    pub fn parse(s: &str) -> Option<Verdict> {
        let s = s.trim().trim_end_matches('.').to_lowercase();
        Some(match s.as_str() {
            "correct" | "right" | "yes" => Verdict::Correct,
            "partly" | "partial" | "partially" => Verdict::Partly,
            "wrong" | "incorrect" => Verdict::Wrong,
            "not answered" | "none" | "no answer" => Verdict::NotAnswered,
            _ => return None,
        })
    }
}

/// Questions whose answer must always be shown: prices, security and compliance, the roadmap,
/// contracts and legal terms, where yesterday's answer may be wrong today.
pub fn sensitive(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "price", "pricing", "cost", "discount", "quote", "invoice", "contract", "licen", "renewal", "security", "secure", "soc 2", "soc2", "iso 27001", "iso27001",
        "gdpr", "rgpd", "hipaa", "pci", "compliance", "complian", "encrypt", "penetration", "pentest", "vulnerab", "roadmap", "when will", "legal",
        "liability", "indemn", "sla", "uptime", "data residency", "dpa", "prix", "tarif", "coût", "remise", "sécurité", "conformité", "chiffr", "feuille de route",
        "juridique", "precio", "coste", "descuento", "seguridad", "cumplimiento", "cifrad", "hoja de ruta",
    ];
    let t = text.to_lowercase();
    // At the start of a word ("licen" → licence, licensing); short ones as whole words ("sla", not "Slack").
    WORDS.iter().any(|w| {
        t.match_indices(w).any(|(i, _)| {
            let before_ok = t[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let after_ok = w.chars().count() > 3 || t[i + w.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            before_ok && after_ok
        })
    })
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Mastery {
    crate::vault::read(&path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(dir: &Path, m: &Mastery) -> Result<()> {
    crate::vault::write(&path(dir), serde_json::to_vec_pretty(m)?)?;
    Ok(())
}

fn new_id() -> String {
    format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0))
}

impl Topic {
    fn likeness(&self, question: &str) -> f64 {
        let q = words(question);
        std::iter::once(&self.question).chain(self.variants.iter()).map(|v| similarity(&q, &words(v))).fold(0.0, f64::max)
    }

    pub fn mastered(&self) -> bool {
        self.calls.len() >= CALLS_NEEDED
    }

    /// Learned mastery lapses; "I know this" doesn't.
    fn lapsed(&self, now: u64) -> bool {
        !self.known && self.calls.last().is_none_or(|h| now.saturating_sub(h.at) > EXPIRES_MS)
    }

    fn add_variant(&mut self, question: &str) {
        let q = question.trim();
        if q.is_empty() || q.eq_ignore_ascii_case(&self.question) || self.variants.iter().any(|v| v.eq_ignore_ascii_case(q)) {
            return;
        }
        self.variants.push(q.to_string());
        if self.variants.len() > 8 {
            self.variants.remove(0);
        }
    }
}

impl Mastery {
    fn find(&self, question: &str) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (i, t) in self.topics.iter().enumerate() {
            let s = t.likeness(question);
            if s >= SAME_QUESTION && best.is_none_or(|(_, b)| s > b) {
                best = Some((i, s));
            }
        }
        best.map(|(i, _)| i)
    }

    fn find_or_add(&mut self, question: &str, now: u64) -> usize {
        match self.find(question) {
            Some(i) => {
                self.topics[i].add_variant(question);
                i
            }
            None => {
                self.topics.push(Topic { id: new_id(), question: question.trim().to_string(), updated_at: now, ..Default::default() });
                self.topics.len() - 1
            }
        }
    }

    /// The topic this question is quiet for, if any (shown as a chip).
    pub fn quiet_for(&self, question: &str, now: u64) -> Option<String> {
        if question.trim().is_empty() || sensitive(question) {
            return None;
        }
        let t = &self.topics[self.find(question)?];
        let on = t.known || t.quiet || (self.auto && t.mastered());
        (on && !t.lapsed(now)).then(|| t.id.clone())
    }

    /// The documented answer now differs from the one the rep mastered.
    pub fn changed(&self, topic_id: &str, answer: &str) -> bool {
        let Some(t) = self.topics.iter().find(|t| t.id == topic_id) else { return false };
        !t.answer.trim().is_empty() && !answer.trim().is_empty() && similarity(&words(&t.answer), &words(answer)) < SAME_ANSWER
    }

    /// "I know this" on a card.
    pub fn mark_known(&mut self, question: &str, answer: &str, now: u64) -> Option<String> {
        if question.trim().is_empty() || sensitive(question) || sensitive(answer) {
            return None;
        }
        let i = self.find_or_add(question, now);
        let t = &mut self.topics[i];
        t.known = true;
        t.quiet = true;
        if !answer.trim().is_empty() {
            t.answer = answer.trim().to_string();
        }
        t.updated_at = now;
        Some(t.id.clone())
    }

    /// "Show again": full cards for it, and no proposal for a while.
    pub fn forget(&mut self, id: &str, now: u64) {
        if let Some(t) = self.topics.iter_mut().find(|t| t.id == id) {
            t.known = false;
            t.quiet = false;
            t.calls.clear();
            t.declined_at = Some(now);
            t.updated_at = now;
        }
    }

    pub fn accept(&mut self, id: &str, now: u64) {
        if let Some(t) = self.topics.iter_mut().find(|t| t.id == id) {
            t.quiet = true;
            t.updated_at = now;
        }
    }

    pub fn decline(&mut self, id: &str, now: u64) {
        if let Some(t) = self.topics.iter_mut().find(|t| t.id == id) {
            t.declined_at = Some(now);
            t.updated_at = now;
        }
    }

    /// What one call showed about one question the copilot answered. A good answer counts only
    /// when given before the card (`before_card`); a wrong or partial one brings the card back.
    pub fn record(&mut self, question: &str, answer: &str, verdict: Verdict, before_card: bool, recording_id: &str, now: u64) {
        if question.trim().is_empty() || sensitive(question) {
            return;
        }
        match verdict {
            Verdict::Correct if before_card => {
                let i = self.find_or_add(question, now);
                let t = &mut self.topics[i];
                if !t.calls.iter().any(|h| h.recording_id == recording_id) {
                    t.calls.push(Hit { recording_id: recording_id.to_string(), at: now });
                }
                if !answer.trim().is_empty() {
                    t.answer = answer.trim().to_string();
                }
                t.updated_at = now;
            }
            Verdict::Partly | Verdict::Wrong => {
                if let Some(i) = self.find(question) {
                    let t = &mut self.topics[i];
                    t.calls.clear();
                    t.known = false;
                    t.quiet = false;
                    t.updated_at = now;
                }
            }
            _ => {}
        }
    }

    /// Mastered questions to offer as chips (when "Quiet answers for what I know" is off).
    pub fn proposals(&self, now: u64) -> Vec<&Topic> {
        if self.auto {
            return vec![];
        }
        self.topics
            .iter()
            .filter(|t| t.mastered() && !t.quiet && !t.known && !t.lapsed(now) && !sensitive(&t.question))
            .filter(|t| t.declined_at.is_none_or(|d| now.saturating_sub(d) > PROPOSE_AGAIN_MS))
            .collect()
    }

    /// What Settings lists: questions shown as chips now.
    pub fn quiet_topics(&self, now: u64) -> Vec<&Topic> {
        self.topics.iter().filter(|t| (t.known || t.quiet || (self.auto && t.mastered())) && !t.lapsed(now) && !sensitive(&t.question)).collect()
    }

    /// Drop topics with nothing left to keep.
    pub fn prune(&mut self, now: u64) {
        self.topics.retain(|t| t.known || t.quiet || !t.calls.is_empty() || now.saturating_sub(t.updated_at) < PRUNE_MS);
    }
}

/// The rep started answering before the card appeared, or too soon after to have read it.
/// `shown_ms`: when the card appeared, in the call; `latency_ms`: from the end of the
/// question to the card; `me_starts`: when each of the rep's own lines started.
pub fn answered_before_card(shown_ms: u64, latency_ms: u64, me_starts: &[u64]) -> bool {
    let question_end = shown_ms.saturating_sub(latency_ms);
    me_starts.iter().any(|&s| s + 1_000 >= question_end && s <= shown_ms + READ_MARGIN_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn known_questions_go_quiet_and_similar_wordings_match() {
        let mut m = Mastery::default();
        let id = m.mark_known("Do you support single sign-on with Okta?", "Yes, SAML with Okta and Entra ID.", NOW).unwrap();
        assert_eq!(m.quiet_for("Do you support single sign-on with Okta", NOW).as_deref(), Some(id.as_str()));
        assert_eq!(m.quiet_for("Can we export recaps to Word?", NOW), None);
        // "I know this" never lapses.
        assert!(m.quiet_for("Do you support single sign-on with Okta?", NOW + 400 * DAY).is_some());
        m.forget(&id, NOW);
        assert_eq!(m.quiet_for("Do you support single sign-on with Okta?", NOW), None);
    }

    #[test]
    fn sensitive_questions_always_show() {
        assert!(!sensitive("Does it work in Slack huddles?"), "Slack isn't an SLA");
        assert!(sensitive("What's your SLA?") && sensitive("Licensing terms?") && sensitive("Quel est le prix ?"));
        assert!(!sensitive("Can you describe the setup?"), "\"describe\" isn't a price");
        let mut m = Mastery::default();
        assert!(m.mark_known("How much does the Team plan cost?", "$59 a seat.", NOW).is_none());
        assert!(m.mark_known("Are you SOC 2 certified?", "Not yet.", NOW).is_none());
        for r in ["r1", "r2", "r3"] {
            m.record("What is your pricing for 50 seats?", "…", Verdict::Correct, true, r, NOW);
        }
        assert!(m.topics.is_empty());
    }

    #[test]
    fn three_calls_answered_before_the_card_make_a_proposal_and_a_miss_resets() {
        let mut m = Mastery::default();
        let q = "Does it work with Microsoft Teams?";
        m.record(q, "Yes, any call app.", Verdict::Correct, true, "r1", NOW);
        m.record(q, "Yes, any call app.", Verdict::Correct, true, "r1", NOW); // same call: once
        m.record(q, "Yes, any call app.", Verdict::Correct, false, "r2", NOW); // read from the card: no
        m.record(q, "Yes, any call app.", Verdict::Correct, true, "r3", NOW);
        assert!(m.proposals(NOW).is_empty());
        m.record("Does it work with Teams?", "Yes, any call app.", Verdict::Correct, true, "r4", NOW);
        let p = m.proposals(NOW);
        assert_eq!(p.len(), 1);
        let id = p[0].id.clone();
        assert_eq!(m.quiet_for(q, NOW), None, "not quiet until accepted");
        m.accept(&id, NOW);
        assert!(m.quiet_for(q, NOW).is_some());
        m.record(q, "", Verdict::Wrong, true, "r5", NOW);
        assert_eq!(m.quiet_for(q, NOW), None, "a miss brings the card back");
        assert!(m.proposals(NOW).is_empty());
    }

    #[test]
    fn automatic_mode_lapses_and_declines_wait() {
        let mut m = Mastery { auto: true, ..Default::default() };
        let q = "Can I export the transcript as PDF?";
        for r in ["a", "b", "c"] {
            m.record(q, "Yes: Markdown, Word or PDF.", Verdict::Correct, true, r, NOW);
        }
        assert!(m.quiet_for(q, NOW).is_some());
        assert!(m.proposals(NOW).is_empty(), "automatic: nothing to ask");
        assert!(m.quiet_for(q, NOW + 61 * DAY).is_none(), "lapses after 60 days");
        m.auto = false;
        let id = m.proposals(NOW)[0].id.clone();
        m.decline(&id, NOW);
        assert!(m.proposals(NOW + 10 * DAY).is_empty());
        assert_eq!(m.proposals(NOW + 31 * DAY).len(), 1);
    }

    #[test]
    fn a_changed_answer_is_noticed() {
        let mut m = Mastery::default();
        let id = m.mark_known("Which call apps do you support?", "Zoom, Google Meet, Microsoft Teams, Webex and Slack huddles.", NOW).unwrap();
        assert!(!m.changed(&id, "Zoom, Google Meet, Microsoft Teams, Webex and Slack huddles"));
        assert!(m.changed(&id, "Only Zoom for now; the others are on the roadmap after the rewrite."));
    }

    #[test]
    fn answering_before_the_card_counts_reading_it_doesnt() {
        // The question ended at 10.0 s, the card appeared at 12.0 s.
        assert!(answered_before_card(12_000, 2_000, &[10_500]), "started before the card");
        assert!(answered_before_card(12_000, 2_000, &[13_000]), "within 1.5 s of it");
        assert!(!answered_before_card(12_000, 2_000, &[16_000]), "after reading it");
        assert!(!answered_before_card(12_000, 2_000, &[2_000]), "an earlier line doesn't count");
    }

    #[test]
    fn verdicts() {
        assert_eq!(Verdict::parse("Correct."), Some(Verdict::Correct));
        assert_eq!(Verdict::parse("partly"), Some(Verdict::Partly));
        assert_eq!(Verdict::parse("not answered"), Some(Verdict::NotAnswered));
        assert_eq!(Verdict::parse("maybe"), None);
    }
}
