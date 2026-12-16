//! Battlecards that pop up on their own: when a competitor or a classic
//! objection is said on the call, the matching card from a battlecards file is
//! shown at once. Local and instant, no AI call.
//!
//! Cards come from knowledge files named like *battlecard*, *competitor*,
//! *objection* (or the French *concurrent*): every heading is a card. A card
//! triggers on its heading ("Snyk") and on the words of an optional
//! `Triggers: snyk code, snyk open source` line (or `Déclencheurs :`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::Serialize;

/// The same card is not shown again for this long.
const COOLDOWN: Duration = Duration::from_secs(180);
const BODY_MAX_CHARS: usize = 700;
const FILE_HINTS: [&str; 6] = ["battlecard", "battle-card", "battle card", "competitor", "objection", "concurren"];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Card {
    pub title: String,
    /// The card text (shortened), as written.
    pub body: String,
    pub file: String,
    /// What was said that matched.
    #[serde(default)]
    pub matched: String,
    #[serde(default)]
    pub at_ms: u64,
}

struct Entry {
    card: Card,
    triggers: Vec<String>,
}

#[derive(Default)]
pub struct Deck {
    entries: Vec<Entry>,
    last_shown: HashMap<usize, Instant>,
}

pub fn is_battlecard_file(file_name: &str) -> bool {
    let n = file_name.to_lowercase();
    FILE_HINTS.iter().any(|h| n.contains(h))
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '+' || c == '#' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Heading text as a trigger: "Snyk", "Too expensive"; "vs Snyk" / "Snyk vs us" keep the name.
fn heading_triggers(heading: &str) -> Vec<String> {
    let h = heading.trim();
    let lower = h.to_lowercase();
    let mut out = Vec::new();
    for part in lower.split(&['/', ',', '|', '(', ')'][..]) {
        let mut p = part.trim();
        for prefix in ["vs.", "vs ", "versus ", "against ", "objection:", "objection :", "competitor:", "concurrent :"] {
            if let Some(rest) = p.strip_prefix(prefix) {
                p = rest.trim();
            }
        }
        // "Snyk vs NX": the competitor is the first name.
        if let Some((first, _)) = p.split_once(" vs") {
            p = first.trim();
        }
        let n = normalize(p.trim_matches(|c: char| c == '"' || c == '«' || c == '»' || c == '“' || c == '”'));
        if n.chars().count() >= 3 {
            out.push(n);
        }
    }
    out
}

impl Deck {
    /// Build from knowledge files (name, Markdown).
    pub fn from_files(files: &[(String, String)]) -> Self {
        let mut entries = Vec::new();
        for (name, text) in files.iter().filter(|(n, _)| is_battlecard_file(n)) {
            let mut current: Option<(String, Vec<String>)> = None;
            let push = |cur: Option<(String, Vec<String>)>, entries: &mut Vec<Entry>| {
                let Some((title, lines)) = cur else { return };
                let mut triggers = heading_triggers(&title);
                let mut body = Vec::new();
                for l in lines {
                    let t = l.trim();
                    let lower = t.to_lowercase();
                    let explicit = ["triggers:", "trigger:", "déclencheurs :", "déclencheurs:", "keywords:", "mots-clés :"]
                        .iter()
                        .find_map(|p| lower.strip_prefix(p).map(|r| r.to_string()));
                    match explicit {
                        Some(list) => triggers.extend(list.split(&[',', ';'][..]).map(normalize).filter(|w| w.chars().count() >= 2)),
                        None if !t.is_empty() => body.push(l.trim_end().to_string()),
                        None => {}
                    }
                }
                let mut body = body.join("\n");
                if body.chars().count() > BODY_MAX_CHARS {
                    body = body.chars().take(BODY_MAX_CHARS).collect::<String>() + "…";
                }
                triggers.sort();
                triggers.dedup();
                if !body.is_empty() && !triggers.is_empty() {
                    entries.push(Entry { card: Card { title, body, file: name.clone(), matched: String::new(), at_ms: 0 }, triggers });
                }
            };
            for line in text.lines() {
                let t = line.trim_start();
                let level = t.chars().take_while(|c| *c == '#').count();
                if level > 0 && t[level..].starts_with(' ') {
                    // A top heading naming the whole file ("# Battlecards") is not a card.
                    let title = t[level..].trim().to_string();
                    push(current.take(), &mut entries);
                    if level == 1 && is_battlecard_file(&title) {
                        continue;
                    }
                    current = Some((title, Vec::new()));
                } else if let Some((_, lines)) = current.as_mut() {
                    lines.push(line.to_string());
                }
            }
            push(current.take(), &mut entries);
        }
        Self { entries, last_shown: HashMap::new() }
    }

    /// The cards about these names (competitors mentioned on earlier calls).
    pub fn for_names(&self, names: &[String]) -> Vec<Card> {
        let names: Vec<String> = names.iter().map(|n| normalize(n)).filter(|n| !n.is_empty()).collect();
        let hit = |t: &str| {
            names.iter().any(|n| {
                n == t || (t.chars().count() >= 3 && format!(" {n} ").contains(&format!(" {t} "))) || (n.chars().count() >= 3 && format!(" {t} ").contains(&format!(" {n} ")))
            })
        };
        self.entries.iter().filter(|e| e.triggers.iter().any(|t| hit(t))).map(|e| e.card.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The names the cards are about, as written ("Snyk", "Checkmarx"), for the glossary.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.entries {
            for part in e.card.title.split(&['/', ',', '|', '(', ')'][..]) {
                let mut p = part.trim();
                for prefix in ["vs.", "vs ", "Vs ", "VS ", "versus ", "against ", "Versus ", "Against "] {
                    if let Some(rest) = p.strip_prefix(prefix) {
                        p = rest.trim();
                    }
                }
                if let Some((first, _)) = p.split_once(" vs") {
                    p = first.trim();
                }
                if let Some(n) = crate::glossary::name_in(p) {
                    if !out.contains(&n) {
                        out.push(n);
                    }
                }
            }
        }
        out
    }

    /// Cards matching something said, ignoring the cooldown (the quick prompts, card 5.3).
    pub fn matching(&self, text: &str) -> Vec<Card> {
        let said = format!(" {} ", normalize(text));
        self.entries
            .iter()
            .filter_map(|e| e.triggers.iter().find(|t| said.contains(&format!(" {t} "))).map(|hit| Card { matched: hit.clone(), ..e.card.clone() }))
            .collect()
    }

    /// Cards triggered by something said (each at most once per cooldown).
    pub fn check(&mut self, text: &str, at_ms: u64, now: Instant) -> Vec<Card> {
        let said = format!(" {} ", normalize(text));
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            let Some(hit) = e.triggers.iter().find(|t| said.contains(&format!(" {t} "))) else { continue };
            if self.last_shown.get(&i).is_some_and(|t| now.duration_since(*t) < COOLDOWN) {
                continue;
            }
            self.last_shown.insert(i, now);
            let mut c = e.card.clone();
            c.matched = hit.clone();
            c.at_ms = at_ms;
            out.push(c);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# Battlecards\n\n## Snyk\nTriggers: snyk code, snyk open source\n- They scan code; we add pipeline and cloud context.\n- Trap: don't claim we replace their SCA on day one.\n\n## \"Too expensive\"\nTriggers: trop cher, budget is tight\n- Ask what it costs them today when a leak happens.\n\n## Wiz vs NX\n- Cloud first; we start from code.\n\n## Empty card\n";

    #[test]
    fn cards_are_read_from_battlecard_files_only() {
        let deck = Deck::from_files(&[("battlecards.md".into(), FILE.into()), ("nx-docs.md".into(), "## Snyk\n- not a card".into())]);
        assert_eq!(deck.len(), 3, "the empty card and other files are skipped");
    }

    #[test]
    fn spoken_names_and_objections_trigger_once_per_cooldown() {
        let mut deck = Deck::from_files(&[("Competitors.md".into(), FILE.into())]);
        let t0 = Instant::now();
        let hits = deck.check("We already use Snyk for SCA.", 1_000, t0);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Snyk");
        assert!(hits[0].body.contains("pipeline and cloud context"));
        assert!(deck.check("Snyk again", 2_000, t0 + Duration::from_secs(10)).is_empty(), "cooldown");
        assert_eq!(deck.check("Snyk again", 3_000, t0 + COOLDOWN).len(), 1);
        assert_eq!(deck.check("Honestly it's too expensive for us", 4_000, t0)[0].title, "\"Too expensive\"");
        assert_eq!(deck.check("C'est trop cher.", 5_000, t0 + COOLDOWN * 2).len(), 1, "French trigger");
        assert_eq!(deck.check("We looked at Wiz last year", 6_000, t0)[0].title, "Wiz vs NX");
        assert!(deck.check("Snykers unite", 7_000, t0 + COOLDOWN * 3).is_empty(), "whole words only");
    }
}
