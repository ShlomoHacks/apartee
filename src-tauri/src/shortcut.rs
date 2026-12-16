//! The global shortcuts ("help me now", "bookmark this moment", "show or
//! collapse the copilot"): stored in
//! prefs.json, changeable in Settings.
//! Shortcuts are accelerator strings such as "Control+Shift+Space" or "Super+Alt+KeyH".

use std::path::Path;
use std::str::FromStr;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

pub const DEFAULT: &str = "Control+Shift+Space";
pub const BOOKMARK_DEFAULT: &str = "Control+Shift+KeyB";
pub const COPILOT_DEFAULT: &str = "Control+Shift+KeyC";

/// Which global shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    Help,
    Bookmark,
    /// Show the floating copilot, or collapse/expand it.
    Copilot,
}

impl Which {
    pub fn default_accel(self) -> &'static str {
        match self {
            Which::Help => DEFAULT,
            Which::Bookmark => BOOKMARK_DEFAULT,
            Which::Copilot => COPILOT_DEFAULT,
        }
    }
    const ALL: [Which; 3] = [Which::Help, Which::Bookmark, Which::Copilot];
    fn others(self) -> impl Iterator<Item = Which> {
        Self::ALL.into_iter().filter(move |w| *w != self)
    }
}

/// App preferences in prefs.json (the shortcut, and speaker separation on/off).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    #[serde(default = "default_shortcut")]
    pub help_shortcut: String,
    /// Bookmark the current moment of a recording.
    #[serde(default = "default_bookmark")]
    pub bookmark_shortcut: String,
    /// Show the floating copilot, or collapse/expand it.
    #[serde(default = "default_copilot")]
    pub copilot_shortcut: String,
    #[serde(default = "yes")]
    pub speaker_separation: bool,
    /// Meaning-based knowledge search (when its model is installed).
    #[serde(default = "yes")]
    pub semantic_search: bool,
    /// The copilot sends one request per prospect turn, not one per finished line
    /// (CTO audit, 17 Nov 2026). Off unless set by hand in prefs.json: no control in Settings yet.
    #[serde(default)]
    pub copilot_turns: bool,
    /// A second, thinking request beside each question request catches what the quick one
    /// missed (CTO audit, 17 Nov 2026). Off unless set by hand in prefs.json; only Claude
    /// thinks on request.
    #[serde(default)]
    pub copilot_second_pass: bool,
    /// The copilot's cited mode: numbered sources, and a sentence that cites none is left out
    /// (CTO audit and committee build item 1). Off by default; Settings → Answers → During a
    /// call → Only answers with a source (web app audit 1.9), while it is measured on real calls.
    #[serde(default)]
    pub copilot_citations: bool,
    /// After each call, every answer card is checked against the knowledge with thinking
    /// on (answer_check.rs, about a cent or two a call). On unless switched off by hand in prefs.json.
    #[serde(default = "yes")]
    pub check_answers: bool,
    /// When the knowledge is indexed, the AI writes the questions each section answers
    /// (asks.rs: a few cents once, then only for sections that change). Off unless set by
    /// hand in prefs.json: measured, promising on call-like questions, not yet through the gate.
    #[serde(default)]
    pub section_questions: bool,
    /// Answers appear by themselves during a call; false: only when the rep asks. None: the
    /// rep never chose, so Apartee's default applies (display.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_answers: Option<bool>,
    /// Battlecards appear by themselves when their trigger is said. None: never chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_battlecards: Option<bool>,
    /// A saved answer shows exactly as written, however long. None: never chosen (display.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_answers_exact: Option<bool>,
    /// 0.1.32's names for the two switches above, read once and not written again. That
    /// version wrote `true` whenever any preference was saved, so only `false` was a choice.
    #[serde(default = "yes", skip_serializing)]
    auto_answers: bool,
    #[serde(default = "yes", skip_serializing)]
    auto_battlecards: bool,
    /// Interface language: "en", "fr" or "es" (the menu bar follows it).
    #[serde(default = "english")]
    pub ui_language: String,
}

fn english() -> String {
    "en".into()
}

