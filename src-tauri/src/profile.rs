//! What we know about a prospect, built from the recaps of all their calls:
//! who's who, tools, pains, needs, how they decide, competitors, risks, next
//! steps, what we still owe them, and a line per call. One AI call over all
//! recaps (rebuilt each time, so it stays consistent as calls accumulate).
//! Shown on the prospect page and given to the copilot and recaps.

use std::path::Path;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::copilot::Provider;
use crate::recap::Recap;

pub const PROMPT_VERSION: &str = "profile-v1";
const MAX_TOKENS: u32 = 1_600;
/// Recaps sent (the most recent ones when a prospect has many calls).
const MAX_RECAPS: usize = 25;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CallLine {
    pub at: u64,
    pub recording_id: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Profile {
    pub updated_at: u64,
    pub overview: String,
    pub stakeholders: Vec<String>,
    pub tools: Vec<String>,
    pub pains: Vec<String>,
    pub needs: Vec<String>,
    /// Decision process, budget, dates.
    pub decision: Vec<String>,
    pub competitors: Vec<String>,
    pub risks: Vec<String>,
    pub next_steps: Vec<String>,
    /// What we still owe them.
    pub follow_ups: Vec<String>,
    /// One line per call, oldest first.
    pub history: Vec<CallLine>,
    pub calls: usize,
    #[serde(default)]
    pub prompt_version: String,
}

/// The profile as Markdown, for the copilot, the recap prompt and copying.
pub fn to_markdown(p: &Profile) -> String {
    let mut s = format!("Overview: {}\n", p.overview.trim());
    for (title, items) in [
        ("Stakeholders", &p.stakeholders),
        ("Current tools", &p.tools),
        ("Pains", &p.pains),
        ("Needs", &p.needs),
        ("Decision and timeline", &p.decision),
        ("Competitors", &p.competitors),
        ("Risks and objections", &p.risks),
        ("Next steps", &p.next_steps),
        ("We still owe them", &p.follow_ups),
    ] {
        if !items.is_empty() {
            s.push_str(&format!("\n{title}:\n"));
            for i in items {
                s.push_str(&format!("- {i}\n"));
            }
        }
    }
    if !p.history.is_empty() {
        s.push_str("\nCalls so far:\n");
        for c in &p.history {
            s.push_str(&format!("- {}: {}\n", date(c.at), c.summary));
        }
    }
    s.trim_end().to_string()
}

/// 2026-11-04 (UTC), without a date library.
fn date(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// The user message: each recap, dated, oldest first.
pub fn user_message(project_name: &str, brief: Option<&str>, recaps: &[(u64, String, Recap)]) -> String {
    let mut s = format!("Prospect: {project_name}\n\n");
    if let Some(b) = brief.filter(|b| !b.trim().is_empty()) {
        s.push_str("<prospect_brief>\n");
        s.push_str(b.trim());
        s.push_str("\n</prospect_brief>\n\n");
    }
    for (at, title, r) in recaps {
        s.push_str(&format!("<call date=\"{}\" title=\"{}\">\nSummary: {}\n", date(*at), title.replace('"', "'"), r.summary));
        for (name, items) in [
            ("Pains", &r.pains),
            ("Needs", &r.needs),
            ("Stakeholders", &r.stakeholders),
            ("Tools", &r.tools),
            ("Competitors", &r.competitors),
            ("Timeline", &r.timeline),
            ("Next steps", &r.next_steps),
            ("Risks", &r.risks),
            ("Follow-ups", &r.follow_ups),
        ] {
            if !items.is_empty() {
                s.push_str(&format!("{name}: {}\n", items.join("; ")));
            }
        }
        s.push_str("</call>\n\n");
    }
    s.trim_end().to_string()
}

pub fn parse(reply: &str) -> Option<Profile> {
    let mut p = Profile::default();
    let mut section = "";
    let mut overview = String::new();
    const MARKERS: [&str; 11] = [
        "OVERVIEW:", "STAKEHOLDERS:", "TOOLS:", "PAINS:", "NEEDS:", "DECISION:", "COMPETITORS:", "RISKS:", "NEXT_STEPS:", "FOLLOW_UPS:", "HISTORY:",
    ];
    for line in reply.lines() {
        let t = line.trim();
        if let Some(m) = MARKERS.iter().find(|m| t.starts_with(**m)) {
            section = m;
            if *m == "OVERVIEW:" {
                overview.push_str(t[m.len()..].trim());
            }
            continue;
        }
        let bullet = t.strip_prefix("- ").or_else(|| t.strip_prefix("• ")).or_else(|| t.strip_prefix("* ")).map(str::trim);
        let list = match section {
            "STAKEHOLDERS:" => Some(&mut p.stakeholders),
            "TOOLS:" => Some(&mut p.tools),
            "PAINS:" => Some(&mut p.pains),
            "NEEDS:" => Some(&mut p.needs),
            "DECISION:" => Some(&mut p.decision),
            "COMPETITORS:" => Some(&mut p.competitors),
            "RISKS:" => Some(&mut p.risks),
            "NEXT_STEPS:" => Some(&mut p.next_steps),
            "FOLLOW_UPS:" => Some(&mut p.follow_ups),
            _ => None,
        };
        match (section, list, bullet) {
            (_, Some(list), Some(b)) if !b.is_empty() && !b.eq_ignore_ascii_case("none") && b != "-" => list.push(b.to_string()),
            ("OVERVIEW:", _, _) if !t.is_empty() => {
                overview.push(' ');
                overview.push_str(t);
            }
            _ => {}
        }
    }
    p.overview = overview.trim().to_string();
    (!p.overview.is_empty()).then_some(p)
}

/// Rebuild a prospect's profile from all its recaps and save it.
pub async fn generate(provider: &Provider, project_name: &str, brief: Option<&str>, mut recaps: Vec<(u64, String, String, Recap)>, save_to: &Path) -> Result<Profile> {
    recaps.sort_by_key(|r| r.0);
    if recaps.len() > MAX_RECAPS {
        recaps.drain(..recaps.len() - MAX_RECAPS);
    }
    if recaps.is_empty() {
        return Err(anyhow!("no call recaps yet for this prospect"));
    }
    let for_prompt: Vec<(u64, String, Recap)> = recaps.iter().map(|(at, _, title, r)| (*at, title.clone(), r.clone())).collect();
    let user = user_message(project_name, brief, &for_prompt);
    let client = crate::copilot::anthropic::patient_client();
    let reply = provider.complete(&client, crate::prompts::Task::Profile, &user, MAX_TOKENS).await?;
    let mut p = parse(&reply).ok_or_else(|| anyhow!("the profile came back empty"))?;
    p.history = recaps
        .iter()
        .map(|(at, id, _, r)| CallLine { at: *at, recording_id: id.clone(), summary: first_sentence(&r.summary) })
        .collect();
    p.calls = recaps.len();
    p.updated_at = crate::store::now_ms();
    p.prompt_version = PROMPT_VERSION.into();
    crate::vault::write(save_to, serde_json::to_vec_pretty(&p)?)?;
    Ok(p)
}

fn first_sentence(s: &str) -> String {
    let t = s.trim();
    let end = t.find(". ").map(|i| i + 1).unwrap_or(t.len());
    t[..end].chars().take(220).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_is_parsed_and_rendered() {
        let reply = "OVERVIEW: Norvant's platform team evaluates NX.\nPOC agreed.\nSTAKEHOLDERS:\n- Henrik, platform lead: Azure DevOps coverage\nTOOLS:\n- Azure DevOps\n- ACR\nPAINS:\n- Duplicate findings\nNEEDS:\n- Repo Health on Azure Repos\nDECISION:\n- none\nCOMPETITORS:\n- Snyk\nRISKS:\n- No hardened images\nNEXT_STEPS:\n- POC on two repos (Norvant, after sprint)\nFOLLOW_UPS:\n- Confirm Repo Health coverage";
        let mut p = parse(reply).unwrap();
        assert_eq!(p.overview, "Norvant's platform team evaluates NX. POC agreed.");
        assert_eq!(p.tools, vec!["Azure DevOps", "ACR"]);
        assert!(p.decision.is_empty(), "none is dropped");
        p.history = vec![CallLine { at: 1_793_791_726_237, recording_id: "r".into(), summary: "Deep dive.".into() }];
        let md = to_markdown(&p);
        assert!(md.starts_with("Overview: Norvant"));
        assert!(md.contains("Current tools:\n- Azure DevOps\n- ACR"));
        assert!(md.contains("Calls so far:\n- 2026-11-04: Deep dive."));
        assert!(!md.contains("Decision"));
        assert!(parse("nothing").is_none());
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_793_791_726_237), "2026-11-04");
    }
}
