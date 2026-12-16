//! Eval cases from real calls: every answer card a rep rated (👍 / 👎) becomes a
//! case for the copilot eval (see the header of `eval.rs` for how to run it).
//!
//!   APARTEE_DATA="$HOME/Library/Application Support/com.apartee.app" \
//!   cargo test --lib export_eval_cases -- --ignored --nocapture
//!
//! Writes `evals/private/real-cases.json` (git-ignored: real customer moments
//! must never be committed). Each case is the 3 minutes of transcript before the
//! card was shown, and the prospect's line the card answered. Names of the
//! prospect and of the people on the call, emails, URLs and phone numbers are
//! replaced with placeholders; numbers are kept (the number check needs them).
//! The source recording is recorded only as a keyed hash (the key is
//! `evals/private/.export-key`, made on the first export and kept on this Mac).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::Suggestion;
use crate::audio::Speaker;
use crate::listen::TranscriptLine;
use crate::speakers::{self, Side, SpeakerNames};

/// How far back the context goes, as the live copilot's window (`WINDOW_MS`, `WINDOW_MAX_LINES`).
const CONTEXT_MS: u64 = super::WINDOW_MS;
const CONTEXT_MAX_LINES: usize = super::WINDOW_MAX_LINES - 1;
/// The line a card answers ended at most this long before the card appeared.
const QUESTION_WITHIN_MS: u64 = 60_000;

/// One exported case, in the format of `evals/copilot_cases.json`.
#[derive(Debug, Serialize, PartialEq)]
pub struct ExportCase {
    pub name: String,
    pub category: String,
    /// The source recording, as a keyed hash.
    pub source: String,
    pub language: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub listen_only: bool,
    pub context: Vec<ExportLine>,
    pub latest_who: String,
    pub latest: String,
    pub expect: String,
    /// The card the rep rated 👍, kept for reading (not judged).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Why the case needs a person (expect "label").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ExportLine {
    pub who: String,
    pub text: String,
}

/// What the eval should expect from the rep's rating, the card kept as reference
/// (👍 only) and a note for a person (expect "label"). None: not rated.
pub fn expectation(s: &Suggestion) -> Option<(&'static str, Option<String>, Option<String>)> {
    let f = s.feedback.as_ref()?;
    let shown = card_text(s);
    Some(match (f.rating.as_str(), f.reason.as_deref()) {
        // A 👍 on "Not in your knowledge": saying so was right.
        ("up", _) if s.not_in_kb => ("not_in_kb", None, None),
        ("up", _) => ("answer", Some(shown), None),
        ("down", Some("not_in_docs")) | ("down", Some("needed")) => ("not_in_kb", None, None),
        ("down", Some("in_docs")) | ("down", Some("too_long")) => ("answer", None, None),
        ("down", Some("wrong")) => (
            "label",
            None,
            Some(format!(
                "Rated wrong. Set expect (answer, not_in_kb, cautious or none) and mention/forbid, then delete this note. The card said: {shown}"
            )),
        ),
        (_, reason) => (
            "label",
            None,
            Some(format!("Rated {} without a reason we map ({reason:?}). The card said: {shown}", f.rating)),
        ),
    })
}

fn card_text(s: &Suggestion) -> String {
    if s.not_in_kb {
        return "NOT_IN_KB".into();
    }
    [s.say.clone().unwrap_or_default(), s.bullets.join(" · ")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ")
}

fn words(t: &str) -> std::collections::HashSet<String> {
    t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(str::to_lowercase).collect()
}

/// The index of the prospect's line a card answered: among the prospect's final lines that
/// ended in the minute before the card appeared, the one sharing most words with the
/// card's question (the latest on a tie).
pub fn question_line(lines: &[TranscriptLine], names: &SpeakerNames, shown_ms: u64, question: &str) -> Option<usize> {
    let q = words(question);
    let team = |l: &TranscriptLine| l.voice.map(|v| speakers::canonical(v, names)).and_then(|v| names.get(&v)).and_then(|i| i.side) == Some(Side::Team);
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.partial && l.speaker == Speaker::Client && !team(l))
        .filter(|(_, l)| l.end_ms <= shown_ms + 1_000 && l.end_ms + QUESTION_WITHIN_MS >= shown_ms)
        .max_by_key(|(i, l)| (words(&l.text).intersection(&q).count(), *i))
        .map(|(i, _)| i)
}

