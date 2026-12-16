//! "Prepare my next call": one sheet before a call with a prospect, built
//! locally from what Apartee already knows (no AI call): where the deal
//! stands, what you owe them, the questions left unanswered, the checklist
//! items not covered last time, and the battlecards for competitors in play.

use serde::Serialize;

use crate::battlecards::Card;
use crate::followups::{FollowUp, Kind};
use crate::insights::QuestionStatus;
use crate::store::Store;

#[derive(Debug, Clone, Serialize)]
pub struct LastCall {
    pub recording_id: String,
    pub title: String,
    pub at: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Brief {
    pub project_name: String,
    pub calls: usize,
    pub last_call: Option<LastCall>,
    pub overview: String,
    pub stakeholders: Vec<String>,
    pub pains: Vec<String>,
    pub needs: Vec<String>,
    pub decision: Vec<String>,
    pub risks: Vec<String>,
    pub owed: Vec<FollowUp>,
    pub next_steps: Vec<FollowUp>,
    pub open_questions: Vec<String>,
    pub checklist_left: Vec<String>,
    pub competitors: Vec<String>,
    pub battlecards: Vec<Card>,
}

pub fn brief(store: &Store, data_dir: &std::path::Path, knowledge_dir: &std::path::Path, project_id: &str, now: u64) -> anyhow::Result<Brief> {
    let project = store.list_projects().into_iter().find(|p| p.project.id == project_id).ok_or_else(|| anyhow::anyhow!("prospect not found"))?;
    let recordings = store.list_recordings(project_id).unwrap_or_default();
    let mut b = Brief { project_name: project.project.name.clone(), calls: recordings.len(), ..Default::default() };
    let last = recordings.iter().max_by_key(|r| r.started_at);
    b.last_call = last.map(|r| LastCall { recording_id: r.id.clone(), title: r.title.clone(), at: r.started_at });

    // Where things stand: the merged profile, or the latest recap.
    if let Some(p) = store.load_profile(project_id) {
        b.overview = p.overview;
        b.stakeholders = p.stakeholders;
        b.pains = p.pains;
        b.needs = p.needs;
        b.decision = p.decision;
        b.risks = p.risks;
        b.competitors = p.competitors;
    } else if let Some((_, _, _, r)) = store.recaps(project_id).into_iter().max_by_key(|x| x.0) {
        b.overview = r.summary;
        b.stakeholders = r.stakeholders;
        b.pains = r.pains;
        b.needs = r.needs;
        b.decision = r.timeline;
        b.risks = r.risks;
        b.competitors = r.competitors;
    }
    for v in [&mut b.stakeholders, &mut b.pains, &mut b.needs, &mut b.decision, &mut b.risks, &mut b.competitors] {
        v.retain(|t| !matches!(t.trim(), "" | "-" | "none" | "None"));
    }

    for f in crate::followups::list(store, data_dir, Some(project_id), now).into_iter().filter(|f| f.done_at.is_none()) {
        match f.kind {
            Kind::Owed => b.owed.push(f),
            Kind::NextStep => b.next_steps.push(f),
        }
    }

    b.open_questions = crate::insights::questions(store, knowledge_dir)
        .into_iter()
        .filter(|q| q.status == QuestionStatus::Open && q.asked.iter().any(|a| a.project_id == project_id))
        .map(|q| q.question)
        .take(10)
        .collect();

    if let Some(r) = last {
        if let Ok(d) = store.get_recording(project_id, &r.id) {
            b.checklist_left = d.checklist.iter().filter(|i| !i.done).map(|i| i.item.text.clone()).collect();
        }
    }

    let deck = crate::knowledge::Knowledge::new(knowledge_dir).deck();
    let names: Vec<String> = b.competitors.iter().map(|c| c.split([':', '(', ',']).next().unwrap_or(c).trim().to_string()).collect();
    b.battlecards = deck.for_names(&names);
    Ok(b)
}
