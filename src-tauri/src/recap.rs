//! After the call: a recap (summary, needs, next steps, risks, follow-ups) and
//! a draft follow-up email, in one AI call. Open questions are answered from
//! the knowledge (learned answers first) or promised as a follow-up.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::copilot::kb::{KnowledgeBase, Query};
use crate::copilot::Provider;
use crate::speakers::{self, SpeakerNames};
use crate::store::{Mode, RecordingDetail};

pub const PROMPT_VERSION: &str = "recap-v6";
/// Transcript sent (the start and the end of very long calls).
const TRANSCRIPT_MAX_CHARS: usize = 90_000;
/// Knowledge excerpts for the open questions.
const EXCERPTS_PER_QUESTION: usize = 5_000;
const EXCERPTS_MAX: usize = 20_000;
const MAX_TOKENS: u32 = 1_800;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Recap {
    pub generated_at: u64,
    pub summary: String,
    pub needs: Vec<String>,
    pub next_steps: Vec<String>,
    pub risks: Vec<String>,
    /// What the salesperson promised or must still answer.
    pub follow_ups: Vec<String>,
    /// What hurts today (the problems behind the needs).
    #[serde(default)]
    pub pains: Vec<String>,
    /// People on the prospect's side: "Henrik, platform lead: wants Azure DevOps coverage".
    #[serde(default)]
    pub stakeholders: Vec<String>,
    /// Their current tools and stack.
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub competitors: Vec<String>,
    /// Decision process, budget and dates mentioned.
    #[serde(default)]
    pub timeline: Vec<String>,
    /// Two things to try next time, on how the call was run (build plan, card 8.3).
    #[serde(default)]
    pub coaching: Vec<String>,
    /// For each question the knowledge didn't answer: what the salesperson said on the call,
    /// if they answered it. Offered as their answer to save and suggest to the team.
    #[serde(default)]
    pub call_answers: Vec<CallAnswer>,
    /// For each question the copilot answered (<answered_during_call>, same order): whether the
    /// salesperson's own reply matched it: "correct", "partly", "wrong" or "not answered".
    /// Used on this Mac only, for the answers the rep already knows (mastery.rs).
    #[serde(default)]
    pub answer_checks: Vec<CallAnswer>,
    pub email_subject: String,
    pub email: String,
    pub model: String,
    #[serde(default)]
    pub prompt_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CallAnswer {
    pub question: String,
    /// None: not answered on the call (still to confirm).
    pub answer: Option<String>,
}

/// "- Do you support SSO? => Yes, SAML with Okta and Entra." / "- … => not answered".
pub fn parse_call_answer(line: &str) -> Option<CallAnswer> {
    let (q, a) = line.split_once("=>")?;
    let q = q.trim().trim_matches('"').trim();
    let a = a.trim().trim_matches('"').trim();
    if q.is_empty() {
        return None;
    }
    let none = a.is_empty() || ["not answered", "none", "no answer", "-"].iter().any(|n| a.eq_ignore_ascii_case(n));
    Some(CallAnswer { question: q.to_string(), answer: (!none).then(|| a.chars().take(400).collect()) })
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Transcript with speaker labels; long calls keep their start and end.
fn transcript_text(d: &RecordingDetail) -> String {
    let names: &SpeakerNames = &d.speakers;
    let mut lines: Vec<String> = d
        .lines
        .iter()
        .filter(|l| !l.partial && !l.text.trim().is_empty())
        .map(|l| {
            let who = match (l.speaker, l.voice) {
                (crate::audio::Speaker::Me, _) => "Me".to_string(),
                (_, Some(v)) => speakers::prompt_label(v, names),
                _ if d.meta.mode == Mode::Listen => "Call".into(),
                _ => "Client".into(),
            };
            format!("[{who}] {}", l.text.trim())
        })
        .collect();
    let total: usize = lines.iter().map(|l| l.len() + 1).sum();
    if total > TRANSCRIPT_MAX_CHARS {
        // Keep the first third and the last two thirds of the budget.
        let head_budget = TRANSCRIPT_MAX_CHARS / 3;
        let mut head = Vec::new();
        let mut used = 0;
        for l in &lines {
            if used + l.len() > head_budget {
                break;
            }
            used += l.len() + 1;
            head.push(l.clone());
        }
        let mut tail = Vec::new();
        let mut used_tail = 0;
        for l in lines.iter().rev() {
            if used_tail + l.len() > TRANSCRIPT_MAX_CHARS - head_budget {
                break;
            }
            used_tail += l.len() + 1;
            tail.push(l.clone());
        }
        tail.reverse();
        head.push("[… middle of the call left out …]".into());
        head.extend(tail);
        lines = head;
    }
    lines.join("\n")
}

/// What the knowledge says about the call's open questions: the sections matching each
/// one; or, for a knowledge base small enough to be sent whole, all of it (it has no
/// sections to search: it used to give nothing here, and the follow-up email leaned on
/// what was said on the call).
fn knowledge_for(kb: &KnowledgeBase, open: &[&str]) -> String {
    if open.is_empty() {
        return String::new();
    }
    if let Some(whole) = kb.whole_text() {
        return whole.trim().to_string();
    }
    let mut ex = String::new();
    for q in open {
        if ex.len() >= EXCERPTS_MAX {
            break;
        }
        if let Some(e) = kb.excerpts(&Query { latest: q, now_showing: None, recent: &[], also: None }, EXCERPTS_PER_QUESTION) {
            if !e.trim().is_empty() && !ex.contains(e.trim()) {
                ex.push_str(e.trim());
                ex.push_str("\n\n");
            }
        }
    }
    ex.trim().to_string()
}

/// The user message: everything the recap is built from.
#[cfg(test)]
pub fn user_message(d: &RecordingDetail, prospect: Option<&str>, knowledge: Option<&KnowledgeBase>, learned: &[(String, String)]) -> String {
    user_message_with(d, prospect, None, knowledge, learned)
}

/// With what is already known from earlier calls with this prospect.
pub fn user_message_with(
    d: &RecordingDetail,
    prospect: Option<&str>,
    earlier: Option<&str>,
    knowledge: Option<&KnowledgeBase>,
    learned: &[(String, String)],
) -> String {
    let mut s = String::new();
    s.push_str(&format!("Call: {} · {} min · language {}\n\n", d.meta.title, d.meta.ended_at.map(|e| e.saturating_sub(d.meta.started_at) / 60_000).unwrap_or(0), d.meta.language));
    if let Some(p) = prospect.filter(|p| !p.trim().is_empty()) {
        s.push_str("<prospect_brief>\n");
        s.push_str(p.trim());
        s.push_str("\n</prospect_brief>\n\n");
    }
    if let Some(e) = earlier.filter(|e| !e.trim().is_empty()) {
        s.push_str("<from_earlier_calls>\n");
        s.push_str(e.trim());
        s.push_str("\n</from_earlier_calls>\n\n");
    }
    let answered = answered_cards(d);
    if !answered.is_empty() {
        s.push_str("<answered_during_call>\n");
        for a in &answered {
            s.push_str(&format!("- {}: {}\n", a.question.trim(), a.bullets.join("; ")));
        }
        s.push_str("</answered_during_call>\n\n");
    }
    let mut open: Vec<&str> = Vec::new();
    for q in d.suggestions.iter().filter(|x| x.not_in_kb && !x.question.trim().is_empty()).map(|x| x.question.trim()) {
        if !open.iter().any(|o| o.eq_ignore_ascii_case(q)) {
            open.push(q);
        }
    }
    if !open.is_empty() {
        s.push_str("<open_questions>\n");
        for q in &open {
            s.push_str(&format!("- {q}\n"));
        }
        s.push_str("</open_questions>\n\n");
    }
    if !learned.is_empty() {
        s.push_str("<learned_answers>\n");
        for (q, a) in learned {
            s.push_str(&format!("Q: {q}\nA: {a}\n\n"));
        }
        s.push_str("</learned_answers>\n\n");
    }
    if let Some(ex) = knowledge.map(|kb| knowledge_for(kb, &open)).filter(|ex| !ex.is_empty()) {
        s.push_str("<knowledge_excerpts>\n");
        s.push_str(&ex);
        s.push_str("\n</knowledge_excerpts>\n\n");
    }
    if !d.bookmarks.is_empty() {
        s.push_str("<bookmarked_moments>\n");
        for b in &d.bookmarks {
            // What was said in the 20 s before the mark.
            let said: Vec<&str> = d
                .lines
                .iter()
                .filter(|l| !l.partial && l.end_ms + 20_000 >= b.at_ms && l.start_ms <= b.at_ms + 3_000)
                .map(|l| l.text.trim())
                .collect();
            let note = if b.note.trim().is_empty() { String::new() } else { format!(" (note: {})", b.note.trim()) };
            s.push_str(&format!("- at {}{note}: {}\n", clock(b.at_ms), said.join(" ")));
        }
        s.push_str("</bookmarked_moments>\n\n");
    }
    // Measured on the Mac, for the two coaching tips (card 8.3).
    let facts = crate::coaching::facts_for_ai(&crate::coaching::measure(d));
    if !facts.is_empty() {
        s.push_str("<call_measures>\n");
        s.push_str(&facts);
        s.push_str("\n</call_measures>\n\n");
    }
    s.push_str("<transcript>\n");
    s.push_str(&transcript_text(d));
    s.push_str("\n</transcript>");
    s
}

/// Parse the marked reply into a recap.
pub fn parse(reply: &str) -> Option<Recap> {
    let mut r = Recap::default();
    let mut section = "";
    let mut email = String::new();
    let mut summary = String::new();
    for line in reply.lines() {
        let t = line.trim();
        let marker = [
            "SUMMARY:", "PAINS:", "NEEDS:", "STAKEHOLDERS:", "TOOLS:", "COMPETITORS:", "TIMELINE:", "NEXT_STEPS:", "RISKS:", "FOLLOW_UPS:", "CALL_ANSWERS:", "ANSWER_CHECKS:", "COACHING:", "EMAIL_SUBJECT:", "EMAIL:",
        ]
        .iter()
        .find(|m| t.starts_with(**m));
        if let Some(m) = marker {
            section = m;
            let rest = t[m.len()..].trim();
            match *m {
                "SUMMARY:" => summary.push_str(rest),
                "EMAIL_SUBJECT:" => r.email_subject = rest.to_string(),
                "EMAIL:" if !rest.is_empty() => {
                    email.push_str(rest);
                    email.push('\n');
                }
                _ => {}
            }
            continue;
        }
        let bullet = t.strip_prefix("- ").or_else(|| t.strip_prefix("• ")).or_else(|| t.strip_prefix("* ")).map(str::trim);
        let list = match section {
            "NEEDS:" => Some(&mut r.needs),
            "PAINS:" => Some(&mut r.pains),
            "STAKEHOLDERS:" => Some(&mut r.stakeholders),
            "TOOLS:" => Some(&mut r.tools),
            "COMPETITORS:" => Some(&mut r.competitors),
            "TIMELINE:" => Some(&mut r.timeline),
            "NEXT_STEPS:" => Some(&mut r.next_steps),
            "RISKS:" => Some(&mut r.risks),
            "FOLLOW_UPS:" => Some(&mut r.follow_ups),
            "COACHING:" => Some(&mut r.coaching),
            _ => None,
        };
        if section == "CALL_ANSWERS:" {
            if let Some(a) = bullet.and_then(parse_call_answer) {
                r.call_answers.push(a);
            }
            continue;
        }
        if section == "ANSWER_CHECKS:" {
            if let Some(a) = bullet.and_then(|b| b.split_once("=>").map(|(q, v)| CallAnswer { question: q.trim().to_string(), answer: Some(v.trim().to_lowercase()) })) {
                if !a.question.is_empty() {
                    r.answer_checks.push(a);
                }
            }
            continue;
        }
        match (section, list, bullet) {
            (_, Some(list), Some(b)) if !b.is_empty() && !b.eq_ignore_ascii_case("none") => list.push(b.to_string()),
            ("SUMMARY:", _, _) if !t.is_empty() => {
                summary.push(' ');
                summary.push_str(t);
            }
            ("EMAIL:", _, _) => {
                email.push_str(line);
                email.push('\n');
            }
            _ => {}
        }
    }
    r.coaching.truncate(2);
    r.summary = summary.trim().to_string();
    r.email = email.trim().to_string();
    (!r.summary.is_empty()).then_some(r)
}

/// "Follow-up email structure" in the languages a team may write it in: the interface's own
/// translations of the starter pack's name (audit F.11).
const EMAIL_STRUCTURE_HEADINGS: &[&str] = &[
    "follow-up email structure",
    "structure de l'e-mail de suivi",
    "structure du mail de suivi",
    "estructura del correo de seguimiento",
];

fn is_email_structure_heading(h: &str) -> bool {
    let h = h.trim().to_lowercase().replace('’', "'");
    EMAIL_STRUCTURE_HEADINGS.contains(&h.as_str())
}

/// The text under a "Follow-up email structure" heading in the knowledge, if any (at most 1,500 characters).
pub fn email_structure(markdown: &str) -> Option<String> {
    let mut out: Option<String> = None;
    for line in markdown.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            if out.is_some() {
                break;
            }
            if t.starts_with("##") && is_email_structure_heading(t.trim_start_matches('#')) {
                out = Some(String::new());
            }
            continue;
        }
        if let Some(o) = out.as_mut() {
            o.push_str(line);
            o.push('\n');
        }
    }
    out.map(|o| o.trim().chars().take(1_500).collect::<String>()).filter(|o| !o.is_empty())
}

