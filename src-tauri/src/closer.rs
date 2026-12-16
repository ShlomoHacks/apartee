//! The Follow-up Closer: after a call, the client's questions that deserve a written answer,
//! each with a draft the rep checks, copied as one text to paste in an email.
//!
//! The list is built on the Mac from the call's answer cards: every client question the
//! copilot marked "not in your knowledge" (ticked), then the ones it did answer (unticked).
//! A draft comes from an answer the team already wrote, else from what the rep said on the
//! call (the recap's `call_answers`), else from the copilot's own card, else it is asked from
//! the knowledge on demand (the "ask" request, with no call lines). Nothing is guessed: when
//! the knowledge doesn't have it, the answer stays empty for the rep to write or leave out.
//!
//! Only ticked items with an answer are copied. The state is kept per recording in
//! `closer.json`, next to `recap.json`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::copilot::Suggestion;
use crate::insights::{similarity, words, SAME_QUESTION};
use crate::knowledge::LearnedAnswer;
use crate::recap::CallAnswer;
use crate::AppState;

const FILE: &str = "closer.json";

// What one copy holds at most.
pub const MAX_ITEMS: usize = 30;
pub const ANSWER_MAX: usize = 2_000;
pub const INTRO_MAX: usize = 600;

/// Where an item's draft came from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Nothing prefilled: the rep writes it.
    #[default]
    Rep,
    /// An answer already saved for this question. "team" in files older versions wrote.
    #[serde(alias = "team")]
    Saved,
    /// What the rep said on the call.
    Call,
    /// A knowledge file (the copilot's card, or a draft asked for here).
    Knowledge,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Item {
    /// Stable for this call: the first wording's words.
    pub id: String,
    pub question: String,
    pub answer: String,
    /// The knowledge section the answer came from, as the copilot shows it; empty otherwise.
    pub source: String,
    pub include: bool,
    #[serde(default)]
    pub origin: Origin,
    /// The copilot marked it "not in your knowledge" during the call.
    #[serde(default)]
    pub open: bool,
    /// The rep changed the answer's text.
    #[serde(default)]
    pub edited: bool,
    /// A draft was asked for and the knowledge doesn't have it.
    #[serde(default)]
    pub not_in_knowledge: bool,
    /// What the knowledge doesn't confirm about a drafted answer (for the rep, never published).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

impl Item {
    /// Copied only when ticked and answered.
    pub fn ticked(&self) -> bool {
        self.include && !self.answer.trim().is_empty()
    }
}

/// What `closer.json` holds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Closer {
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub intro: String,
}

// ---------------------------------------------------------------- the list (no AI)

fn norm(q: &str) -> String {
    q.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The same question: the grouping the Questions inbox uses (insights.rs), or the same text
/// when a question has no words to compare.
fn same(a_words: &HashSet<String>, a: &str, b_words: &HashSet<String>, b: &str) -> bool {
    similarity(a_words, b_words) >= SAME_QUESTION || norm(a) == norm(b)
}

fn id_of(w: &HashSet<String>, question: &str) -> String {
    if w.is_empty() {
        return format!("={}", norm(question));
    }
    let mut v: Vec<&str> = w.iter().map(String::as_str).collect();
    v.sort_unstable();
    v.join(" ")
}

/// The saved answer that best matches a question, if any.
fn learned_for<'a>(learned: &'a [LearnedAnswer], w: &HashSet<String>, question: &str) -> Option<&'a LearnedAnswer> {
    learned
        .iter()
        .map(|l| (words(&l.question), l))
        .filter(|(lw, l)| same(lw, &l.question, w, question))
        .map(|(lw, l)| (similarity(&lw, w), l))
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, l)| l)
}

/// The copilot's card as text, as Questions shows it: what to say, else its points.
fn card_text(say: Option<&str>, bullets: &[String]) -> String {
    say.map(str::trim).filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| bullets.iter().map(|b| b.trim()).filter(|b| !b.is_empty()).collect::<Vec<_>>().join("\n"))
}

