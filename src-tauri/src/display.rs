//! What the copilot shows by itself during a call (Settings → Answers → "During a call"),
//! and how it shows a saved answer: word for word in full, or (the default) word for word
//! only when short enough to read at a glance.
//! Experienced reps want answers only when they ask ("Ask about the last minute"), and may
//! still want battlecards to appear on their own. Whatever is chosen, anything the rep asks
//! for always shows: the last-minute answer, the Ask box and the quick prompts.
//!
//! The choice is in prefs.json; a switch never touched follows Apartee's default. The choice
//! in force is mirrored here, so a change applies from the next card of a call already running.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

static ANSWERS: AtomicBool = AtomicBool::new(true);
static BATTLECARDS: AtomicBool = AtomicBool::new(true);
static EXACT: AtomicBool = AtomicBool::new(false);

/// What shows by itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Shows {
    /// Answers to the prospect's questions appear by themselves.
    pub answers: bool,
    /// Battlecards appear when their trigger is said.
    pub battlecards: bool,
    /// A saved answer shows exactly as written, however long; false: word for word only up
    /// to `copilot::APPROVED_VERBATIM_CHARS`, else the AI's wording (founder, 22 Nov 2026).
    pub exact: bool,
}

impl Default for Shows {
    fn default() -> Self {
        Shows { answers: true, battlecards: true, exact: false }
    }
}

/// The choice for each switch: None for one never touched.
type Personal = (Option<bool>, Option<bool>, Option<bool>);

fn personal(dir: &Path) -> Personal {
    let p = crate::shortcut::load_prefs(dir);
    (p.show_answers, p.show_battlecards, p.saved_answers_exact)
}

/// The choice in force: the rep's own for each switch they set, else Apartee's.
pub fn effective(personal: Personal) -> Shows {
    let start = Shows::default();
    Shows {
        answers: personal.0.unwrap_or(start.answers),
        battlecards: personal.1.unwrap_or(start.battlecards),
        exact: personal.2.unwrap_or(start.exact),
    }
}

/// Work out the choice in force and keep it (at each call start, and when Settings opens
/// or changes it).
pub fn load(dir: &Path) -> Shows {
    let shows = effective(personal(dir));
    ANSWERS.store(shows.answers, Ordering::Relaxed);
    BATTLECARDS.store(shows.battlecards, Ordering::Relaxed);
    EXACT.store(shows.exact, Ordering::Relaxed);
    shows
}

pub fn now() -> Shows {
    Shows { answers: ANSWERS.load(Ordering::Relaxed), battlecards: BATTLECARDS.load(Ordering::Relaxed), exact: EXACT.load(Ordering::Relaxed) }
}

/// Save one switch ("answers", "battlecards" or "exact"); it applies at once.
pub fn set(dir: &Path, key: &str, on: bool) -> anyhow::Result<Shows> {
    let mut p = crate::shortcut::load_prefs(dir);
    match key {
        "answers" => p.show_answers = Some(on),
        "battlecards" => p.show_battlecards = Some(on),
        "exact" => p.saved_answers_exact = Some(on),
        other => anyhow::bail!("unknown switch: {other}"),
    }
    crate::shortcut::save_prefs(dir, &p)?;
    Ok(load(dir))
}

/// Is this card kept from the screen? Only an answer the copilot gave on its own, when
/// answers are on request. What the rep asked for always shows.
pub fn holds(shows: Shows, on_demand: bool) -> bool {
    !shows.answers && !on_demand
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows(answers: bool, battlecards: bool) -> Shows {
        Shows { answers, battlecards, exact: false }
    }

    #[test]
    fn only_unasked_answers_are_held() {
        let all = shows(true, true);
        let on_request = shows(false, true);
        assert!(!holds(all, false));
        assert!(!holds(all, true));
        assert!(holds(on_request, false), "an answer nobody asked for stays off the screen");
        assert!(!holds(on_request, true), "the last-minute answer always shows");
    }

    #[test]
    fn the_reps_own_choice_then_apartees() {
        assert_eq!(effective((None, None, None)), shows(true, true));
        assert_eq!(effective((Some(false), None, None)), shows(false, true));
        assert!(!Shows::default().exact, "saved answers in full: off by default");
        assert!(effective((None, None, Some(true))).exact);
    }

    #[test]
    fn the_choice_is_saved_and_0_1_32_files_are_read() {
        let dir = std::env::temp_dir().join(format!("apartee-display-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 0.1.32 wrote both switches whenever any preference was saved: only "off" was a choice.
        std::fs::write(dir.join("prefs.json"), br#"{"ui_language":"en","auto_answers":false,"auto_battlecards":true}"#).unwrap();
        assert_eq!(personal(&dir), (Some(false), None, None));
        assert_eq!(set(&dir, "battlecards", false).unwrap(), shows(false, false));
        assert_eq!(personal(&dir), (Some(false), Some(false), None));
        assert!(set(&dir, "nudges", false).is_err());
        set(&dir, "answers", true).unwrap();
        set(&dir, "battlecards", true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