/// The questions the copilot answered, in the order <answered_during_call> lists them.
pub fn answered_cards(d: &RecordingDetail) -> Vec<&crate::copilot::Suggestion> {
    d.suggestions.iter().filter(|x| !x.not_in_kb && !x.question.trim().is_empty()).collect()
}

/// The open (not-in-knowledge) questions of a recording.
pub fn open_questions(d: &RecordingDetail) -> Vec<String> {
    d.suggestions.iter().filter(|x| x.not_in_kb && !x.question.trim().is_empty()).map(|x| x.question.trim().to_string()).collect()
}

/// Generate the recap of a saved recording, save it next to it, and return it.
pub async fn generate(
    provider: &Provider,
    d: &RecordingDetail,
    prospect: Option<&str>,
    earlier: Option<&str>,
    knowledge_markdown: Option<&str>,
    learned: &[(String, String)],
    style: Option<&str>,
    save_to: &Path,
) -> Result<Recap> {
    if d.lines.iter().filter(|l| !l.partial).count() < 3 {
        bail!("not enough was said in this recording for a recap");
    }
    let kb = knowledge_markdown.map(KnowledgeBase::new);
    let mut user = user_message_with(d, prospect, earlier, kb.as_ref(), learned);
    // The team's own follow-up email structure, when the knowledge has one (card 10.4).
    if let Some(s) = knowledge_markdown.and_then(email_structure) {
        user.push_str(&format!("\n\n<email_structure>\n{s}\n</email_structure>"));
    }
    // How the rep talks, for the follow-up email's wording (style.rs).
    let user = crate::style::apply(user, style);
    let client = crate::copilot::anthropic::patient_client();
    let reply = provider.complete(&client, crate::prompts::Task::Recap, &user, MAX_TOKENS).await?;
    let mut recap = parse(&reply).ok_or_else(|| anyhow!("the recap came back empty"))?;
    recap.generated_at = crate::store::now_ms();
    recap.model = provider.label();
    recap.prompt_version = PROMPT_VERSION.into();
    crate::vault::write(save_to, serde_json::to_vec_pretty(&recap)?)?;
    log::info!("recap generated: {} chars in", user.len());
    Ok(recap)
}

