//! Follow-up tracker: every next step and every promise ("you still owe
//! them") from every call recap, in one list you tick off. Ticks are kept in
//! followups.json (item key -> when it was done).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::store::Store;

/// An open item from a call this old is overdue.
pub const OVERDUE_DAYS: u64 = 7;
const DAY_MS: u64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Something the salesperson promised or still has to answer.
    Owed,
    /// An agreed next step.
    NextStep,
}

#[derive(Debug, Clone, Serialize)]
pub struct FollowUp {
    /// Stable id: recording + item text.
    pub key: String,
    pub kind: Kind,
    pub text: String,
    pub project_id: String,
    pub project_name: String,
    pub recording_id: String,
    pub recording_title: String,
    /// When the call started.
    pub call_at: u64,
    pub done_at: Option<u64>,
    pub overdue: bool,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("followups.json")
}

fn done_map(data_dir: &Path) -> HashMap<String, u64> {
    crate::vault::read(&path(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn key(recording_id: &str, text: &str) -> String {
    let norm: String = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{recording_id}:{:016x}", crate::semantic::text_key(&norm))
}

/// Every follow-up of every call (or of one prospect), open first, newest call first.
pub fn list(store: &Store, data_dir: &Path, project_id: Option<&str>, now: u64) -> Vec<FollowUp> {
    let done = done_map(data_dir);
    let mut out = Vec::new();
    for p in store.list_projects() {
        if project_id.is_some_and(|id| id != p.project.id) {
            continue;
        }
        for (started_at, recording_id, title, recap) in store.recaps(&p.project.id) {
            let items = recap.follow_ups.iter().map(|t| (Kind::Owed, t)).chain(recap.next_steps.iter().map(|t| (Kind::NextStep, t)));
            for (kind, text) in items {
                let text = text.trim();
                if text.is_empty() || text == "-" || text.eq_ignore_ascii_case("none") {
                    continue;
                }
                let key = key(&recording_id, text);
                let done_at = done.get(&key).copied();
                out.push(FollowUp {
                    overdue: done_at.is_none() && now.saturating_sub(started_at) > OVERDUE_DAYS * DAY_MS,
                    key,
                    kind,
                    text: text.to_string(),
                    project_id: p.project.id.clone(),
                    project_name: p.project.name.clone(),
                    recording_id: recording_id.clone(),
                    recording_title: title.clone(),
                    call_at: started_at,
                    done_at,
                });
            }
        }
    }
    out.sort_by(|a, b| a.done_at.is_some().cmp(&b.done_at.is_some()).then(b.call_at.cmp(&a.call_at)).then((a.kind == Kind::NextStep).cmp(&(b.kind == Kind::NextStep))));
    out
}

/// Tick an item off (or reopen it).
pub fn set_done(data_dir: &Path, key: &str, done: bool, now: u64) -> anyhow::Result<()> {
    let mut m = done_map(data_dir);
    if done {
        m.insert(key.to_string(), now);
    } else {
        m.remove(key);
    }
    std::fs::create_dir_all(data_dir)?;
    crate::vault::write(&path(data_dir), serde_json::to_vec_pretty(&m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ignore_case_and_spacing_but_not_the_call() {
        assert_eq!(key("r1", "Send the  SOC 2 report"), key("r1", "send the soc 2 report"));
        assert_ne!(key("r1", "Send the SOC 2 report"), key("r2", "Send the SOC 2 report"));
    }

    #[test]
    fn ticks_round_trip() {
        let dir = std::env::temp_dir().join("apartee-followups-test");
        let _ = std::fs::remove_dir_all(&dir);
        set_done(&dir, "r1:abc", true, 5).unwrap();
        assert_eq!(done_map(&dir).get("r1:abc"), Some(&5));
        set_done(&dir, "r1:abc", false, 6).unwrap();
        assert!(done_map(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