struct Group {
    id: String,
    words: HashSet<String>,
    /// Every wording, to match the recap's `call_answers`.
    wordings: Vec<String>,
    question: String,
    open: bool,
    /// The copilot's latest answer from the knowledge, with its verified source.
    card: Option<(String, String)>,
}

/// The questions of one call that deserve a written answer, each with the best draft at hand:
/// the ones the copilot couldn't answer first (ticked), then the ones it did (unticked).
/// The rep's own asks (Ask box, quick prompts, "help me now") are not client questions.
pub fn build_items(suggestions: &[Suggestion], call_answers: &[CallAnswer], learned: &[LearnedAnswer]) -> Vec<Item> {
    let mut groups: Vec<Group> = Vec::new();
    for s in suggestions.iter().filter(|s| !s.on_demand && !s.question.trim().is_empty()) {
        let q = s.question.trim();
        let w = words(q);
        let card = (!s.not_in_kb)
            .then(|| card_text(s.say.as_deref(), &s.bullets))
            .filter(|a| !a.is_empty())
            .map(|a| (a, s.source.as_deref().filter(|_| s.source_verified).unwrap_or("").trim().to_string()));
        let best = groups
            .iter_mut()
            .filter(|g| same(&g.words, &g.question, &w, q) || g.wordings.iter().any(|x| norm(x) == norm(q)))
            .map(|g| (similarity(&g.words, &w), g))
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, g)| g);
        match best {
            Some(g) => {
                g.words.extend(w);
                g.wordings.push(q.to_string());
                g.question = q.to_string();
                g.open |= s.not_in_kb;
                if card.is_some() {
                    g.card = card;
                }
            }
            None => groups.push(Group { id: id_of(&w, q), words: w, wordings: vec![q.to_string()], question: q.to_string(), open: s.not_in_kb, card }),
        }
    }

    // The recap lists the open questions in the order it was given them (recap.rs): matched by
    // the question, else by that position when it kept the list whole.
    let mut recap_order: Vec<&str> = Vec::new();
    for q in suggestions.iter().filter(|x| x.not_in_kb && !x.question.trim().is_empty()).map(|x| x.question.trim()) {
        if !recap_order.iter().any(|o| o.eq_ignore_ascii_case(q)) {
            recap_order.push(q);
        }
    }
    let said = |g: &Group| -> Option<String> {
        let by_question = call_answers.iter().find(|c| g.wordings.iter().any(|x| norm(x) == norm(&c.question)) || same(&words(&c.question), &c.question, &g.words, &g.question));
        let by_position = || {
            (call_answers.len() == recap_order.len())
                .then(|| recap_order.iter().position(|q| g.wordings.iter().any(|x| x.eq_ignore_ascii_case(q))).and_then(|i| call_answers.get(i)))
                .flatten()
        };
        by_question.or_else(by_position).and_then(|c| c.answer.as_deref()).map(str::trim).filter(|a| !a.is_empty()).map(String::from)
    };

    let mut items: Vec<Item> = groups
        .iter()
        .map(|g| {
            let (answer, source, origin) = if let Some(l) = learned_for(learned, &g.words, &g.question).filter(|l| !l.answer.trim().is_empty()) {
                (l.answer.trim().to_string(), String::new(), Origin::Saved)
            } else if let Some(a) = said(g).filter(|_| g.open) {
                (a, String::new(), Origin::Call)
            } else if let Some((a, source)) = g.card.clone() {
                (a, source, Origin::Knowledge)
            } else {
                (String::new(), String::new(), Origin::Rep)
            };
            Item { id: g.id.clone(), question: g.question.clone(), answer, source, include: g.open, origin, open: g.open, ..Item::default() }
        })
        .collect();
    // Open questions first, each part in call order.
    items.sort_by_key(|i| !i.open);
    items
}