fn yes() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            help_shortcut: default_shortcut(),
            bookmark_shortcut: default_bookmark(),
            copilot_shortcut: default_copilot(),
            speaker_separation: true, semantic_search: true, copilot_turns: false, copilot_second_pass: false, copilot_citations: false, check_answers: true, section_questions: false, show_answers: None, show_battlecards: None, saved_answers_exact: None, auto_answers: true, auto_battlecards: true, ui_language: english() }
    }
}

pub fn load_prefs(dir: &Path) -> Prefs {
    let mut p: Prefs = std::fs::read(dir.join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // An interface language the app no longer has (German) is English.
    p.ui_language = crate::supported_language(&p.ui_language);
    // 0.1.32's switches: "off" was the rep's choice.
    if !p.auto_answers && p.show_answers.is_none() {
        p.show_answers = Some(false);
    }
    if !p.auto_battlecards && p.show_battlecards.is_none() {
        p.show_battlecards = Some(false);
    }
    p
}

pub fn save_prefs(dir: &Path, prefs: &Prefs) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("prefs.json"), serde_json::to_vec_pretty(prefs)?)?;
    Ok(())
}

fn default_shortcut() -> String {
    DEFAULT.into()
}

fn default_bookmark() -> String {
    BOOKMARK_DEFAULT.into()
}

fn default_copilot() -> String {
    COPILOT_DEFAULT.into()
}

/// The "help me now" shortcut.
pub fn load(dir: &Path) -> String {
    load_which(dir, Which::Help)
}

pub fn load_which(dir: &Path, which: Which) -> String {
    let p = load_prefs(dir);
    let saved = match which {
        Which::Help => p.help_shortcut,
        Which::Bookmark => p.bookmark_shortcut,
        Which::Copilot => p.copilot_shortcut,
    };
    Some(saved).filter(|s| validate(s).is_ok()).unwrap_or_else(|| which.default_accel().into())
}

#[cfg(test)]
fn save(dir: &Path, accel: &str) -> Result<()> {
    save_which(dir, Which::Help, accel)
}

fn save_which(dir: &Path, which: Which, accel: &str) -> Result<()> {
    let mut p = load_prefs(dir);
    match which {
        Which::Help => p.help_shortcut = accel.into(),
        Which::Bookmark => p.bookmark_shortcut = accel.into(),
        Which::Copilot => p.copilot_shortcut = accel.into(),
    }
    save_prefs(dir, &p)
}

/// Earlier / later answer in the copilot (build plan, card 3.4): fixed keys,
/// registered only while a recording runs, so they're never taken from other
/// apps otherwise.
pub const ANSWER_OLDER: &str = "Control+Shift+ArrowLeft";
pub const ANSWER_NEWER: &str = "Control+Shift+ArrowRight";

/// "older" or "newer" when the shortcut is one of the answer keys.
pub fn answer_nav(pressed: &Shortcut) -> Option<&'static str> {
    [(ANSWER_OLDER, "older"), (ANSWER_NEWER, "newer")]
        .into_iter()
        .find(|(accel, _)| validate(accel).is_ok_and(|s| s.id() == pressed.id()))
        .map(|(_, dir)| dir)
}

/// ⌃⌥⇧ + arrows move the copilot, ⌃⌥⇧0 puts it back (build plan, card 4.6):
/// (accelerator, dx, dy, reset). Registered only while recording, like the answer keys.
pub const MOVE_KEYS: &[(&str, f64, f64, bool)] = &[
    ("Control+Alt+Shift+ArrowLeft", -1.0, 0.0, false),
    ("Control+Alt+Shift+ArrowRight", 1.0, 0.0, false),
    ("Control+Alt+Shift+ArrowUp", 0.0, -1.0, false),
    ("Control+Alt+Shift+ArrowDown", 0.0, 1.0, false),
    ("Control+Alt+Shift+Digit0", 0.0, 0.0, true),
];

/// ⌃⇧A: type a question in the copilot (build plan, card 5.2). Only while recording.
pub const ASK_KEY: &str = "Control+Shift+KeyA";

pub fn is_ask_key(pressed: &Shortcut) -> bool {
    validate(ASK_KEY).is_ok_and(|s| s.id() == pressed.id())
}

/// ⌃⇧N: the copilot's notes, to type during the call. Only while recording.
pub const NOTES_KEY: &str = "Control+Shift+KeyN";

pub fn is_notes_key(pressed: &Shortcut) -> bool {
    validate(NOTES_KEY).is_ok_and(|s| s.id() == pressed.id())
}

