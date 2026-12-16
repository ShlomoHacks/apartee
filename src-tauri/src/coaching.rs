//! The coaching section of a recap (build plan, card 8.3): what was measured
//! on the call, worked out on the Mac from the transcript, the answer cards and
//! the checklist (no AI). The two things to try next time come with the recap.

use serde::Serialize;

use crate::audio::Speaker;
use crate::store::{Mode, RecordingDetail};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CallStats {
    /// The rep's share of the talking, percent (None for listen-only recordings).
    pub talk_ratio: Option<u32>,
    /// The rep's longest stretch without the client speaking, ms.
    pub longest_monologue_ms: Option<u64>,
    /// Client questions the copilot saw, and how many it answered from the knowledge.
    pub client_questions: u32,
    pub answered: u32,
    /// Checklist (methodology) coverage.
    pub checklist_total: u32,
    pub checklist_done: u32,
    pub required_total: u32,
    pub required_done: u32,
}

pub fn measure(d: &RecordingDetail) -> CallStats {
    let lines: Vec<_> = d.lines.iter().filter(|l| !l.partial && !l.text.trim().is_empty()).collect();
    let listen = d.meta.mode == Mode::Listen;
    let (mut me, mut client) = (0u64, 0u64);
    let (mut longest, mut run_start, mut run_end): (u64, Option<u64>, u64) = (0, None, 0);
    for l in &lines {
        let dur = l.end_ms.saturating_sub(l.start_ms);
        if l.speaker == Speaker::Me {
            me += dur;
            let start = *run_start.get_or_insert(l.start_ms);
            run_end = run_end.max(l.end_ms);
            longest = longest.max(run_end.saturating_sub(start));
        } else {
            client += dur;
            // A short "mm-hmm" from the client doesn't end a monologue.
            if l.text.split_whitespace().count() > 3 {
                run_start = None;
                run_end = 0;
            }
        }
    }
    // Answer cards for questions the copilot detected (not "Help me now" or the ask box).
    let cards: Vec<_> = d.suggestions.iter().filter(|s| !s.on_demand && !s.question.trim().is_empty()).collect();
    let required: Vec<_> = d.checklist.iter().filter(|i| i.item.required).collect();
    CallStats {
        talk_ratio: (!listen && me + client > 0).then(|| ((me * 100) / (me + client)) as u32),
        longest_monologue_ms: (!listen && longest > 0).then_some(longest),
        client_questions: cards.len() as u32,
        answered: cards.iter().filter(|s| !s.not_in_kb).count() as u32,
        checklist_total: d.checklist.len() as u32,
        checklist_done: d.checklist.iter().filter(|i| i.done).count() as u32,
        required_total: required.len() as u32,
        required_done: required.iter().filter(|i| i.done).count() as u32,
    }
}

/// The measured facts, as lines for the recap's AI (so its two tips use them).
pub fn facts_for_ai(s: &CallStats) -> String {
    let mut out = Vec::new();
    if let Some(r) = s.talk_ratio {
        out.push(format!("Salesperson talked {r}% of the time."));
    }
    if let Some(m) = s.longest_monologue_ms {
        out.push(format!("Longest salesperson monologue: {} min {} s.", m / 60_000, (m / 1000) % 60));
    }
    if s.client_questions > 0 {
        out.push(format!("Client questions: {}, answered from the knowledge: {}.", s.client_questions, s.answered));
    }
    if s.checklist_total > 0 {
        out.push(format!("Checklist covered: {} of {} ({} of {} required).", s.checklist_done, s.checklist_total, s.required_done, s.required_total));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u64, speaker: &str, start: u64, end: u64, text: &str) -> serde_json::Value {
        serde_json::json!({ "id": id, "speaker": speaker, "text": text, "start_ms": start, "end_ms": end, "latency_ms": 0, "partial": false })
    }

    fn card(id: u64, q: &str, not_in_kb: bool, on_demand: bool) -> serde_json::Value {
        serde_json::json!({ "id": id, "question": q, "bullets": [], "source": null, "source_verified": false, "not_in_kb": not_in_kb, "done": true, "latency_ms": 0, "on_demand": on_demand })
    }

    #[test]
    fn measures_a_call() {
        let v = |x: serde_json::Value| x;
        let d = RecordingDetail {
            meta: serde_json::from_value(v(serde_json::json!({ "id": "r", "project_id": "p", "title": "Demo", "started_at": 0, "ended_at": 600000, "mode": "call", "language": "en" }))).unwrap(),
            lines: serde_json::from_value(serde_json::json!([
                line(1, "client", 0, 10_000, "Can you show us the dashboard please?"),
                line(2, "me", 11_000, 70_000, "Sure, so here…"),
                line(3, "client", 70_000, 71_000, "Mm-hmm."),
                line(4, "me", 71_000, 160_000, "And then…"),
                line(5, "client", 160_000, 180_000, "And how does pricing work for us?"),
                line(6, "me", 181_000, 200_000, "Per seat."),
            ]))
            .unwrap(),
            suggestions: serde_json::from_value(serde_json::json!([card(1, "Dashboard?", false, false), card(2, "Pricing?", true, false), card(3, "Help me now", false, true)])).unwrap(),
            checklist: serde_json::from_value(serde_json::json!([
                { "id": "a", "text": "Budget", "kind": "question", "required": true, "done": true, "by": null, "at_ms": null },
                { "id": "b", "text": "Timeline", "kind": "question", "required": true, "done": false, "by": null, "at_ms": null },
                { "id": "c", "text": "Show SSO", "kind": "step", "required": false, "done": true, "by": null, "at_ms": null }
            ]))
            .unwrap(),
            speakers: Default::default(),
            recap: None,
            bookmarks: vec![],
        };
        let s = measure(&d);
        assert_eq!(s.talk_ratio, Some(84), "167 s of 198 s");
        assert_eq!(s.longest_monologue_ms, Some(149_000), "a short mm-hmm doesn't end it");
        assert_eq!((s.client_questions, s.answered), (2, 1), "Help me now isn't a client question");
        assert_eq!((s.checklist_done, s.checklist_total, s.required_done, s.required_total), (2, 3, 1, 2));
        assert!(facts_for_ai(&s).contains("talked 84%"));
    }
}
