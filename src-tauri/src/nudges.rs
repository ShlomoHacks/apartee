//! Coaching from your playbook (build plan, card 8.1): quiet nudges during a
//! call, from signals the Mac already has, with no AI.
//!
//! - talk ratio: the rep spoke 70%+ of the last 10 minutes;
//! - monologue: the rep has spoken 2 minutes without the client;
//! - required checklist items still open with 10 minutes left (meeting end from the calendar);
//! - "I don't know" without an offer to follow up;
//! - no next step with 5 minutes left.
//!
//! One line at a time, at most one every 3 minutes. Listen-only recordings
//! skip the ones about the rep's own voice.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio::Speaker;
use crate::listen::TranscriptLine;

const GAP_MS: u64 = 3 * 60_000;

/// One nudge: on or off, and its threshold (card 8.2).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub on: bool,
    /// Talk ratio: percent; monologue: minutes; required items and next step: minutes left. Unused for "I don't know".
    pub threshold: u32,
}

/// The five nudges' rules.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Rules {
    pub talk_ratio: Rule,
    pub monologue: Rule,
    pub required_open: Rule,
    pub dont_know: Rule,
    pub next_step: Rule,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            talk_ratio: Rule { on: true, threshold: 70 },
            monologue: Rule { on: true, threshold: 2 },
            required_open: Rule { on: true, threshold: 10 },
            dont_know: Rule { on: true, threshold: 0 },
            next_step: Rule { on: true, threshold: 5 },
        }
    }
}

/// The range each threshold may take (also checked by the server).
pub fn bounds(kind: &str) -> Option<(u32, u32)> {
    match kind {
        "talk_ratio" => Some((50, 90)),
        "monologue" => Some((1, 5)),
        "required_open" => Some((5, 20)),
        "next_step" => Some((3, 15)),
        "dont_know" => Some((0, 0)),
        _ => None,
    }
}

impl Rules {
    pub fn get_mut(&mut self, kind: &str) -> Option<&mut Rule> {
        match kind {
            "talk_ratio" => Some(&mut self.talk_ratio),
            "monologue" => Some(&mut self.monologue),
            "required_open" => Some(&mut self.required_open),
            "dont_know" => Some(&mut self.dont_know),
            "next_step" => Some(&mut self.next_step),
            _ => None,
        }
    }

    /// Thresholds kept inside their ranges.
    pub fn clamped(mut self) -> Self {
        for k in ["talk_ratio", "monologue", "required_open", "dont_know", "next_step"] {
            let (lo, hi) = bounds(k).unwrap();
            let r = self.get_mut(k).unwrap();
            r.threshold = r.threshold.clamp(lo, hi);
        }
        self
    }
}

/// The person's own rules on this Mac, when they changed any.
pub fn load_personal(dir: &Path) -> Option<Rules> {
    std::fs::read(dir.join("nudges.json")).ok().and_then(|b| serde_json::from_slice::<Rules>(&b).ok()).map(Rules::clamped)
}

pub fn save_personal(dir: &Path, r: &Rules) -> anyhow::Result<()> {
    std::fs::write(dir.join("nudges.json"), serde_json::to_vec_pretty(r)?)?;
    Ok(())
}

/// The rules in force: the person's, else Apartee's.
pub fn effective(personal: Option<Rules>) -> Rules {
    personal.unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Nudge {
    TalkRatio { pct: u32 },
    Monologue { minutes: u64 },
    RequiredOpen { minutes_left: u64, items: Vec<String> },
    DontKnow,
    NextStep { minutes_left: u64 },
}

impl Nudge {
    fn key(&self) -> &'static str {
        match self {
            Nudge::TalkRatio { .. } => "talk_ratio",
            Nudge::Monologue { .. } => "monologue",
            Nudge::RequiredOpen { .. } => "required_open",
            Nudge::DontKnow => "dont_know",
            Nudge::NextStep { .. } => "next_step",
        }
    }
}

/// What the call looks like now, for the rules.
pub struct Snapshot<'a> {
    /// Final transcript lines.
    pub lines: &'a [TranscriptLine],
    /// Position in the call, ms (the same clock as the lines).
    pub now_ms: u64,
    pub listen_only: bool,
    /// Minutes until the calendar event ends, when known.
    pub minutes_left: Option<u64>,
    /// Required checklist items not covered yet.
    pub required_open: Vec<String>,
}

const DONT_KNOW: &[&str] = &["i don't know", "i do not know", "i'm not sure", "not sure about that", "je ne sais pas", "je sais pas", "pas sûr", "no lo sé", "no estoy seguro"];
const FOLLOW_UP: &[&str] = &["get back to you", "follow up", "follow-up", "check and", "find out", "send you", "let you know", "revenir vers", "je vérifie", "je reviens", "vous envoie", "te confirmo", "le confirmo", "le envío", "averiguo", "verifico", "le mando"];
const NEXT_STEP: &[&str] = &["next step", "next steps", "follow-up call", "follow up call", "schedule", "scheduled", "scheduling", "calendar invite", "send over", "proposal", "proposals", "trial", "trials", "pilot", "pilots", "prochaine étape", "prochaines étapes", "on se recale", "próximo paso", "próximos pasos"];