/// (dx, dy, reset) when the shortcut is one of the move keys.
pub fn move_key(pressed: &Shortcut) -> Option<(f64, f64, bool)> {
    MOVE_KEYS.iter().find(|(accel, ..)| validate(accel).is_ok_and(|s| s.id() == pressed.id())).map(|(_, dx, dy, r)| (*dx, *dy, *r))
}

/// Take the answer and move keys while recording, give them back afterwards.
pub fn set_answer_keys(app: &AppHandle, on: bool) {
    let gs = app.global_shortcut();
    for accel in [ANSWER_OLDER, ANSWER_NEWER, ASK_KEY, NOTES_KEY].into_iter().chain(MOVE_KEYS.iter().map(|(a, ..)| *a)) {
        let Ok(s) = validate(accel) else { continue };
        let r = if on { gs.register(s).map_err(|e| e.to_string()) } else { gs.unregister(s).map_err(|e| e.to_string()) };
        if let Err(e) = r {
            log::info!("answer key {accel}: {e}");
        }
    }
}

/// Which shortcut was pressed.
pub fn which_pressed(dir: &Path, pressed: &Shortcut) -> Which {
    for which in [Which::Bookmark, Which::Copilot] {
        if validate(&load_which(dir, which)).map(|s| s.id() == pressed.id()).unwrap_or(false) {
            return which;
        }
    }
    Which::Help
}

const MODIFIERS: [&str; 4] = ["Control", "Alt", "Shift", "Super"];

/// Check an accelerator: it must parse, and (except F-keys) include a modifier,
/// so a plain letter is never stolen from every app.
pub fn validate(accel: &str) -> Result<Shortcut> {
    let parts: Vec<&str> = accel.split('+').map(str::trim).collect();
    let key = parts.last().copied().unwrap_or("");
    let has_modifier = parts[..parts.len().saturating_sub(1)].iter().any(|p| MODIFIERS.contains(p));
    let is_function_key = key.len() >= 2 && key.starts_with('F') && key[1..].chars().all(|c| c.is_ascii_digit());
    if key.is_empty() || MODIFIERS.contains(&key) {
        bail!("press a key together with the modifiers");
    }
    if !has_modifier && !is_function_key {
        bail!("use at least one of ⌃ ⌥ ⇧ ⌘ with the key");
    }
    Shortcut::from_str(accel).map_err(|e| anyhow!("not a valid shortcut ({e})"))
}

/// Human label in macOS style: "Control+Shift+Space" -> "⌃⇧Space".
pub fn label(accel: &str) -> String {
    let mut mods = String::new();
    let mut key = String::new();
    for p in accel.split('+').map(str::trim) {
        match p {
            "Control" => mods.push('⌃'),
            "Alt" => mods.push('⌥'),
            "Shift" => mods.push('⇧'),
            "Super" => mods.push('⌘'),
            other => {
                key = match other {
                    k if k.starts_with("Key") && k.len() == 4 => k[3..].to_string(),
                    k if k.starts_with("Digit") && k.len() == 6 => k[5..].to_string(),
                    "ArrowUp" => "↑".into(),
                    "ArrowDown" => "↓".into(),
                    "ArrowLeft" => "←".into(),
                    "ArrowRight" => "→".into(),
                    "Enter" => "↩".into(),
                    "Backspace" => "⌫".into(),
                    "Escape" => "Esc".into(),
                    "Comma" => ",".into(),
                    "Period" => ".".into(),
                    "Slash" => "/".into(),
                    "Semicolon" => ";".into(),
                    "Quote" => "'".into(),
                    "BracketLeft" => "[".into(),
                    "BracketRight" => "]".into(),
                    "Backslash" => "\\".into(),
                    "Minus" => "-".into(),
                    "Equal" => "=".into(),
                    "Backquote" => "`".into(),
                    k => k.to_string(),
                }
            }
        }
    }
    format!("{mods}{key}")
}

/// Register the saved shortcuts at startup.
pub fn register_saved(app: &AppHandle, dir: &Path) {
    for which in Which::ALL {
        let accel = load_which(dir, which);
        match validate(&accel).and_then(|s| app.global_shortcut().register(s).map_err(|e| anyhow!("{e}"))) {
            Ok(()) => log::info!("{which:?} shortcut: {}", label(&accel)),
            Err(e) => log::warn!("could not register the {which:?} shortcut {}: {e:#}", label(&accel)),
        }
    }
}