/// Replaces the prospect's name, people's names, emails, URLs and phone numbers.
pub struct Anonymiser {
    rules: Vec<(Regex, String)>,
    /// Lower-cased full name → placeholder number (1-based).
    people: Vec<String>,
}

impl Anonymiser {
    /// `prospect`: the project's name. `people`: names said on the call (speakers.json,
    /// the brief's attendees), each becoming "[Person N]" in the order given.
    pub fn new(prospect: &str, people: &[String]) -> Self {
        let mut rules: Vec<(Regex, String)> = vec![
            (Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b").unwrap(), "[email]".into()),
            (Regex::new(r#"(?i)\b(?:https?://|www\.)[^\s<>"']*[^\s<>"'.,;:!?)]"#).unwrap(), "[url]".into()),
            (
                Regex::new(r"(?i)\b[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)*\.(?:com|net|org|io|ai|app|co|dev|fr|es|de|uk|eu|us|ca|info|biz|tech|cloud|so|me|ly|xyz)\b(?:/[^\s<>]*[^\s<>.,;:!?)])?").unwrap(),
                "[url]".into(),
            ),
        ];
        let push = |rules: &mut Vec<(Regex, String)>, pattern: &str, ci: bool, to: &str| {
            let p = format!(r"{}\b{}\b", if ci { "(?i)" } else { "" }, regex::escape(pattern));
            if let Ok(r) = Regex::new(&p) {
                rules.push((r, to.to_string()));
            }
        };
        // The prospect: its full name, without a legal suffix, and its first words ("Cobalt Quay").
        let mut variants: Vec<String> = Vec::new();
        let name = prospect.trim();
        if !name.is_empty() {
            variants.push(name.to_string());
            const LEGAL: &[&str] = &["inc", "llc", "ltd", "limited", "gmbh", "sa", "sas", "sarl", "sl", "bv", "plc", "corp", "co"];
            const SMALL: &[&str] = &["the", "of", "and", "&", "de", "la", "le", "les", "el", "los", "y", "et", "du", "des"];
            let bare = |w: &str| w.trim_matches(|c: char| c == ',' || c == '.').to_lowercase();
            let mut core: Vec<&str> = name.split_whitespace().collect();
            while core.len() > 1 && LEGAL.contains(&bare(core[core.len() - 1]).as_str()) {
                core.pop();
            }
            let core: Vec<String> = core.iter().enumerate().map(|(i, w)| if i + 1 == core.len() { w.trim_end_matches(',').to_string() } else { w.to_string() }).collect();
            variants.push(core.join(" "));
            // Its first words, when they say something on their own ("Cobalt Quay", not "Bank of").
            for n in 2..core.len() {
                let (first, last) = (bare(&core[0]), bare(&core[n - 1]));
                if !SMALL.contains(&first.as_str()) && !SMALL.contains(&last.as_str()) {
                    variants.push(core[..n].join(" "));
                }
            }
        }
        variants.sort_by_key(|v| std::cmp::Reverse(v.len()));
        variants.dedup();
        for v in variants.iter().filter(|v| v.len() >= 2) {
            push(&mut rules, v, true, "[Prospect]");
        }
        // People: full names first, then each part of a name (case-sensitive, so "Will" the name isn't "will").
        let mut seen: Vec<String> = Vec::new();
        for p in people.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
            if !seen.contains(&p.to_lowercase()) {
                seen.push(p.to_lowercase());
            }
        }
        let mut by_len: Vec<(usize, &String)> = seen.iter().enumerate().collect();
        by_len.sort_by_key(|(_, n)| std::cmp::Reverse(n.len()));
        for (i, full) in &by_len {
            push(&mut rules, full, true, &format!("[Person {}]", i + 1));
        }
        let mut tokens: Vec<(String, usize)> = Vec::new();
        for (i, full) in people.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).filter_map(|p| seen.iter().position(|s| *s == p.to_lowercase()).map(|i| (i, p))) {
            for t in full.split_whitespace().filter(|t| t.chars().count() >= 2) {
                if !tokens.iter().any(|(x, _)| x == t) {
                    tokens.push((t.to_string(), i));
                }
            }
        }
        tokens.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
        for (t, i) in tokens {
            push(&mut rules, &t, false, &format!("[Person {}]", i + 1));
        }
        Self { rules, people: seen }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut out = phones(text);
        for (r, to) in &self.rules {
            out = r.replace_all(&out, regex::NoExpand(to)).into_owned();
        }
        out
    }

    /// The placeholder for a named person ("Person 2"), if named.
    pub fn person(&self, name: &str) -> Option<String> {
        self.people.iter().position(|p| *p == name.trim().to_lowercase()).map(|i| format!("Person {}", i + 1))
    }
}

/// Phone numbers ("+33 6 12 34 56 78", "(415) 555-0132", "415.555.0132") → "[phone]".
/// Other numbers stay: a run needs 9 to 15 digits in groups to count as a phone.
fn phones(text: &str) -> String {
    let re = Regex::new(r"(?:\+\d{1,3}[\s.-]?)?(?:\(\d{1,4}\)[\s.-]?)?\d{1,4}(?:[\s.-]\d{2,4}){1,5}\b|\+\d{9,15}\b").unwrap();
    re.replace_all(text, |c: &regex::Captures| {
        let m = &c[0];
        let digits = m.chars().filter(char::is_ascii_digit).count();
        if (9..=15).contains(&digits) && !m.contains(',') {
            "[phone]".to_string()
        } else {
            m.to_string()
        }
    })
    .into_owned()
}

/// How a line's speaker is written in a case ("me", "client", or a voice label as the
/// app writes it, with names replaced).
fn who(l: &TranscriptLine, names: &SpeakerNames, anon: &Anonymiser) -> String {
    match (l.speaker, l.voice) {
        (Speaker::Me, _) => "me".into(),
        (Speaker::Client, None) => "client".into(),
        (Speaker::Client, Some(v)) => {
            let v = speakers::canonical(v, names);
            let info = names.get(&v);
            let side = info.and_then(|i| i.side).map(|s| match s {
                Side::Team => "our team",
                Side::Client => "client",
            });
            let name = info.map(|i| i.name.trim()).filter(|n| !n.is_empty()).map(|n| anon.person(n).unwrap_or_else(|| format!("Speaker {v}")));
            match (name, side) {
                (Some(n), Some(s)) => format!("{n}, {s}"),
                (Some(n), None) => n,
                (None, Some(s)) => format!("Speaker {v}, {s}"),
                (None, None) => format!("Speaker {v}"),
            }
        }
    }
}

/// People named at the start of a line of notes, the way briefs and account notes list them:
/// "- Aiko Sandoval, Sales Operations", "Marcus Bell (Chicago)", "Renata Ortiz: CFO".
pub fn people_in_notes(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim().trim_start_matches(|c: char| c == '-' || c == '*' || c == '•').trim();
            let head = l.split([',', '(', ':', '—', '–']).next()?.trim();
            let words: Vec<&str> = head.split_whitespace().collect();
            let name_word = |w: &&str| w.chars().next().is_some_and(char::is_uppercase) && w.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'' || c == '.');
            (head.len() < l.len() && (2..=3).contains(&words.len()) && words.iter().all(name_word)).then(|| head.to_string())
        })
        .collect()
}