#[cfg(test)]
mod tests {

    #[test]
    fn how_well_the_salesperson_answered() {
        let reply = "SUMMARY: Demo.\nANSWER_CHECKS:\n- Does it work with Teams? => Correct\n- Can I export to PDF? => not answered\nCOACHING:\n- Ask more\nEMAIL_SUBJECT: Hi\nEMAIL:\nHello";
        let r = parse(reply).unwrap();
        assert_eq!(r.answer_checks.len(), 2);
        assert_eq!(r.answer_checks[0].answer.as_deref(), Some("correct"));
        assert_eq!(r.answer_checks[1].answer.as_deref(), Some("not answered"));
        assert!(r.call_answers.is_empty());
    }

    #[test]
    fn what_the_salesperson_answered_on_the_call() {
        let reply = "SUMMARY: Demo.\nFOLLOW_UPS:\n- Send the SOC 2 report\nCALL_ANSWERS:\n- Do you support SSO? => Yes, SAML with Okta and Entra, on Enterprise.\n- Is there an EU region? => not answered\n- bad line without arrow\nCOACHING:\n- Ask more\nEMAIL_SUBJECT: Hi\nEMAIL:\nHello";
        let r = parse(reply).unwrap();
        assert_eq!(r.call_answers.len(), 2);
        assert_eq!(r.call_answers[0], CallAnswer { question: "Do you support SSO?".into(), answer: Some("Yes, SAML with Okta and Entra, on Enterprise.".into()) });
        assert_eq!(r.call_answers[1].answer, None);
        assert_eq!(r.follow_ups, vec!["Send the SOC 2 report".to_string()]);
        assert_eq!(r.coaching, vec!["Ask more".to_string()]);
        assert!(parse("SUMMARY: x\nCALL_ANSWERS:\n- none\nEMAIL:\nHi").unwrap().call_answers.is_empty());
    }