/// Switch the help shortcut.
pub fn change(app: &AppHandle, dir: &Path, accel: &str) -> Result<String> {
    change_which(app, dir, Which::Help, accel)
}

/// Switch a shortcut. If macOS refuses it (taken by another app), the
/// previous one is restored and an error returned.
pub fn change_which(app: &AppHandle, dir: &Path, which: Which, accel: &str) -> Result<String> {
    let new = validate(accel)?;
    for other in which.others() {
        if validate(&load_which(dir, other)).map(|o| o.id() == new.id()).unwrap_or(false) {
            bail!("{} is already another Apartee shortcut", label(accel));
        }
    }
    let old_accel = load_which(dir, which);
    let gs = app.global_shortcut();
    if let Ok(old) = validate(&old_accel) {
        let _ = gs.unregister(old);
    }
    if let Err(e) = gs.register(new) {
        if let Ok(old) = validate(&old_accel) {
            let _ = gs.register(old);
        }
        bail!("{} is already used by another app or macOS ({e})", label(accel));
    }
    save_which(dir, which, accel)?;
    log::info!("{which:?} shortcut changed to {}", label(accel));
    Ok(label(accel))
}

#[cfg(test)]
mod tests {

    #[test]
    fn answer_and_move_keys_are_recognised() {
        let s = |a: &str| validate(a).unwrap();
        assert_eq!(answer_nav(&s(ANSWER_OLDER)), Some("older"));
        assert_eq!(move_key(&s("Control+Alt+Shift+ArrowUp")), Some((0.0, -1.0, false)));
        assert_eq!(move_key(&s("Control+Alt+Shift+Digit0")), Some((0.0, 0.0, true)));
        assert_eq!(move_key(&s(ANSWER_NEWER)), None);
    }

    use super::*;

    #[test]
    fn labels_in_mac_style() {
        assert_eq!(label("Control+Shift+Space"), "⌃⇧Space");
        assert_eq!(label("Super+Alt+KeyH"), "⌘⌥H");
        assert_eq!(label("Control+Digit1"), "⌃1");
        assert_eq!(label("F5"), "F5");
    }

    #[test]
    fn validation_requires_a_modifier_except_for_function_keys() {
        assert!(validate("Control+Shift+Space").is_ok());
        assert!(validate("Super+Alt+KeyH").is_ok());
        assert!(validate("F6").is_ok());
        assert!(validate("KeyH").is_err(), "plain letter");
        assert!(validate("Control+Shift").is_err(), "no key");
        assert!(validate("Control+NotAKey").is_err());
    }

    #[test]
    fn a_dropped_interface_language_is_english() {
        let dir = std::env::temp_dir().join("apartee-ui-language-test");
        let _ = std::fs::remove_dir_all(&dir);
        for (saved, now) in [("de", "en"), ("it", "en"), ("es", "es"), ("fr", "fr")] {
            save_prefs(&dir, &Prefs { ui_language: saved.into(), ..Prefs::default() }).unwrap();
            assert_eq!(load_prefs(&dir).ui_language, now, "{saved}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_shortcut_round_trips_and_bad_values_fall_back() {
        let dir = std::env::temp_dir().join("apartee-shortcut-test");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), DEFAULT);
        save(&dir, "Super+Alt+KeyH").unwrap();
        assert_eq!(load(&dir), "Super+Alt+KeyH");
        save(&dir, "KeyH").unwrap();
        assert_eq!(load(&dir), DEFAULT, "an invalid saved value is ignored");
        assert_eq!(load_which(&dir, Which::Bookmark), BOOKMARK_DEFAULT);
        save_which(&dir, Which::Bookmark, "Super+Alt+KeyB").unwrap();
        assert_eq!(load_which(&dir, Which::Bookmark), "Super+Alt+KeyB");
        assert_eq!(which_pressed(&dir, &validate("Super+Alt+KeyB").unwrap()), Which::Bookmark);
        assert_eq!(which_pressed(&dir, &validate(DEFAULT).unwrap()), Which::Help);
        assert_eq!(which_pressed(&dir, &validate(COPILOT_DEFAULT).unwrap()), Which::Copilot);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