/// Whole words only (audit F.11): "trial" isn't in "industrial", "pilot" isn't in "autopilot",
/// and "No lo sé." still counts. Punctuation and hyphens count as spaces, on both sides.
fn says(text: &str, phrases: &[&str]) -> bool {
    let words = |s: &str| {
        let s: String = s.to_lowercase().replace('’', "'").chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
        format!(" {} ", s.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let t = words(text);
    phrases.iter().any(|p| t.contains(&words(p)))
}

/// The nudge state of one recording: when the last one showed, and which showed.
#[derive(Default)]
pub struct Coach {
    rules: Rules,
    last_shown_ms: Option<u64>,
    shown: HashSet<&'static str>,
    /// When each kind last showed (talk ratio and monologue may come back).
    last_by_kind: std::collections::HashMap<&'static str, u64>,
    /// "I don't know" lines already nudged.
    dont_know_lines: HashSet<u64>,
}

impl Coach {
    pub fn with_rules(rules: Rules) -> Self {
        Coach { rules, ..Default::default() }
    }

    /// The next nudge to show now, if any.
    pub fn check(&mut self, s: &Snapshot) -> Option<Nudge> {
        if self.last_shown_ms.is_some_and(|t| s.now_ms < t + GAP_MS) {
            return None;
        }
        let nudge = self.find(s)?;
        let key = nudge.key();
        self.last_shown_ms = Some(s.now_ms);
        self.shown.insert(key);
        self.last_by_kind.insert(key, s.now_ms);
        Some(nudge)
    }

    fn may(&self, key: &'static str, again_after_ms: Option<u64>, now: u64) -> bool {
        match (self.last_by_kind.get(key), again_after_ms) {
            (None, _) => true,
            (Some(t), Some(after)) => now >= t + after,
            (Some(_), None) => false,
        }
    }

    fn find(&mut self, s: &Snapshot) -> Option<Nudge> {
        // Time-boxed ones first: they can't wait.
        if let Some(left) = s.minutes_left {
            let r = self.rules;
            if r.required_open.on && left <= r.required_open.threshold as u64 && left > 0 && !s.required_open.is_empty() && self.may("required_open", None, s.now_ms) {
                return Some(Nudge::RequiredOpen { minutes_left: left, items: s.required_open.iter().take(3).cloned().collect() });
            }
            if r.next_step.on && left <= r.next_step.threshold as u64 && left > 0 && !s.lines.iter().any(|l| says(&l.text, NEXT_STEP)) && self.may("next_step", None, s.now_ms) {
                return Some(Nudge::NextStep { minutes_left: left });
            }
        }
        if s.listen_only {
            return None;
        }
        // "I don't know" in the last minute, with no offer to follow up in the 20 s after it.
        let dont_know = s.lines.iter().rev().take_while(|l| l.end_ms + 60_000 >= s.now_ms).find(|l| l.speaker == Speaker::Me && says(&l.text, DONT_KNOW));
        if let Some(l) = dont_know.filter(|_| self.rules.dont_know.on) {
            let settled = s.now_ms >= l.end_ms + 20_000;
            let offered = s.lines.iter().any(|m| m.speaker == Speaker::Me && m.start_ms >= l.start_ms && m.start_ms <= l.end_ms + 20_000 && says(&m.text, FOLLOW_UP));
            if settled && !offered && !self.dont_know_lines.contains(&l.id) {
                self.dont_know_lines.insert(l.id);
                return Some(Nudge::DontKnow);
            }
        }
        // A monologue: the rep's lines since the client last spoke cover 2 minutes, up to now.
        let since_client: Vec<&TranscriptLine> = s.lines.iter().rev().take_while(|l| l.speaker == Speaker::Me).collect();
        if let (Some(last), Some(first)) = (since_client.first(), since_client.last()) {
            let span = last.end_ms.saturating_sub(first.start_ms);
            if self.rules.monologue.on && span >= self.rules.monologue.threshold as u64 * 60_000 && s.now_ms <= last.end_ms + 10_000 && self.may("monologue", Some(5 * 60_000), s.now_ms) {
                return Some(Nudge::Monologue { minutes: span / 60_000 });
            }
        }
        // Talk ratio over the last 10 minutes, from 5 minutes into the call.
        if self.rules.talk_ratio.on && s.now_ms >= 5 * 60_000 {
            let from = s.now_ms.saturating_sub(10 * 60_000);
            let (mut me, mut client) = (0u64, 0u64);
            for l in s.lines.iter().filter(|l| l.end_ms >= from) {
                let d = l.end_ms.saturating_sub(l.start_ms.max(from));
                if l.speaker == Speaker::Me {
                    me += d
                } else {
                    client += d
                }
            }
            let total = me + client;
            if total >= 120_000 && me as f64 / total as f64 >= self.rules.talk_ratio.threshold as f64 / 100.0 && self.may("talk_ratio", Some(10 * 60_000), s.now_ms) {
                return Some(Nudge::TalkRatio { pct: ((me * 100) / total) as u32 });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_match_whole_words_only() {
        assert!(says("No lo sé.", DONT_KNOW));
        assert!(says("Let's book a follow-up call.", NEXT_STEP));
        assert!(says("Hablamos de los próximos pasos.", NEXT_STEP));
        assert!(!says("We need to determine the scope.", NEXT_STEP));
        assert!(!says("It's an industrial setup on autopilot.", NEXT_STEP));
        assert!(says("We could run a pilot.", NEXT_STEP));
    }

    fn line(id: u64, speaker: Speaker, start: u64, end: u64, text: &str) -> TranscriptLine {
        TranscriptLine { id, speaker, text: text.into(), start_ms: start, end_ms: end, latency_ms: 0, partial: false, voice: None, voice_pending: false, voice_update: false, voice_fixed: false, voice_shares: Vec::new() }
    }

    fn snap<'a>(lines: &'a [TranscriptLine], now: u64) -> Snapshot<'a> {
        Snapshot { lines, now_ms: now, listen_only: false, minutes_left: None, required_open: vec![] }
    }

    #[test]
    fn monologue_then_quiet_for_three_minutes() {
        let lines = vec![line(1, Speaker::Client, 0, 5_000, "Show us the dashboard?"), line(2, Speaker::Me, 6_000, 70_000, "So here…"), line(3, Speaker::Me, 71_000, 130_000, "and then…")];
        let mut c = Coach::with_rules(Rules::default());
        assert_eq!(c.check(&snap(&lines, 132_000)), Some(Nudge::Monologue { minutes: 2 }));
        assert_eq!(c.check(&snap(&lines, 140_000)), None, "one every 3 minutes");
    }

    #[test]
    fn dont_know_without_a_follow_up() {
        let lines = vec![line(1, Speaker::Client, 0, 3_000, "Do you support Gerrit?"), line(2, Speaker::Me, 4_000, 6_000, "Hmm, I don't know.")];
        let mut c = Coach::with_rules(Rules::default());
        assert_eq!(c.check(&snap(&lines, 10_000)), None, "wait 20 s for an offer");
        assert_eq!(c.check(&snap(&lines, 30_000)), Some(Nudge::DontKnow));
        let offered = vec![lines[0].clone(), lines[1].clone(), line(3, Speaker::Me, 7_000, 9_000, "Let me check and get back to you.")];
        assert_eq!(Coach::with_rules(Rules::default()).check(&snap(&offered, 30_000)), None);
    }

    #[test]
    fn talk_ratio_after_five_minutes() {
        let lines = vec![line(1, Speaker::Client, 0, 30_000, "Tell us about it."), line(2, Speaker::Me, 31_000, 200_000, "So…"), line(3, Speaker::Client, 200_000, 210_000, "Ok."), line(4, Speaker::Me, 211_000, 300_000, "And…")];
        let mut c = Coach::with_rules(Rules::default());
        match c.check(&snap(&lines, 320_000)) {
            Some(Nudge::TalkRatio { pct }) => assert!(pct >= 80),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rules_switch_nudges_off_and_move_thresholds() {
        let lines = vec![line(1, Speaker::Client, 0, 5_000, "Go on?"), line(2, Speaker::Me, 6_000, 100_000, "So…")];
        let mut r = Rules::default();
        assert_eq!(Coach::with_rules(r).check(&snap(&lines, 101_000)), None, "94 s is under 2 minutes");
        r.monologue.threshold = 1;
        assert_eq!(Coach::with_rules(r).check(&snap(&lines, 101_000)), Some(Nudge::Monologue { minutes: 1 }));
        r.monologue.on = false;
        assert_eq!(Coach::with_rules(r).check(&snap(&lines, 101_000)), None);
    }

    #[test]
    fn the_persons_rules_else_apartees() {
        let mut mine = Rules::default();
        mine.talk_ratio.threshold = 85;
        assert_eq!(effective(Some(mine)).talk_ratio.threshold, 85);
        assert_eq!(effective(None), Rules::default());
        let mut wild = Rules::default();
        wild.talk_ratio.threshold = 300;
        assert_eq!(wild.clamped().talk_ratio.threshold, 90);
    }

    #[test]
    fn time_left_from_the_calendar() {
        let lines = vec![line(1, Speaker::Client, 0, 3_000, "Great demo.")];
        let mut s = snap(&lines, 50 * 60_000);
        s.minutes_left = Some(8);
        s.required_open = vec!["Budget".into()];
        let mut c = Coach::with_rules(Rules::default());
        assert_eq!(c.check(&s), Some(Nudge::RequiredOpen { minutes_left: 8, items: vec!["Budget".into()] }));
        s.now_ms += 4 * 60_000;
        s.minutes_left = Some(4);
        assert_eq!(c.check(&s), Some(Nudge::NextStep { minutes_left: 4 }));
    }
}