    use super::*;

    #[test]
    fn open_questions_get_the_knowledge_whatever_its_size() {
        // (Here the search is by words only: the question must share words with the section.)
        let open = vec!["Do you support single sign-on with SAML?"];
        // Small: sent whole.
        let small = KnowledgeBase::new("# Security\n## Single sign-on\nSAML with Okta, on every plan.\n");
        assert!(small.is_whole());
        assert!(knowledge_for(&small, &open).contains("SAML with Okta"));
        assert_eq!(knowledge_for(&small, &[]), "", "nothing to answer: nothing sent");
        // Large: the matching sections only.
        let mut doc = String::from("# Security\n## Single sign-on\nSAML with Okta, on every plan.\n");
        for i in 0..2000 {
            doc.push_str(&format!("## Filler {i}\nLorem ipsum dolor sit amet {i}.\n"));
        }
        let large = KnowledgeBase::new(&doc);
        assert!(!large.is_whole());
        let got = knowledge_for(&large, &open);
        assert!(got.contains("SAML with Okta") && got.len() < 10_000);
    }

    #[test]
    fn the_email_structure_heading_is_found_in_other_languages() {
        let md = "# Notes\n\n## Structure de l’e-mail de suivi\nMerci, récap, prochaines étapes.\n\n## Autre\nx";
        assert_eq!(email_structure(md).as_deref(), Some("Merci, récap, prochaines étapes."));
        assert!(email_structure("## Estructura del correo de seguimiento\nGracias, resumen.").is_some());
        assert!(email_structure("## Something else\ntext").is_none());
    }