/// A keyed hash of a recording, so a case can be traced back on this Mac only.
pub fn source_hash(key: &[u8], project_id: &str, recording_id: &str) -> String {
    let mut h = Sha256::new();
    h.update(key);
    h.update(project_id.as_bytes());
    h.update(b"/");
    h.update(recording_id.as_bytes());
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The recording's data an export needs.
pub struct CallData<'a> {
    pub source: String,
    pub prospect: &'a str,
    pub people: Vec<String>,
    pub language: &'a str,
    pub listen_only: bool,
    pub lines: &'a [TranscriptLine],
    pub names: &'a SpeakerNames,
    pub suggestions: &'a [Suggestion],
}

/// The cases of one recording, and why rated cards were left out.
pub fn cases_of(call: &CallData) -> (Vec<ExportCase>, Vec<String>) {
    let anon = Anonymiser::new(call.prospect, &call.people);
    let (mut cases, mut skipped) = (Vec::new(), Vec::new());
    for s in call.suggestions {
        let Some((expect, reference, note)) = expectation(s) else { continue };
        let Some(shown) = s.shown_ms else {
            skipped.push(format!("{} #{}: no time shown", call.source, s.id));
            continue;
        };
        let Some(qi) = question_line(call.lines, call.names, shown, &s.question) else {
            skipped.push(format!("{} #{}: no prospect line before the card", call.source, s.id));
            continue;
        };
        let q = &call.lines[qi];
        let mut context: Vec<ExportLine> = call.lines[..qi]
            .iter()
            .filter(|l| !l.partial && l.end_ms + CONTEXT_MS >= shown && !l.text.trim().is_empty())
            .map(|l| ExportLine { who: who(l, call.names, &anon), text: anon.apply(&l.text) })
            .collect();
        if context.len() > CONTEXT_MAX_LINES {
            context.drain(..context.len() - CONTEXT_MAX_LINES);
        }
        let f = s.feedback.as_ref().expect("rated");
        cases.push(ExportCase {
            name: format!("{} #{}", call.source, s.id),
            category: match &f.reason {
                Some(r) => format!("{}: {r}", f.rating),
                None => f.rating.clone(),
            },
            source: call.source.clone(),
            language: call.language.to_string(),
            listen_only: call.listen_only,
            context,
            latest_who: who(q, call.names, &anon),
            latest: anon.apply(&q.text),
            expect: expect.to_string(),
            reference: reference.map(|r| anon.apply(&r)),
            note: note.map(|n| anon.apply(&n)),
        });
    }
    (cases, skipped)
}