/// What the rep sees: the call's list, with what they already wrote, ticked or asked for.
/// The rep's edits always win; an untouched draft follows the newest one (a recap written
/// since, a team answer that arrived).
pub fn merge(saved: &[Item], built: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = built
        .into_iter()
        .map(|b| match saved.iter().find(|s| s.id == b.id) {
            Some(s) if s.edited || b.answer.trim().is_empty() => Item { question: b.question, open: b.open, ..s.clone() },
            Some(s) => Item { include: s.include, ..b },
            None => b,
        })
        .collect();
    // Never drop what the rep wrote, even if the call's list no longer has the question.
    for s in saved {
        if (s.edited || s.ticked()) && !out.iter().any(|o| o.id == s.id) {
            out.push(s.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- the text

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageError {
    /// Nothing ticked with an answer.
    Empty,
    /// More than one copy holds.
    TooMany,
    /// An answer or the intro is too long.
    TooLong,
}

impl PageError {
    /// A code the interface words in the app's language.
    pub fn code(self) -> &'static str {
        match self {
            PageError::Empty => "closer:empty",
            PageError::TooMany => "closer:too_many",
            PageError::TooLong => "closer:too_long",
        }
    }
}

/// The text to paste in an email: the intro, then each ticked question and its answer.
pub fn text(intro: &str, items: &[Item]) -> Result<String, PageError> {
    let ticked: Vec<&Item> = items.iter().filter(|i| i.ticked()).collect();
    if ticked.is_empty() {
        return Err(PageError::Empty);
    }
    if ticked.len() > MAX_ITEMS {
        return Err(PageError::TooMany);
    }
    // What the rep wrote is never cut silently.
    if intro.trim().chars().count() > INTRO_MAX || ticked.iter().any(|i| i.answer.trim().chars().count() > ANSWER_MAX) {
        return Err(PageError::TooLong);
    }
    let mut out = String::new();
    if !intro.trim().is_empty() {
        out.push_str(intro.trim());
        out.push_str("\n\n");
    }
    for i in ticked {
        out.push_str(i.question.trim());
        out.push('\n');
        out.push_str(i.answer.trim());
        out.push_str("\n\n");
    }
    Ok(out.trim_end().to_string())
}

// ---------------------------------------------------------------- the team loop

/// An answer to save as a learned answer when the answers are copied.
#[derive(Debug, Clone, PartialEq)]
pub struct Learn {
    /// The rep's own saved answer to change, or none to add one.
    pub id: Option<String>,
    pub question: String,
    pub answer: String,
}

/// The copied answers the rep wrote or edited that aren't saved yet. An answer
/// already saved with the same text is left alone (copying again adds nothing); the rep's
/// own saved answer with another text is changed, not doubled.
pub fn answers_to_learn(items: &[Item], learned: &[LearnedAnswer]) -> Vec<Learn> {
    let mut out: Vec<Learn> = Vec::new();
    for i in items.iter().filter(|i| i.ticked() && (i.edited || matches!(i.origin, Origin::Rep | Origin::Call))) {
        let w = words(&i.question);
        let matches: Vec<&LearnedAnswer> = learned.iter().filter(|l| same(&words(&l.question), &l.question, &w, &i.question)).collect();
        if matches.iter().any(|l| l.answer.trim() == i.answer.trim()) {
            continue;
        }
        if out.iter().any(|o| same(&words(&o.question), &o.question, &w, &i.question)) {
            continue;
        }
        let own = learned_for(learned, &w, &i.question);
        out.push(Learn { id: own.map(|l| l.id.clone()), question: i.question.clone(), answer: i.answer.trim().to_string() });
    }
    out
}

// ---------------------------------------------------------------- on disk

fn path(store: &crate::store::Store, project_id: &str, recording_id: &str) -> anyhow::Result<PathBuf> {
    Ok(store.recap_path(project_id, recording_id)?.with_file_name(FILE))
}

pub fn load(path: &Path) -> Closer {
    crate::vault::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(path: &Path, closer: &Closer) -> anyhow::Result<()> {
    crate::vault::write(path, serde_json::to_vec_pretty(closer)?)?;
    Ok(())
}

// ---------------------------------------------------------------- commands

/// What the recap's "Answers for the client" section shows.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    items: Vec<Item>,
    intro: String,
    /// Answers saved for the next calls by the last copy.
    learned: usize,
    /// The text the last copy made, for the clipboard.
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

fn view(state: &AppState, project_id: &str, recording_id: &str, learned: usize, text: Option<String>) -> Result<View, String> {
    let d = state.store.get_recording(project_id, recording_id).map_err(crate::err)?;
    let saved = load(&path(&state.store, project_id, recording_id).map_err(crate::err)?);
    let call_answers = d.recap.as_ref().map(|r| r.call_answers.clone()).unwrap_or_default();
    let known = crate::knowledge::Knowledge::new(&state.knowledge_dir()).learned();
    let items = merge(&saved.items, build_items(&d.suggestions, &call_answers, &known));
    Ok(View { items, intro: saved.intro, learned, text })
}

/// The call's questions with their drafts.
#[tauri::command(async)]
pub fn closer_get(state: State<'_, AppState>, project_id: String, recording_id: String) -> Result<View, String> {
    view(&state, &project_id, &recording_id, 0, None)
}

/// Keep what the rep wrote and ticked.
#[tauri::command(async)]
pub fn closer_save(state: State<'_, AppState>, project_id: String, recording_id: String, items: Vec<Item>, intro: String) -> Result<(), String> {
    let p = path(&state.store, &project_id, &recording_id).map_err(crate::err)?;
    if !p.parent().is_some_and(Path::exists) {
        return Err("this call was deleted".into());
    }
    save(&p, &Closer { items, intro }).map_err(crate::err)
}

/// A draft answer from the knowledge only (the "ask" request, with no call lines).
#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    answer: String,
    source: String,
    not_in_knowledge: bool,
    check: Option<String>,
}

#[tauri::command]
pub async fn closer_draft(state: State<'_, AppState>, project_id: String, recording_id: String, question: String) -> Result<Draft, String> {
    let provider = crate::current_provider(&state).ok_or(crate::no_provider())?;
    let language = state
        .store
        .list_recordings(&project_id)
        .ok()
        .and_then(|l| l.into_iter().find(|m| m.id == recording_id))
        .map(|m| m.language)
        .ok_or("which call?")?;
    let knowledge = crate::knowledge::Knowledge::new(&state.knowledge_dir()).combined();
    let style = crate::style::load(&state.data_dir).block();
    let saved = crate::knowledge::Knowledge::new(&state.knowledge_dir()).saved_answers();
    let a = crate::ask::ask_knowledge(&provider, knowledge.as_deref(), &saved, &question, &language, style.as_deref()).await.map_err(|e| format!("{e:#}"))?;
    let answer = if a.not_in_kb { String::new() } else { card_text(a.say.as_deref(), &a.bullets) };
    // The grounding rule: no answer from the knowledge, no draft.
    if answer.is_empty() {
        return Ok(Draft { answer, source: String::new(), not_in_knowledge: true, check: None });
    }
    let source = a.source.filter(|_| a.source_verified).unwrap_or_default();
    Ok(Draft { answer, source, not_in_knowledge: false, check: a.check })
}

/// Copy the ticked answers as one text, then save the answers the rep wrote for the next calls.
#[tauri::command]
pub async fn closer_copy(app: AppHandle, state: State<'_, AppState>, project_id: String, recording_id: String, items: Vec<Item>, intro: String) -> Result<View, String> {
    let p = path(&state.store, &project_id, &recording_id).map_err(crate::err)?;
    // What's on screen is kept whatever happens next.
    save(&p, &Closer { items: items.clone(), intro: intro.clone() }).map_err(crate::err)?;
    let copied = text(&intro, &items).map_err(|e| e.code().to_string())?;

    // What the rep wrote here answers the question on the next calls too.
    let knowledge = crate::knowledge::Knowledge::new(&state.knowledge_dir());
    let mut learned = 0;
    for l in answers_to_learn(&items, &knowledge.learned()) {
        match knowledge.put_learned(l.id.as_deref(), &l.question, &l.answer, Some(project_id.clone()), Some(recording_id.clone())) {
            Ok(_) => learned += 1,
            Err(e) => log::warn!("copied answer not saved for the next calls: {e:#}"),
        }
    }
    if learned > 0 {
        crate::reindex(app);
    }
    view(&state, &project_id, &recording_id, learned, Some(copied))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: u64, question: &str, not_in_kb: bool) -> Suggestion {
        Suggestion {
            id,
            question: question.into(),
            say: None,
            sensitive: false,
            bullets: vec![],
            source: None,
            source_verified: false,
            not_in_kb,
            done: true,
            latency_ms: 0,
            on_demand: false,
            check: None,
            code: None,
            code_removed: false,
            numbers_removed: false,
            unsourced_removed: false,
            feedback: None,
            shown_ms: None,
            quiet: false,
            changed: false,
            held: false,
            checked: None,
            approved: None,
        }
    }

    fn answered(id: u64, question: &str, say: &str, source: &str, verified: bool) -> Suggestion {
        Suggestion { say: Some(say.into()), bullets: vec!["A point".into()], source: Some(source.into()), source_verified: verified, ..card(id, question, false) }
    }

    fn learned(id: &str, question: &str, answer: &str) -> LearnedAnswer {
        LearnedAnswer { id: id.into(), question: question.into(), answer: answer.into(), created_at: 1, project_id: None, recording_id: None }
    }

    fn said(question: &str, answer: Option<&str>) -> CallAnswer {
        CallAnswer { question: question.into(), answer: answer.map(String::from) }
    }

    #[test]
    fn open_questions_come_first_and_ticked_answered_ones_unticked() {
        let cards = vec![
            answered(1, "Do you support single sign-on with Okta?", "Yes, SAML with Okta.", "Security > SSO", true),
            card(2, "Do you offer hardened container images?", true),
            card(3, "Is there an on-premise version?", true),
        ];
        let items = build_items(&cards, &[], &[]);
        assert_eq!(items.iter().map(|i| i.question.as_str()).collect::<Vec<_>>(), vec!["Do you offer hardened container images?", "Is there an on-premise version?", "Do you support single sign-on with Okta?"]);
        assert_eq!(items.iter().map(|i| (i.open, i.include)).collect::<Vec<_>>(), vec![(true, true), (true, true), (false, false)]);
        // Nothing to go on: empty, never a guess; so not published even though ticked.
        assert_eq!((items[0].answer.as_str(), items[0].origin, items[0].ticked()), ("", Origin::Rep, false));
        // The copilot's card, with the section it showed.
        assert_eq!((items[2].answer.as_str(), items[2].source.as_str(), items[2].origin), ("Yes, SAML with Okta.", "Security > SSO", Origin::Knowledge));
    }

    #[test]
    fn the_same_question_is_listed_once() {
        let cards = vec![
            card(1, "Do you offer hardened container images?", true),
            card(2, "do you offer hardened container images", true),
            card(3, "Do you offer hardened images for containers?", true),
            answered(4, "What does the Team plan cost?", "Forty dollars a seat.", "Pricing", true),
            answered(5, "What does the team plan cost per seat?", "Forty dollars a seat, billed yearly.", "Pricing", true),
        ];
        let items = build_items(&cards, &[], &[]);
        assert_eq!(items.len(), 2);
        // The latest wording and the latest card.
        assert_eq!(items[0].question, "Do you offer hardened images for containers?");
        assert_eq!(items[1].answer, "Forty dollars a seat, billed yearly.");
    }

    #[test]
    fn the_reps_own_asks_are_not_client_questions() {
        let mut ask = card(1 << 40, "How do I handle their concern about price?", true);
        ask.on_demand = true;
        assert!(build_items(&[ask, card(1, "  ", true)], &[], &[]).is_empty());
    }

    #[test]
    fn a_saved_answer_wins_then_what_was_said_on_the_call() {
        let cards = vec![card(1, "Do you offer hardened container images?", true), card(2, "Is there an on-premise version?", true), card(3, "Can we pay monthly by invoice?", true)];
        let calls = vec![
            said("Do you offer hardened container images?", Some("We scan them, we don't ship our own.")),
            said("Is there an on-premise version?", Some("Not today, it's cloud only.")),
            said("Can we pay monthly by invoice?", None),
        ];
        let known = vec![learned("s9", "Do you offer hardened images?", "No. We scan the images you use.")];
        let items = build_items(&cards, &calls, &known);
        assert_eq!((items[0].answer.as_str(), items[0].origin, items[0].source.as_str()), ("No. We scan the images you use.", Origin::Saved, ""));
        assert_eq!((items[1].answer.as_str(), items[1].origin, items[1].source.as_str()), ("Not today, it's cloud only.", Origin::Call, ""));
        // Not answered on the call either: empty.
        assert_eq!((items[2].answer.as_str(), items[2].origin), ("", Origin::Rep));
    }

    #[test]
    fn call_answers_match_by_position_when_the_recap_reworded_them() {
        let cards = vec![card(1, "Do you offer hardened container images?", true), card(2, "Is there an on-premise version?", true)];
        let reworded = vec![said("Hardened images", None), said("Self-hosting", Some("Not today, it's cloud only."))];
        let items = build_items(&cards, &reworded, &[]);
        assert_eq!(items[0].answer, "");
        assert_eq!(items[1].answer, "Not today, it's cloud only.");
        // A list the recap cut short is not trusted by position.
        let short = vec![said("Self-hosting", Some("Not today."))];
        assert!(build_items(&cards, &short, &[]).iter().all(|i| i.answer.is_empty()));
    }

    #[test]
    fn an_unverified_source_is_not_kept() {
        let items = build_items(&[answered(1, "What does the Team plan cost?", "Forty dollars a seat.", "Made-up heading", false)], &[], &[]);
        assert_eq!(items[0].source, "");
    }

    #[test]
    fn the_reps_edits_win_and_untouched_drafts_follow_the_newest() {
        let cards = vec![card(1, "Do you offer hardened container images?", true), card(2, "Is there an on-premise version?", true), card(3, "Can we pay monthly by invoice?", true)];
        let first = build_items(&cards, &[], &[]);
        let mut saved = first.clone();
        saved[0].answer = "We scan the images you use; we don't ship our own.".into();
        saved[0].edited = true;
        saved[1].include = false;
        saved[2].not_in_knowledge = true;
        // Later the recap brought what was said on the call.
        let calls = vec![said("Do you offer hardened container images?", Some("We scan them.")), said("Is there an on-premise version?", Some("Cloud only.")), said("Can we pay monthly by invoice?", None)];
        let merged = merge(&saved, build_items(&cards, &calls, &[]));
        assert_eq!((merged[0].answer.as_str(), merged[0].edited), ("We scan the images you use; we don't ship our own.", true));
        assert_eq!((merged[1].answer.as_str(), merged[1].include, merged[1].origin), ("Cloud only.", false, Origin::Call));
        assert!(merged[2].not_in_knowledge && merged[2].answer.is_empty());
        // Something the rep wrote for a question the list no longer has is kept.
        let extra = Item { id: "x".into(), question: "Other?".into(), answer: "Yes.".into(), include: true, edited: true, ..Item::default() };
        let merged = merge(&[extra.clone()], first);
        assert_eq!(merged.last(), Some(&extra));
    }

    fn item(question: &str, answer: &str, include: bool) -> Item {
        Item { id: id_of(&words(question), question), question: question.into(), answer: answer.into(), include, ..Item::default() }
    }

    #[test]
    fn only_ticked_answers_are_copied() {
        let items = vec![
            Item { source: "Security > SSO".into(), ..item("Do you support SSO?", " Yes, SAML with Okta. ", true) },
            item("Is there an on-premise version?", "Not today.", false),
            item("Can we pay monthly?", "   ", true),
            item("Is there an API?", "Yes, REST.", true),
        ];
        assert_eq!(
            text("  Thanks for the call.  ", &items).unwrap(),
            "Thanks for the call.\n\nDo you support SSO?\nYes, SAML with Okta.\n\nIs there an API?\nYes, REST."
        );
        assert_eq!(text("", &items[..1]).unwrap(), "Do you support SSO?\nYes, SAML with Okta.");
    }

    #[test]
    fn a_copy_has_limits() {
        assert_eq!(text("", &[item("Q?", "", true), item("Q2?", "A", false)]), Err(PageError::Empty));
        let many: Vec<Item> = (0..31).map(|n| item(&format!("Question number {n}?"), "A", true)).collect();
        assert_eq!(text("", &many), Err(PageError::TooMany));
        assert!(text("", &many[..30]).is_ok());
        // What the rep wrote is refused, not cut.
        assert_eq!(text("", &[item("Q?", &"a".repeat(2_001), true)]), Err(PageError::TooLong));
        assert_eq!(text(&"i".repeat(601), &[item("Q?", "A", true)]), Err(PageError::TooLong));
    }

    #[test]
    fn copied_answers_the_rep_wrote_are_learned_once() {
        let written = item("Is there an on-premise version?", "Not today, it's cloud only.", true);
        let from_call = Item { origin: Origin::Call, ..item("Can we pay monthly by invoice?", "Yes, from 20 seats.", true) };
        let from_file = Item { origin: Origin::Knowledge, source: "Pricing".into(), ..item("What does the Team plan cost?", "Forty dollars a seat.", true) };
        let file_edited = Item { edited: true, ..from_file.clone() };
        let saved = Item { origin: Origin::Saved, ..item("Do you offer hardened images?", "No. We scan the images you use.", true) };
        let unticked = item("Do you have an API?", "Yes.", false);
        let known = vec![learned("s9", "Do you offer hardened images?", "No. We scan the images you use.")];

        let items = vec![written.clone(), from_call.clone(), from_file, saved.clone(), unticked];
        let ops = answers_to_learn(&items, &known);
        assert_eq!(ops.iter().map(|o| (o.id.as_deref(), o.question.as_str())).collect::<Vec<_>>(), vec![(None, "Is there an on-premise version?"), (None, "Can we pay monthly by invoice?")]);
        // An answer from a file is learned only once the rep changed it.
        assert_eq!(answers_to_learn(&[file_edited], &known).len(), 1);
        // A saved answer edited here changes the saved one, not a second copy.
        assert_eq!(answers_to_learn(&[Item { edited: true, answer: "No, but we scan them.".into(), ..saved }], &known)[0].id.as_deref(), Some("s9"));

        // Copying again: both are saved now, so nothing is added.
        let mut known = known;
        known.push(learned("a1", "Is there an on-premise version?", "Not today, it's cloud only."));
        known.push(learned("a2", "Can we pay monthly by invoice?", "Yes, from 20 seats."));
        assert!(answers_to_learn(&items, &known).is_empty());
        // Changed since: the rep's saved answer is changed, not doubled.
        let changed = Item { answer: "Not today. A private cloud is planned.".into(), edited: true, ..written };
        assert_eq!(answers_to_learn(&[changed], &known), vec![Learn { id: Some("a1".into()), question: "Is there an on-premise version?".into(), answer: "Not today. A private cloud is planned.".into() }]);
    }

    #[test]
    fn the_state_is_kept_and_older_files_still_read() {
        let dir = std::env::temp_dir().join(format!("apartee-closer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(FILE);
        assert_eq!(load(&p), Closer::default());
        let c = Closer { items: vec![Item { check: Some("Not confirmed for Okta".into()), origin: Origin::Knowledge, ..item("Q?", "A", true) }], intro: "Hi".into() };
        save(&p, &c).unwrap();
        assert_eq!(load(&p), c);
        // Only the fields the brief names: the rest default; a published page's fields are ignored.
        std::fs::write(&p, r#"{"items":[{"id":"q","question":"Q?","answer":"A","source":"","include":true}],"intro":"","url":"https://x"}"#).unwrap();
        let old = load(&p);
        assert_eq!((old.items[0].origin, old.items[0].edited), (Origin::Rep, false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