    #[test]
    fn finds_the_follow_up_email_structure() {
        let md = include_str!("../resources/starter/follow-up-email-structure.md");
        let s = email_structure(&format!("# Pricing\nPer seat.\n\n{md}\n# Other\nx")).unwrap();
        assert!(s.starts_with("1. Thank them") && s.ends_with("No attachments in the first email."), "{s}");
        assert_eq!(email_structure("# Pricing\nPer seat."), None);
    }

    #[test]
    fn reply_is_parsed() {
        let reply = "SUMMARY: Demo of Repo Health to Norvant.\nThey use Azure DevOps.\nPAINS:\n- Duplicate findings\nSTAKEHOLDERS:\n- Henrik, platform lead\nTOOLS:\n- Azure DevOps\n- ACR\nCOMPETITORS:\n- none\nNEEDS:\n- Azure DevOps support\n- Fewer duplicate findings\nNEXT_STEPS:\n- Send the support matrix (Me, Friday)\nRISKS:\n- none\nFOLLOW_UPS:\n- Confirm Repo Health on Azure Repos\nEMAIL_SUBJECT: Following up on today's demo\nEMAIL:\nHi Henrik,\n\nThanks for your time today.\n\nBest,\n[Your name]";
        let r = parse(reply).unwrap();
        assert_eq!(r.summary, "Demo of Repo Health to Norvant. They use Azure DevOps.");
        assert_eq!(r.needs.len(), 2);
        assert_eq!(r.pains, vec!["Duplicate findings"]);
        assert_eq!(r.tools, vec!["Azure DevOps", "ACR"]);
        assert!(r.competitors.is_empty());
        assert!(r.risks.is_empty(), "'none' is no risk");
        assert_eq!(r.follow_ups, vec!["Confirm Repo Health on Azure Repos"]);
        assert_eq!(r.email_subject, "Following up on today's demo");
        assert!(r.email.starts_with("Hi Henrik,\n\nThanks") && r.email.ends_with("[Your name]"));
        assert!(parse("nothing useful").is_none());
    }
}

/// Size of the recap request for a real recording (no API call):
/// APARTEE_DATA=<data dir> APARTEE_REC=<project>/<recording>
#[cfg(test)]
#[test]
#[ignore]
fn recap_request_size_on_real_recording() {
    let root = std::path::PathBuf::from(std::env::var("APARTEE_DATA").unwrap());
    let rec = std::env::var("APARTEE_REC").unwrap();
    let (p, r) = rec.split_once('/').unwrap();
    let store = crate::store::Store::new(root.clone());
    let d = store.get_recording(p, r).unwrap();
    let doc = crate::knowledge::Knowledge::new(&root.join("knowledge")).combined();
    let kb = doc.as_deref().map(KnowledgeBase::new);
    let msg = user_message(&d, store.load_prospect(p).map(|(_, t)| t).as_deref(), kb.as_ref(), &[]);
    let tokens = (crate::prompts::instructions(crate::prompts::Task::Recap).len() + msg.len()) / 4;
    eprintln!("{} lines -> request {} chars (~{tokens} tokens, ~${:.4} on Haiku 5.5 incl. 1.5K out)", d.lines.len(), msg.len(), tokens as f64 * 1e-6 + 1_500.0 * 5e-6);
    eprintln!("{}", &msg[..msg.len().min(1500)]);
}