fn export_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/private")
}

/// The hashing key: random, made once, kept next to the exports (never committed).
fn export_key(dir: &Path) -> Vec<u8> {
    let path = dir.join(".export-key");
    if let Ok(k) = std::fs::read(&path) {
        if k.len() >= 16 {
            return k;
        }
    }
    use std::io::Read;
    let mut k = vec![0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut k)).expect("random key");
    std::fs::write(&path, &k).expect("write .export-key");
    k
}

#[test]
#[ignore]
fn export_eval_cases() {
    let root = PathBuf::from(std::env::var("APARTEE_DATA").unwrap_or_else(|_| format!("{}/Library/Application Support/com.apartee.app", std::env::var("HOME").unwrap())));
    // The calls are encrypted (vault.rs): read them with the Keychain's key.
    crate::vault::use_keychain_key(&root);
    let store = crate::store::Store::new(root);
    let dir = export_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let key = export_key(&dir);
    let (mut all, mut skipped, mut calls) = (Vec::new(), Vec::new(), 0);
    for p in store.list_projects() {
        // Everyone named for this prospect: on any of its calls, in its brief, in its account notes.
        let recordings = store.list_recordings(&p.project.id).unwrap_or_default();
        let mut known: Vec<String> = Vec::new();
        for m in &recordings {
            if let Ok(d) = store.get_recording(&p.project.id, &m.id) {
                let mut voices: Vec<_> = d.speakers.into_iter().collect();
                voices.sort_by_key(|(v, _)| *v);
                known.extend(voices.into_iter().map(|(_, i)| i.name));
            }
        }
        if let Some((_, md)) = store.load_prospect(&p.project.id) {
            known.extend(speakers::attendees(&md).into_iter().map(|a| a.split(',').next().unwrap_or("").trim().to_string()));
            known.extend(people_in_notes(&md));
        }
        if let Some(profile) = store.load_profile(&p.project.id) {
            known.extend(people_in_notes(&profile.stakeholders.join("\n")));
        }
        for m in recordings {
            let Ok(d) = store.get_recording(&p.project.id, &m.id) else { continue };
            if !d.suggestions.iter().any(|s| s.feedback.is_some()) {
                continue;
            }
            calls += 1;
            let mut voices: Vec<_> = d.speakers.iter().collect();
            voices.sort_by_key(|(v, _)| **v);
            let people: Vec<String> = voices.into_iter().map(|(_, i)| i.name.clone()).chain(known.iter().cloned()).collect();
            let (cases, skip) = cases_of(&CallData {
                source: source_hash(&key, &p.project.id, &m.id),
                prospect: &p.project.name,
                people,
                language: &d.meta.language,
                listen_only: d.meta.mode == crate::store::Mode::Listen,
                lines: &d.lines,
                names: &d.speakers,
                suggestions: &d.suggestions,
            });
            all.extend(cases);
            skipped.extend(skip);
        }
    }
    let out = dir.join("real-cases.json");
    let file = serde_json::json!({
        "about": "Rated answer cards from real calls (export_eval_cases). Never commit. expect \"label\": a person must set the expectation; the eval skips it until then.",
        "exported_at": crate::store::now_ms(),
        "cases": all,
    });
    std::fs::write(&out, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    let mut by: HashMap<&str, usize> = HashMap::new();
    for c in &all {
        *by.entry(c.expect.as_str()).or_default() += 1;
    }
    for s in &skipped {
        eprintln!("skipped {s}");
    }
    eprintln!("{} cases from {calls} rated calls ({by:?}), {} skipped → {}", all.len(), skipped.len(), out.display());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copilot::Feedback;
    use crate::speakers::SpeakerInfo;

    fn line(id: u64, speaker: Speaker, voice: Option<u8>, text: &str, end_s: u64) -> TranscriptLine {
        TranscriptLine {
            id,
            speaker,
            text: text.into(),
            start_ms: end_s * 1000 - 2000,
            end_ms: end_s * 1000,
            latency_ms: 0,
            partial: false,
            voice,
            voice_pending: false,
            voice_update: false,
            voice_fixed: false,
            voice_shares: Vec::new(),
        }
    }

    fn card(id: u64, question: &str, not_in_kb: bool, rating: Option<(&str, Option<&str>)>, shown_s: u64) -> Suggestion {
        let mut s: Suggestion = serde_json::from_value(serde_json::json!({
            "id": id, "question": question, "say": "Yes, SSO with Okta.", "bullets": ["SAML 2.0", "Okta and Entra ID"],
            "source": null, "source_verified": false, "not_in_kb": not_in_kb, "done": true, "latency_ms": 1500
        }))
        .unwrap();
        s.feedback = rating.map(|(r, why)| Feedback { rating: r.into(), reason: why.map(Into::into), at: 1 });
        s.shown_ms = Some(shown_s * 1000);
        s
    }

    #[test]
    fn ratings_map_to_expectations() {
        let e = |r: &str, why: Option<&str>, nik: bool| expectation(&card(1, "q", nik, Some((r, why)), 10)).map(|(e, r, n)| (e, r.is_some(), n.is_some()));
        assert_eq!(e("up", None, false), Some(("answer", true, false)));
        assert_eq!(e("up", None, true), Some(("not_in_kb", false, false)));
        assert_eq!(e("down", Some("not_in_docs"), false), Some(("not_in_kb", false, false)));
        assert_eq!(e("down", Some("in_docs"), true), Some(("answer", false, false)));
        assert_eq!(e("down", Some("needed"), true), Some(("not_in_kb", false, false)));
        assert_eq!(e("down", Some("too_long"), false), Some(("answer", false, false)));
        assert_eq!(e("down", Some("wrong"), false), Some(("label", false, true)));
        assert_eq!(e("down", None, false), Some(("label", false, true)));
        assert_eq!(expectation(&card(1, "q", false, None, 10)), None);
        assert_eq!(expectation(&card(1, "q", false, Some(("up", None)), 10)).unwrap().1.unwrap(), "Yes, SSO with Okta. | SAML 2.0 · Okta and Entra ID");
    }

    #[test]
    fn anonymises_names_contacts_but_keeps_numbers() {
        let a = Anonymiser::new("Cobalt Quay Payments Ltd", &["Naomi Feld".into(), "Deshawn Carter".into(), "Naomi Feld".into()]);
        let t = a.apply("Hi Naomi, hi Deshawn Carter. At Cobalt Quay we run 1,200 seats for $45,000 a year; cobalt quay payments ltd signs.");
        assert_eq!(t, "Hi [Person 1], hi [Person 2]. At [Prospect] we run 1,200 seats for $45,000 a year; [Prospect] signs.");
        let t = a.apply("Mail naomi.feld@cobaltquay.com or see https://cobaltquay.com/security, docs.cobaltquay.io. Call +44 20 7946 0958 or (415) 555-0132.");
        assert_eq!(t, "Mail [email] or see [url], [url]. Call [phone] or [phone].");
        // Numbers that aren't phones stay; a name part only as a name.
        assert_eq!(a.apply("Version 3.10, 99.9% uptime, 2024 to 2026, 30 days, 15 hours, 10 20 30."), "Version 3.10, 99.9% uptime, 2024 to 2026, 30 days, 15 hours, 10 20 30.");
        assert_eq!(a.apply("Naomi's team, and naomi in lower case stays"), "[Person 1]'s team, and naomi in lower case stays");
        assert_eq!(a.person("naomi feld").as_deref(), Some("Person 1"));
    }

    #[test]
    fn finds_the_question_and_its_context() {
        let mut names = SpeakerNames::new();
        names.insert(1, SpeakerInfo { name: "Naomi Feld".into(), side: Some(Side::Client), ..Default::default() });
        names.insert(2, SpeakerInfo { name: "Marc Roy".into(), side: Some(Side::Team), ..Default::default() });
        let lines = vec![
            line(1, Speaker::Me, None, "Hi Naomi, this is our dashboard.", 10),
            line(2, Speaker::Client, Some(1), "Way earlier, before the window.", 20),
            line(3, Speaker::Client, Some(1), "Nice. We're on Okta for everything.", 300),
            line(4, Speaker::Client, Some(1), "Do you support single sign-on with Okta?", 310),
            line(5, Speaker::Client, Some(2), "Our team can cover that, Naomi.", 312),
            line(6, Speaker::Client, Some(1), "Sorry, one sec, my dog.", 313),
            line(7, Speaker::Me, None, "Yes we do.", 320),
        ];
        let call = CallData {
            source: "abcd".into(),
            prospect: "Cobalt Quay",
            people: vec!["Naomi Feld".into(), "Marc Roy".into()],
            language: "en",
            listen_only: false,
            lines: &lines,
            names: &names,
            suggestions: &[card(4, "Do you support SSO with Okta?", false, Some(("up", None)), 314), card(5, "x", false, None, 314), {
                let mut c = card(6, "y", false, Some(("down", Some("wrong"))), 0);
                c.shown_ms = None;
                c
            }],
        };
        let (cases, skipped) = cases_of(&call);
        assert_eq!(skipped.len(), 1);
        assert_eq!(cases.len(), 1);
        let c = &cases[0];
        // The line sharing most words with the card's question, not the last one; team lines never.
        assert_eq!(c.latest, "Do you support single sign-on with Okta?");
        assert_eq!(c.latest_who, "Person 1, client");
        // 3 minutes before the card: line 2 (20 s) is out, line 1 (10 s) too.
        assert_eq!(c.context, vec![ExportLine { who: "Person 1, client".into(), text: "Nice. We're on Okta for everything.".into() }]);
        assert_eq!(c.expect, "answer");
        assert_eq!(c.name, "abcd #4");
        // The exported file reads as eval cases.
        let json = serde_json::json!({ "cases": cases });
        let parsed: super::super::eval::Cases = serde_json::from_value(json).unwrap();
        assert_eq!(parsed.cases[0].reference.as_deref(), Some("Yes, SSO with Okta. | SAML 2.0 · Okta and Entra ID"));
    }

    #[test]
    fn finds_people_in_notes() {
        let md = "## Who\n- Aiko Sandoval, Sales Operations. Sent the request.\n- Marcus Bell (Chicago)\n* Renata Ortiz: CFO\n- Zoom for calls, HubSpot as CRM\n- Gong for call recording.\n- 9 account executives\nJust Text";
        assert_eq!(people_in_notes(md), vec!["Aiko Sandoval", "Marcus Bell", "Renata Ortiz"]);
    }

    #[test]
    fn source_is_hashed_with_the_key() {
        let a = source_hash(b"key-one-0123456789", "mutjycwu00", "mutk0000aa");
        assert_eq!(a.len(), 16);
        assert!(!a.contains("mutjycwu00"));
        assert_ne!(a, source_hash(b"key-two-0123456789", "mutjycwu00", "mutk0000aa"));
        assert_eq!(a, source_hash(b"key-one-0123456789", "mutjycwu00", "mutk0000aa"));
    }

    #[test]
    fn private_exports_are_git_ignored() {
        let ignore = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.gitignore")).unwrap();
        assert!(ignore.lines().any(|l| l.trim() == "src-tauri/evals/private/"));
    }
}
