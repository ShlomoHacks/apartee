//! Recording consent (build plan, list 1).
//!
//! When a recording starts, the copilot shows a reminder: a line to say and a
//! notice to paste in the meeting chat (cards 1.1, 1.3). Each recording keeps
//! when it was shown, the wording's version and what the rep did (card 1.2).
//!
//! When it shows (card 1.4): "every_call" (default), "external_only" (only
//! calls with someone outside the company; every call until the calendar is
//! connected, list 6) or "off", chosen in Settings → Calls.

use std::path::Path;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

const PREFS_FILE: &str = "calls.json";
/// Apartee's wording, translated below. "apartee-2" since 0.1.50 (decision D7): the wording says AI and transcribed, which "note-taking
/// assistant" (apartee-1) didn't, for all-party-consent states and GDPR transparency.
pub const DEFAULT_VERSION: &str = "apartee-2";
pub const MODES: &[&str] = &["every_call", "external_only", "off"];

/// The person's choice in Settings → Calls (None: every call).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    #[serde(default)]
    pub consent: Option<String>,
}

pub fn load_prefs(dir: &Path) -> Prefs {
    std::fs::read(dir.join(PREFS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_mode(dir: &Path, mode: &str) -> Result<()> {
    if !MODES.contains(&mode) {
        bail!("unknown consent setting {mode}");
    }
    let mut p = load_prefs(dir);
    p.consent = Some(mode.to_string());
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(PREFS_FILE), serde_json::to_vec_pretty(&p)?)?;
    Ok(())
}

/// The setting in use.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Setting {
    pub mode: String,
}

pub fn setting(prefs: &Prefs) -> Setting {
    let mode = prefs.consent.clone().filter(|m| MODES.contains(&m.as_str())).unwrap_or_else(|| "every_call".into());
    Setting { mode }
}

/// The card shown at the top of the copilot.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Card {
    pub line: String,
    pub notice: String,
    pub version: String,
    /// The copilot's answers wait until the rep presses Done or Copy notice.
    pub required: bool,
}

/// Apartee's line and chat notice in the call's language (English when not translated).
fn default_wording(language: &str) -> (&'static str, &'static str) {
    match language.split('-').next().unwrap_or("en") {
        "fr" => (
            "Cet appel est transcrit par un assistant IA qui m'aide à répondre à vos questions. Cela convient à tout le monde ?",
            "Cet appel est transcrit par un assistant IA qui aide à répondre à vos questions. Dites-moi si vous préférez qu'il soit désactivé.",
        ),
        "es" => (
            "Esta llamada la transcribe un asistente de IA que me ayuda a responder sus preguntas. ¿Les parece bien a todos?",
            "Esta llamada la transcribe un asistente de IA que ayuda a responder sus preguntas. Díganme si prefieren que lo desactive.",
        ),
        _ => (
            "This call is transcribed by an AI assistant to help me answer your questions. OK with everyone?",
            "This call is transcribed by an AI assistant that helps answer your questions. Tell me if you'd prefer it off.",
        ),
    }
}

/// The card for a new recording, or None when the reminder is off.
/// "external_only" shows on every call until Apartee knows the attendees (calendar, list 6).
pub fn card_for(setting: &Setting, language: &str) -> Option<Card> {
    if setting.mode == "off" {
        return None;
    }
    let (line, notice) = default_wording(language);
    Some(Card { line: line.to_string(), notice: notice.to_string(), version: DEFAULT_VERSION.into(), required: false })
}

/// What a recording keeps (card 1.2): never the wording itself, only its version.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Log {
    /// When the reminder was shown (ms since 1970).
    pub shown_at: u64,
    pub version: String,
    /// "done", "copied" (the chat notice) or "auto" (closed by the first answer); None: nothing yet.
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub acted_at: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_person_chooses() {
        assert_eq!(setting(&Prefs::default()).mode, "every_call");
        assert_eq!(setting(&Prefs { consent: Some("off".into()) }).mode, "off");
        assert_eq!(setting(&Prefs { consent: Some("sometimes".into()) }).mode, "every_call");
    }

    #[test]
    fn card_in_the_call_language() {
        let s = setting(&Prefs::default());
        let fr = card_for(&s, "fr").unwrap();
        assert!(fr.line.starts_with("Cet appel est transcrit par un assistant IA"));
        assert_eq!(fr.version, DEFAULT_VERSION);
        assert!(!fr.required);
        assert!(card_for(&s, "ja").unwrap().line.starts_with("This call is transcribed by an AI assistant"));
        assert!(card_for(&setting(&Prefs { consent: Some("off".into()) }), "en").is_none());
    }

    #[test]
    fn prefs_round_trip_and_reject_unknown_modes() {
        let dir = std::env::temp_dir().join("apartee-consent-prefs");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_prefs(&dir), Prefs::default());
        save_mode(&dir, "external_only").unwrap();
        assert_eq!(load_prefs(&dir).consent.as_deref(), Some("external_only"));
        assert!(save_mode(&dir, "sometimes").is_err());
    }
}
