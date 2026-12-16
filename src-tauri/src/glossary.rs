//! The company's words: product and competitor names, abbreviations, people.
//! The speech model can't be told about them, so each transcript line is
//! corrected after it is written: a word or group of words that is spelled
//! or sounds like a glossary term is replaced by the term ("sneak" → "Snyk",
//! "nor vant" → "Norvant", "a c r" → "ACR", "github" → "GitHub").
//!
//! Terms come from the glossary the
//! user keeps (with "heard as" spellings, learned from corrections), the
//! battlecards, the project brief and profile, and names written in the
//! knowledge base. Local, microseconds per line.
//!
//! How far a term is trusted decides what it may replace (`Trust`): the
//! glossaries and the call's own names replace near misses by sound; a name
//! found in the documents replaces only what is not a word; an abbreviation
//! found there replaces only what the transcript already wrote as a name.
//! Everyday words of the app's three languages are never replaced by sound.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[path = "glossary_words.rs"]
mod lists;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// A term the user added, with what the transcript writes instead.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Term {
    pub text: String,
    /// Spellings the transcript used for it ("sneak"): always replaced.
    #[serde(default, alias = "heardAs")]
    pub heard_as: Vec<String>,
}

/// The user's glossary, saved as JSON.
pub struct GlossaryFile {
    path: PathBuf,
}

impl GlossaryFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Vec<Term> {
        crate::vault::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, terms: &[Term]) -> Result<Vec<Term>> {
        let mut out: Vec<Term> = Vec::new();
        for t in terms {
            let text = t.text.trim().chars().take(80).collect::<String>();
            if key(&text).is_empty() {
                continue;
            }
            let mut heard: Vec<String> = t
                .heard_as
                .iter()
                .map(|h| h.trim().chars().take(80).collect::<String>())
                .filter(|h| !key(h).is_empty() && key(h) != key(&text))
                .collect();
            heard.dedup_by(|a, b| key(a) == key(b));
            match out.iter_mut().find(|o| key(&o.text) == key(&text)) {
                Some(o) => {
                    for h in heard {
                        if !o.heard_as.iter().any(|x| key(x) == key(&h)) {
                            o.heard_as.push(h);
                        }
                    }
                }
                None => out.push(Term { text, heard_as: heard }),
            }
        }
        out.sort_by_key(|t| t.text.to_lowercase());
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::vault::write(&self.path, serde_json::to_vec_pretty(&out)?)?;
        Ok(out)
    }

    /// Where the found terms the user switched off are kept: `glossary-off.json`,
    /// `glossary-off-<org>.json` (encrypted like the glossary: see vault.rs).
    fn off_path(&self) -> PathBuf {
        let name = self.path.file_name().and_then(|n| n.to_str()).unwrap_or("glossary.json");
        self.path.with_file_name(name.replacen("glossary", "glossary-off", 1))
    }

    /// The found terms the user switched off.
    pub fn load_off(&self) -> Vec<String> {
        crate::vault::read(&self.off_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Switch a found term off (never used on this Mac) or back on.
    pub fn set_off(&self, term: &str, off: bool) -> Result<Vec<String>> {
        let mut list = self.load_off();
        list.retain(|t| key(t) != key(term));
        if off && !key(term).is_empty() {
            list.push(term.trim().chars().take(80).collect());
        }
        list.sort_by_key(|t| t.to_lowercase());
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::vault::write(&self.off_path(), serde_json::to_vec_pretty(&list)?)?;
        Ok(list)
    }

    /// A correction made in a transcript: `heard` should have been `term`.
    pub fn learn(&self, heard: &str, term: &str) -> Result<Vec<Term>> {
        let mut terms = self.load();
        terms.push(Term { text: term.trim().to_string(), heard_as: vec![heard.trim().to_string()] });
        self.save(&terms)
    }
}

/// Lowercase letters and digits only: "Azure-DevOps" → "azuredevops".
pub fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// A lowercase letter without its accent: "é" → "e", "ñ" → "n".
fn plain_letter(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// `key` without accents, to compare spellings across languages: "Vérakode" → "verakode".
fn plain_key(s: &str) -> String {
    key(s).chars().map(plain_letter).collect()
}

/// The words of a phrase, lowercase, without punctuation.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| key(w))
        .filter(|w| !w.is_empty())
        .collect()
}

/// An abbreviation said letter by letter: "ACR", "SBOM", "CI/CD" is not one.
fn is_acronym(term: &str) -> bool {
    let n = term.chars().count();
    (2..=6).contains(&n) && term.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) && term.chars().any(|c| c.is_ascii_uppercase())
}

/// A rough key for how a word sounds: consonants, simplified, accents dropped
/// (names are said much the same in English, French and Spanish).
/// "Snyk", "sneak", "snack" → "snk"; "Norvant", "nor vant" → "nrvnt"; "vérakode" → "frkt".
pub fn sound(s: &str) -> String {
    // "ç" is always an s sound; the other accents only mark vowels.
    let w: Vec<char> = key(s).chars().map(|c| if c == 'ç' { 's' } else { plain_letter(c) }).collect();
    let mut out = String::new();
    let mut i = 0;
    let at = |j: usize| w.get(j).copied().unwrap_or(' ');
    let soft = |c: char| matches!(c, 'e' | 'i' | 'y');
    while i < w.len() {
        let c = w[i];
        let next = at(i + 1);
        let mut skip = 1;
        let code: &str = match c {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' => {
                if i == 0 {
                    "a"
                } else {
                    ""
                }
            }
            'p' if next == 'h' => {
                skip = 2;
                "f"
            }
            's' if next == 'h' => {
                skip = 2;
                "x"
            }
            's' if next == 'c' && at(i + 2) == 'h' => {
                skip = 3;
                "sk"
            }
            'c' if next == 'h' => {
                skip = 2;
                "x"
            }
            't' if next == 'h' => {
                skip = 2;
                "0"
            }
            'c' if next == 'k' => {
                skip = 2;
                "k"
            }
            'c' if soft(next) => "s",
            'k' if i == 0 && next == 'n' => "",
            'c' | 'k' | 'q' => "k",
            'g' if next == 'h' => {
                skip = 2;
                ""
            }
            'g' => "k",
            'x' => "ks",
            'z' => "s",
            'v' => "f",
            'w' if i == 0 && next == 'r' => "",
            'h' | 'w' => "",
            'd' if next == 'g' && soft(at(i + 2)) => {
                skip = 2;
                "j"
            }
            'd' => "t",
            // "bomb", "lamb": a final b after m is silent.
            'b' if i + 1 == w.len() && i > 0 && w[i - 1] == 'm' => "",
            'b' => "p",
            other => {
                let mut buf = [0u8; 4];
                let s: &str = other.encode_utf8(&mut buf);
                out.push_str(s);
                i += 1;
                continue;
            }
        };
        out.push_str(code);
        i += skip;
    }
    // Doubled sounds count once.
    let mut dedup = String::new();
    for c in out.chars() {
        if !dedup.ends_with(c) {
            dedup.push(c);
        }
    }
    dedup
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn similarity(a: &str, b: &str) -> f32 {
    let n = a.chars().count().max(b.chars().count());
    if n == 0 {
        return 0.0;
    }
    1.0 - levenshtein(a, b) as f32 / n as f32
}

struct Entry {
    /// As it should be written.
    text: String,
    /// Sound keys of the term, for near misses (empty: exact forms only).
    sounds: Vec<String>,
    /// How close the spelling must be too.
    spelling_min: f32,
    trust: Trust,
    /// Only near misses of one word ("Vipesec"), not groups of words.
    one_word: bool,
    /// An abbreviation found in the documents: see `written_as_a_name`.
    guarded: bool,
    /// Letters and digits of the term, without accents ("norvant").
    spelling: String,
}

/// Where a term comes from, and so what it may replace.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Trust {
    /// The user's glossary, a battlecard, the call's project:
    /// its spelling in any case, and near misses by sound.
    Sure,
    /// A name found in the documents ("Snyk", "Jira"): its spelling in any case, and by
    /// sound only what is not a word ("Norcard", "snik"). Never an English word for a
    /// name ("enter" is not "Entra"): that takes a "heard as" spelling, taught once.
    DocName,
    /// A product name or abbreviation found in the documents ("GitHub", "SBOM"):
    /// its spelling in another case only.
    Doc,
}

/// Fixes the glossary's words in transcript lines.
#[derive(Default)]
pub struct Corrector {
    entries: Vec<Entry>,
    /// Exact form → entry index.
    exact: HashMap<String, usize>,
    longest: usize,
    /// English words, to tell a misheard name from a word (None: names found in the
    /// documents are then matched by spelling only).
    dictionary: Option<Arc<Dictionary>>,
    /// The call is in English: only then is "not an English word" a sign of a misheard name.
    english: bool,
}

/// Everything the glossary is built from.
#[derive(Default)]
pub struct Sources<'a> {
    /// The user's own terms.
    pub glossary: &'a [Term],
    /// Battlecards, the project's people, tools and competitors.
    pub names: &'a [String],
    /// Found in the documents.
    pub mined: Mined,
    /// Found terms the user switched off: never used.
    pub off: &'a [String],
    pub dictionary: Option<Arc<Dictionary>>,
    /// The call's language ("en", "fr", "es").
    pub language: &'a str,
}

/// Fewest letters for a term to be matched by sound: short ones only exactly.
const MIN_SOUND_LETTERS: usize = 4;
/// How close the sound must be (1 = same sound key).
const SOUND_MIN: f32 = 0.8;
/// And the spelling, so a word that only shares consonants is not replaced.
const SPELLING_MIN: f32 = 0.55;
/// When the sound is only close (not the same), the spelling must be closer:
/// "suggestion" is not "Sebastian".
const SPELLING_MIN_NEAR_SOUND: f32 = 0.7;
/// A name found in the documents, for something that is not a word: the spelling must be
/// this close ("Vericode" is Veracode; "intro", missing from the word list, is not Entra).
const SPELLING_MIN_NOT_A_WORD: f32 = 0.7;
/// Words looked at together: "cube are netties".
const MAX_SPAN: usize = 3;
/// Terms given to the copilot at most.
const AI_TERMS: usize = 150;

impl Corrector {
    /// `user` terms (with their "heard as" spellings) and `names` (battlecards,
    /// the project's people and tools) are also matched by sound; `mined`
    /// terms (found in the knowledge base) only when spelled the same.
    pub fn new(user: &[Term], names: &[String], mined: &[String]) -> Self {
        Self::from(Sources { glossary: user, names, mined: Mined { terms: mined.to_vec(), names: Vec::new() }, language: "en", ..Default::default() })
    }

    pub fn from(src: Sources) -> Self {
        let mut c = Self { dictionary: src.dictionary, english: src.language == "en", ..Default::default() };
        let mut seen: HashSet<String> = HashSet::new();
        for t in src.glossary {
            c.add(&t.text, &t.heard_as, Trust::Sure, &mut seen);
        }
        // A found term that was switched off is never added (a glossary term of the same
        // spelling, added above, stays).
        seen.extend(src.off.iter().map(|t| key(t)));
        for t in src.names {
            c.add(t, &[], Trust::Sure, &mut seen);
        }
        for t in &src.mined.names {
            c.add(t, &[], Trust::DocName, &mut seen);
        }
        for t in &src.mined.terms {
            c.add(t, &[], Trust::Doc, &mut seen);
        }
        c
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The terms to tell the copilot about ("you may hear these"): not the two-letter
    /// abbreviations found in the documents (it knows "AI" and "CI"; "PA" and "NY" say
    /// nothing), and at most `AI_TERMS`, the surest first.
    pub fn terms(&self) -> Vec<String> {
        self.entries.iter().filter(|e| !(e.guarded && e.text.chars().count() < 3)).take(AI_TERMS).map(|e| e.text.clone()).collect()
    }

    fn add(&mut self, text: &str, heard_as: &[String], trust: Trust, seen: &mut HashSet<String>) {
        let by_sound = trust == Trust::Sure;
        let text = text.trim();
        let ws = words(text);
        if ws.is_empty() || ws.len() > MAX_SPAN || !seen.insert(key(text)) {
            return;
        }
        let spelling = plain_key(text);
        let guarded = trust == Trust::Doc && is_acronym(text);
        let common = ws.iter().all(|w| is_common(w));
        let mut forms = HashSet::new();
        // The term itself, in any case ("github" → "GitHub"), unless it is an
        // everyday word ("Radar"): then only the spellings given for it.
        if !common {
            forms.insert(ws.join(" "));
            if ws.len() > 1 {
                forms.insert(spelling.clone());
            }
        }
        for h in heard_as {
            let hw = words(h);
            if !hw.is_empty() && hw.len() <= MAX_SPAN {
                forms.insert(hw.join(" "));
            }
        }
        let mut sounds = Vec::new();
        let mut spelling_min = SPELLING_MIN;
        if is_acronym(text) {
            // Said letter by letter: "a c r", "a.c.r.". Two letters found in the documents
            // are too little to go on ("y a" is French, not an abbreviation).
            if !common && !(guarded && text.chars().count() < 3) {
                forms.insert(text.chars().map(|ch| ch.to_lowercase().to_string()).collect::<Vec<_>>().join(" "));
            }
            // Or as a word ("s bomb" for SBOM): closer spelling needed, "spam" is not SBOM.
            if !common && text.chars().count() >= 4 {
                sounds.push(sound(text));
                spelling_min = 0.6;
            }
        } else if !common && spelling.chars().count() >= MIN_SOUND_LETTERS {
            sounds.push(sound(text));
        }
        let doc_name = trust == Trust::DocName;
        // Names from the knowledge base written with inner capitals ("VibeSec")
        // are distinctive enough to match a one-word near miss ("Vipesec").
        // Same sound and close spelling only: "opened" is not OpenID, "service" not ServiceNow.
        let camel = !by_sound && !is_acronym(text) && ws.len() == 1 && text.chars().skip(1).any(|c| c.is_uppercase()) && spelling.chars().count() >= 6;
        if camel {
            spelling_min = 0.7;
        }
        // A short sound key matches too many words.
        sounds.retain(|s| (by_sound || doc_name || camel) && s.chars().count() >= 3);
        let i = self.entries.len();
        for f in &forms {
            self.exact.entry(f.clone()).or_insert(i);
            self.longest = self.longest.max(f.split(' ').count());
        }
        self.entries.push(Entry { text: text.to_string(), sounds, spelling, spelling_min, trust, one_word: camel, guarded });
    }

    /// The line with the glossary's words fixed.
    pub fn fix(&self, line: &str) -> String {
        self.fix_with(line, true)
    }

    /// Only the exact spellings (a correction applied to a saved transcript).
    pub fn fix_exact(&self, line: &str) -> String {
        self.fix_with(line, false)
    }

    fn fix_with(&self, line: &str, by_sound: bool) -> String {
        if self.entries.is_empty() {
            return line.to_string();
        }
        let toks = tokens(line);
        if toks.is_empty() {
            return line.to_string();
        }
        let mut out = String::new();
        let mut i = 0;
        while i < toks.len() {
            match self.best_at(&toks, i, by_sound) {
                Some((n, entry, plural)) => {
                    let first = &toks[i];
                    let last = &toks[i + n - 1];
                    out.push_str(&first.before);
                    out.push_str(&self.entries[entry].text);
                    if plural {
                        out.push('s');
                    }
                    out.push_str(&last.after);
                    i += n;
                }
                None => {
                    let t = &toks[i];
                    out.push_str(&t.before);
                    out.push_str(&t.core);
                    out.push_str(&t.after);
                    i += 1;
                }
            }
        }
        out
    }

    /// The longest, closest glossary match starting at word `i`: (words, entry, plural).
    fn best_at(&self, toks: &[Tok], i: usize, by_sound: bool) -> Option<(usize, usize, bool)> {
        if toks[i].key.is_empty() {
            return None;
        }
        let max = MAX_SPAN.max(self.longest).min(toks.len() - i);
        // Exact forms first, longest first.
        for n in (1..=max).rev() {
            let span = &toks[i..i + n];
            // Punctuation inside a group of words ends it ("Snyk. Next").
            if span[..n - 1].iter().any(|t| t.breaks) || span.iter().any(|t| t.key.is_empty()) {
                continue;
            }
            let joined = span.iter().map(|t| t.key.as_str()).collect::<Vec<_>>().join(" ");
            if let Some(&e) = self.exact.get(&joined) {
                // One word for an abbreviation found in the documents: only when the
                // transcript wrote it as a name ("Sast"), never a word ("eu", "Pat").
                if self.entries[e].guarded && n == 1 && !written_as_a_name(&span[0], &joined) {
                    continue;
                }
                if self.entries[e].text != span.iter().map(|t| t.core.as_str()).collect::<Vec<_>>().join(" ") || n > 1 {
                    return Some((n, e, false));
                }
                return None; // already written as the term
            }
            // "CVEs", "PRs": the term plus a plural s.
            if let Some(stem) = joined.strip_suffix('s') {
                if let Some(&e) = self.exact.get(stem) {
                    let entry = &self.entries[e];
                    if entry.guarded && n == 1 && !(written_as_a_name(&span[0], &joined) && written_as_a_name(&span[0], stem)) {
                        continue;
                    }
                    // "SAS" is not the plural of a two-letter abbreviation found in the docs.
                    if is_acronym(&entry.text) && (entry.trust == Trust::Sure || entry.text.chars().count() >= 3) {
                        return Some((n, e, true));
                    }
                }
            }
        }
        if !by_sound {
            return None;
        }
        // Then near misses by sound.
        let mut best: Option<(f32, usize, usize)> = None;
        for n in (1..=MAX_SPAN.min(toks.len() - i)).rev() {
            let span = &toks[i..i + n];
            // Only spans with a word that isn't everyday English: "with" is never "Wiz".
            if span.iter().all(|t| is_common(&t.key)) {
                continue;
            }
            // Numbers are left alone.
            if span.iter().any(|t| t.key.chars().all(|c| c.is_ascii_digit())) {
                continue;
            }
            // A group never starts or ends with a small everyday word: "service our" is not ServiceNow.
            if n > 1 && [&span[0], &span[n - 1]].iter().any(|t| t.key.chars().count() <= 3 && is_common(&t.key)) {
                continue;
            }
            if span[..n - 1].iter().any(|t| t.breaks) || span.iter().any(|t| t.key.is_empty()) {
                continue;
            }
            let spelling: String = plain_key(&span.iter().map(|t| t.key.as_str()).collect::<String>());
            let heard = sound(&spelling);
            // Every word must count: "Nor cart we" is "nor vant" plus a word.
            if n > 1 {
                let without_last: String = span[..n - 1].iter().map(|t| t.key.as_str()).collect();
                let without_first: String = span[1..].iter().map(|t| t.key.as_str()).collect();
                if sound(&without_last) == heard || sound(&without_first) == heard {
                    continue;
                }
            }
            // The model capitalises what it takes for a name ("Vipesec", not "opened"):
            // names from the docs only replace such a word, mid-sentence.
            let named = n == 1 && i > 0 && !toks[i - 1].breaks && span[0].core.chars().next().is_some_and(|c| c.is_uppercase());
            // Is one of the words not a word at all ("Norcard", "netties")? Looked up only
            // when a name found in the documents sounds the same.
            let mut not_a_word: Option<bool> = None;
            for (e, entry) in self.entries.iter().enumerate() {
                if entry.one_word && !named {
                    continue;
                }
                let doc_name = entry.trust == Trust::DocName;
                for s in &entry.sounds {
                    let s_sim = similarity(&heard, s);
                    if s_sim < SOUND_MIN || heard.chars().count() < 3 || ((entry.one_word || doc_name) && s_sim < 1.0) {
                        continue;
                    }
                    if doc_name && !named && !*not_a_word.get_or_insert_with(|| self.has_a_non_word(span)) {
                        continue;
                    }
                    let sp = similarity(&spelling, &entry.spelling);
                    if sp < entry.spelling_min || (s_sim < 1.0 && sp < SPELLING_MIN_NEAR_SOUND) || (doc_name && !named && sp < SPELLING_MIN_NOT_A_WORD) {
                        continue;
                    }
                    // A whole span must sound like the term: no half-word matches.
                    let len_ratio = spelling.chars().count() as f32 / entry.spelling.chars().count().max(1) as f32;
                    if !(0.6..=2.2).contains(&len_ratio) {
                        continue;
                    }
                    let score = s_sim + 0.3 * sp + 0.01 * n as f32;
                    if best.is_none_or(|(b, _, _)| score > b) {
                        best = Some((score, n, e));
                    }
                }
            }
        }
        best.map(|(_, n, e)| (n, e, false))
    }

    /// One of these words is not an English word, on an English call: the sign of a
    /// misheard name. False without the dictionary or in another language (French and
    /// Spanish words are not in it).
    fn has_a_non_word(&self, span: &[Tok]) -> bool {
        match &self.dictionary {
            Some(d) if self.english => span.iter().any(|t| t.key.chars().count() >= 4 && !is_common(&t.key) && !d.ordinary(&t.key)),
            _ => false,
        }
    }
}

/// The transcript wrote this word as a name: with a capital, and it is neither an
/// everyday word that starts a sentence ("Eu", "Os", "Ad") nor a first name ("Pat").
fn written_as_a_name(tok: &Tok, key: &str) -> bool {
    tok.core.chars().any(|c| c.is_uppercase()) && !is_common(key) && !is_first_name(key)
}

/// A word with the punctuation around it.
struct Tok {
    before: String,
    core: String,
    after: String,
    key: String,
    /// Ends a clause (",", ".", "?"…): a term never spans it.
    breaks: bool,
}

fn tokens(line: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut pending_space = String::new();
    for (idx, raw) in line.split(' ').enumerate() {
        if raw.is_empty() {
            pending_space.push(' ');
            continue;
        }
        let start = raw.find(|c: char| c.is_alphanumeric()).unwrap_or(raw.len());
        let end = raw.rfind(|c: char| c.is_alphanumeric()).map(|e| e + raw[e..].chars().next().unwrap().len_utf8()).unwrap_or(start);
        let (lead, rest) = raw.split_at(start);
        let (core, trail) = rest.split_at(end.saturating_sub(start).min(rest.len()));
        // "Snyk's": the possessive stays with the word, outside the match.
        let mut core = core.to_string();
        let mut tail = String::new();
        for suf in ["'s", "’s"] {
            if core.len() > suf.len() && core.to_lowercase().ends_with(suf) {
                let cut = core.len() - suf.len();
                tail = core[cut..].to_string();
                core.truncate(cut);
                break;
            }
        }
        tail.push_str(trail);
        let before = format!("{}{}{}", if idx > 0 { " " } else { "" }, pending_space, lead);
        pending_space.clear();
        let breaks = core.is_empty() || tail.chars().any(|c| matches!(c, '.' | ',' | '?' | '!' | ';' | ':' | '…'));
        out.push(Tok { before, key: key(&core), core, after: tail, breaks });
    }
    // Words of only punctuation ("-") stay as they are.
    out
}

/// Terms found in the knowledge base.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mined {
    /// Names written with inner capitals ("VibeSec", "GitHub") and abbreviations ("SBOM").
    pub terms: Vec<String>,
    /// Other names ("Snyk", "Jira", "Kubernetes"): always written with a capital, and not
    /// English words. Empty without the dictionary.
    pub names: Vec<String>,
}

/// Most names kept, the most written first.
const MAX_MINED_NAMES: usize = 150;

/// The terms written in the knowledge base, each seen at least three times. Only prose
/// is read: code blocks, `code`, links and command lines are skipped, so identifiers
/// ("fileType", "-ExecutionPolicy", "$InstallRoot", ".ToString()") are not terms, nor
/// are constants written in capitals that are also plain words ("SECRET", "ACTIVE").
pub fn terms_in_text(texts: &[String], dictionary: Option<&Dictionary>) -> Mined {
    let mut counts: HashMap<String, usize> = HashMap::new();
    // How often each word is written in lowercase or with a capital first ("secret", "Secret").
    let mut plain: HashMap<String, usize> = HashMap::new();
    // "Snyk": with a capital (anywhere, and inside a sentence), and "snyk" in lowercase.
    let mut capital: HashMap<String, (usize, usize)> = HashMap::new();
    let mut lower: HashMap<String, usize> = HashMap::new();
    for t in texts {
        let mut in_code = false;
        for raw in t.lines() {
            let start = raw.trim_start();
            if start.starts_with("```") || start.starts_with("~~~") {
                in_code = !in_code;
                continue;
            }
            if in_code {
                continue;
            }
            let heading = start.starts_with('#');
            let line = prose(raw);
            let chars: Vec<char> = line.chars().collect();
            let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_');
            let mut i = 0;
            while i < chars.len() {
                if !part(chars[i]) {
                    i += 1;
                    continue;
                }
                let from = i;
                while i < chars.len() && part(chars[i]) {
                    i += 1;
                }
                let run = &chars[from..i];
                // A flag, a method or a variable: "-NoProfile", ".ToString(", "$taskName", "name=".
                let before = from.checked_sub(1).map(|j| chars[j]);
                let after = chars.get(i).copied();
                if matches!(run[0], '-' | '.' | '_') || before.is_some_and(|c| matches!(c, '$' | '\\' | '@' | '=' | '<')) || after.is_some_and(|c| matches!(c, '(' | '=' | '\\')) {
                    continue;
                }
                let w: String = run.iter().collect();
                let w = w.trim_matches(|c: char| c == '-' || c == '.');
                let n = w.chars().count();
                if !(2..=20).contains(&n) || w.contains(['-', '.', '_']) || w.chars().any(|c| c.is_ascii_digit() || !c.is_alphanumeric()) {
                    continue;
                }
                let first_upper = w.chars().next().is_some_and(|c| c.is_uppercase());
                let rest_lower = w.chars().skip(1).all(|c| c.is_lowercase());
                if rest_lower {
                    *plain.entry(w.to_lowercase()).or_default() += 1;
                    if !first_upper {
                        *lower.entry(w.to_string()).or_default() += 1;
                    } else if n >= 4 {
                        // Inside a sentence: after a word or a comma, not at the start of a
                        // sentence, a heading, a list item, a table cell or bold text.
                        let prev = chars[..from].iter().rev().find(|c| !c.is_whitespace());
                        let inside = !heading && prev.is_some_and(|c| c.is_alphanumeric() || matches!(c, ',' | ';' | ')'));
                        let e = capital.entry(w.to_string()).or_default();
                        e.0 += 1;
                        e.1 += usize::from(inside);
                    }
                    continue;
                }
                let inner_cap = first_upper && n >= 4 && w.chars().skip(1).any(|c| c.is_uppercase()) && w.chars().filter(|c| c.is_lowercase()).count() >= 2;
                if inner_cap || is_acronym(w) {
                    *counts.entry(w.to_string()).or_default() += 1;
                }
            }
        }
    }
    let mut out: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(w, n)| *n >= 3 && !is_common(&key(w)))
        // A capitals word that is mostly written as a plain word is a code constant.
        .filter(|(w, n)| !is_acronym(w) || plain.get(&w.to_lowercase()).copied().unwrap_or(0) < *n)
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let terms = out.into_iter().take(300).map(|(w, _)| w).collect();
    // Names: written with a capital inside sentences, (almost) never in lowercase, and
    // not a word ("Monday", "Security" and "Findings" are words; "Snyk" is not).
    let mut names: Vec<(String, usize)> = match dictionary {
        Some(d) => capital
            .into_iter()
            .filter(|(w, (all, inside))| {
                let k = w.to_lowercase();
                *inside >= 3 && lower.get(&k).copied().unwrap_or(0) * 10 <= *all && !is_common(&k) && !d.ordinary(&k)
            })
            .map(|(w, (_, inside))| (w, inside))
            .collect(),
        None => Vec::new(),
    };
    names.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Mined { terms, names: names.into_iter().take(MAX_MINED_NAMES).map(|(w, _)| w).collect() }
}

/// A line of a document without what isn't prose: `code`, link targets, web addresses.
fn prose(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if in_code {
            continue;
        } else if c == ']' && chars.peek() == Some(&'(') {
            // "[Snyk](https://…)": the name stays, the address goes.
            for d in chars.by_ref() {
                if d == ')' {
                    break;
                }
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.split(' ').map(|w| if w.contains("://") || w.starts_with("www.") { "" } else { w }).collect::<Vec<_>>().join(" ")
}

/// English words, to tell a name from a word. Read from the Mac's own word list
/// (`/usr/share/dict/words`, on every Mac); kept as hashes, about 2 MB.
pub struct Dictionary {
    hashes: Vec<u64>,
}

impl Dictionary {
    /// One word per line.
    pub fn from_words(text: &str) -> Self {
        let mut hashes: Vec<u64> = text.lines().map(|w| word_hash(&w.trim().to_lowercase())).collect();
        hashes.sort_unstable();
        hashes.dedup();
        Self { hashes }
    }

    fn has(&self, word: &str) -> bool {
        self.hashes.binary_search(&word_hash(word)).is_ok()
    }

    /// A lowercase word is English, as written or without an ending ("findings",
    /// "policies", "sneaking"): the list has few plurals and verb forms.
    pub fn ordinary(&self, word: &str) -> bool {
        if self.has(word) {
            return true;
        }
        const ENDINGS: &[(&str, &str)] =
            &[("ies", "y"), ("es", ""), ("s", ""), ("ed", ""), ("ed", "e"), ("d", ""), ("ing", ""), ("ing", "e"), ("ly", ""), ("ers", ""), ("er", ""), ("er", "e")];
        ENDINGS.iter().any(|(end, with)| word.strip_suffix(end).is_some_and(|stem| stem.chars().count() >= 3 && self.has(&format!("{stem}{with}"))))
    }
}

/// FNV-1a.
fn word_hash(word: &str) -> u64 {
    word.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// The Mac's English word list, read once (None when it isn't there: names are then
/// found by their spelling only).
pub fn dictionary() -> Option<Arc<Dictionary>> {
    static WORDS: OnceLock<Option<Arc<Dictionary>>> = OnceLock::new();
    WORDS
        .get_or_init(|| {
            // vault: plain (the Mac's own word list, not Apartee's data).
            let words = std::fs::read_to_string(Path::new("/usr/share/dict/words")); // vault: plain
            let d = words.ok().map(|t| Arc::new(Dictionary::from_words(&t)));
            if d.is_none() {
                log::warn!("glossary: no English word list on this Mac, names in the documents are matched by spelling only");
            }
            d
        })
        .clone()
}

/// The name a profile or brief line starts with: "Henrik, platform lead: Azure" →
/// "Henrik", "Snyk as current SAST tool" → "Snyk"; None when it starts lowercase.
pub fn name_in(item: &str) -> Option<String> {
    let head = item.split([',', ':', '(', ';']).next()?.split(" - ").next()?.split(" — ").next()?.trim();
    let ws: Vec<&str> = head
        .split_whitespace()
        .take_while(|w| w.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit()))
        .take(MAX_SPAN)
        .collect();
    (!ws.is_empty()).then(|| ws.join(" "))
}

/// A phrase made only of everyday words ("with"): a correction of it is
/// right for one line, not for every call.
pub fn is_everyday(phrase: &str) -> bool {
    let ws = words(phrase);
    !ws.is_empty() && ws.iter().all(|w| is_common(w))
}

/// Everyday words of the app's languages (English, French, Spanish): never replaced
/// by sound, and terms that are one ("Radar", "Cursor") are only fixed from their
/// "heard as" spellings.
fn is_common(w: &str) -> bool {
    [lists::COMMON_EN, lists::COMMON_FR, lists::COMMON_ES].iter().any(|l| l.binary_search(&w).is_ok())
}

/// A short first name ("pat", "oscar"), lowercase.
fn is_first_name(w: &str) -> bool {
    lists::FIRST_NAMES.binary_search(&w).is_ok()
}

/// A term to spell in the calls already saved: the same term with only the "heard as"
/// spellings that are safe to replace everywhere. An everyday word ("with" for "Wiz")
/// may be right on the next calls, where the user reads along; it is never replaced
/// in every past call.
pub fn for_past_calls(term: &Term) -> Term {
    Term { text: term.text.clone(), heard_as: term.heard_as.iter().filter(|h| !is_everyday(h)).cloned().collect() }
}

/// A correction worth remembering for the next calls: a name or an abbreviation
/// ("sneak" → "Snyk", "s bomb" → "SBOM"), not a reworded sentence ("weather" →
/// "whether") and not an everyday word ("with" → "Wiz": right in one line only).
pub fn worth_learning(heard: &str, term: &str) -> bool {
    !is_everyday(heard) && !is_everyday(term) && term.chars().any(|c| c.is_uppercase() || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixer(user: &[(&str, &[&str])], found: &[&str]) -> Corrector {
        let user: Vec<Term> = user.iter().map(|(t, h)| Term { text: t.to_string(), heard_as: h.iter().map(|s| s.to_string()).collect() }).collect();
        Corrector::new(&user, &found.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[])
    }

    #[test]
    fn knowledge_terms_only_fix_their_spelling() {
        let c = Corrector::new(&[], &[], &["ServiceNow".into(), "AppScan".into(), "SAST".into()]);
        assert_eq!(c.fix("We service our customers. Our Sast and servicenow."), "We service our customers. Our SAST and ServiceNow.");
        assert_eq!(c.fix("Our NPI scan"), "Our NPI scan");
        let c = Corrector::new(&[], &[], &["VibeSec".into(), "ServiceNow".into(), "OpenID".into()]);
        assert_eq!(c.fix("Moving to Vipesec now"), "Moving to VibeSec now");
        assert_eq!(c.fix("We service now, it opened."), "We service now, it opened.");
        assert_eq!(c.fix("Vipesec is new"), "Vipesec is new");
    }

    #[test]
    fn groups_do_not_take_small_words() {
        let c = fixer(&[], &["IntelliJ", "Norvant"]);
        assert_eq!(c.fix("Based in Tel Aviv"), "Based in Tel Aviv");
        assert_eq!(c.fix("Here at nor vant we"), "Here at Norvant we");
    }

    #[test]
    fn common_list_is_sorted() {
        for list in [lists::COMMON_EN, lists::COMMON_FR, lists::COMMON_ES, lists::FIRST_NAMES] {
            assert!(list.windows(2).all(|w| w[0] < w[1]), "the word lists must stay sorted for binary search");
        }
    }

    #[test]
    fn sound_keys() {
        assert_eq!(sound("Snyk"), sound("sneak"));
        assert_eq!(sound("Norvant"), sound("nor vant"));
        assert_eq!(sound("Kubernetes"), sound("cubernetties"));
    }

    #[test]
    fn spelling_and_case_are_fixed() {
        let c = fixer(&[], &["GitHub", "Azure DevOps", "Snyk", "SBOM"]);
        assert_eq!(c.fix("We use github and azure devops."), "We use GitHub and Azure DevOps.");
        assert_eq!(c.fix("Compared to snyk's scanner"), "Compared to Snyk's scanner");
        assert_eq!(c.fix("Do you have an sbom?"), "Do you have an SBOM?");
    }

    #[test]
    fn near_misses_by_sound() {
        let c = fixer(&[], &["Snyk", "Norvant", "Kubernetes", "Checkmarx"]);
        assert_eq!(c.fix("We moved from sneak last year."), "We moved from Snyk last year.");
        assert_eq!(c.fix("Here at nor vant we"), "Here at Norvant we");
        assert_eq!(c.fix("Running on cube or netties."), "Running on Kubernetes.");
        assert_eq!(c.fix("Did you look at check marks?"), "Did you look at Checkmarx?");
    }

    #[test]
    fn everyday_words_are_left_alone() {
        let c = fixer(&[], &["Wiz", "Snyk", "NX", "Radar", "IT"]);
        assert_eq!(c.fix("I was with the team."), "I was with the team.");
        assert_eq!(c.fix("Check the radar."), "Check the radar.");
        // Short names only exactly.
        assert_eq!(c.fix("We use wiz and nx."), "We use Wiz and NX.");
    }

    #[test]
    fn heard_as_spellings_always_apply() {
        let c = fixer(&[("Snyk", &["snack"]), ("Radar", &["ray dar"])], &[]);
        assert_eq!(c.fix("Versus snack, our ray dar view."), "Versus Snyk, our Radar view.");
    }

    #[test]
    fn abbreviations_said_letter_by_letter() {
        let c = fixer(&[], &["ACR", "POC", "CVE", "SBOM"]);
        assert_eq!(c.fix("Images in a c r for the p o c."), "Images in ACR for the POC.");
        assert_eq!(c.fix("All the cves are listed."), "All the CVEs are listed.");
        assert_eq!(c.fix("An s bomb export."), "An SBOM export.");
    }

    #[test]
    fn terms_do_not_cross_punctuation() {
        let c = fixer(&[], &["Norvant"]);
        assert_eq!(c.fix("Nor. Cart is here."), "Nor. Cart is here.");
    }

    #[test]
    fn found_terms_and_names() {
        let kb = vec![
            "VibeSec finds it. VibeSec again, VibeSec. SBOM, SBOM and SBOM. Once Unique. IT and IT and IT. \
             SECRET SECRET SECRET, a secret, the secret, Secret, secret. fileType fileType fileType. Write-Host Write-Host Write-Host."
                .to_string(),
        ];
        let t = terms_in_text(&kb, None);
        assert_eq!(t.terms, vec!["SBOM".to_string(), "VibeSec".to_string()]);
        assert_eq!(name_in("Henrik, platform lead: Azure coverage"), Some("Henrik".into()));
        assert_eq!(name_in("Azure DevOps (primary) and GitHub"), Some("Azure DevOps".into()));
        assert_eq!(name_in("Snyk as current SAST tool"), Some("Snyk".into()));
        assert_eq!(name_in("they want fewer duplicate findings"), None);
    }

    /// A small English word list, as the Mac's would answer.
    fn english() -> Arc<Dictionary> {
        Arc::new(Dictionary::from_words("snake\nsneak\nenter\ncheck\nmark\nfinding\npolicy\nmonday\nsecurity\nplatform\nuse\nlast\nyear\nmove"))
    }

    fn with_documents(names: &[&str], terms: &[&str], language: &str) -> Corrector {
        let mined = Mined { terms: terms.iter().map(|s| s.to_string()).collect(), names: names.iter().map(|s| s.to_string()).collect() };
        Corrector::from(Sources { mined, dictionary: Some(english()), language, ..Default::default() })
    }

    /// The bug of 0.1.34 and before: abbreviations found in the documents replaced
    /// everyday French, Spanish and English words and first names.
    #[test]
    fn abbreviations_from_documents_never_replace_words() {
        let c = with_documents(&[], &["EU", "TA", "SA", "OS", "PA", "PAN", "AD", "PAT", "OSCAR", "JAR", "RAM", "NY", "EVA", "SAST", "PHP", "NX", "CVE"], "fr");
        for line in [
            "j'ai eu un souci avec ta question sur sa société et pas de pan",
            "Eu égard à ta demande. Ta question est bonne. Sa réponse aussi.",
            "os digo que ya está en la pa",
            "Os lo digo. Pan y agua.",
            "il n'y a pas de souci",
            "I saw an ad from Pat and Oscar about a jar and more ram",
            "Ad spend is up. Pat agrees, Eva too.",
            "we talked about nx and sast",
        ] {
            assert_eq!(c.fix(line), line);
        }
        // What the transcript wrote as a name is still spelled right.
        assert_eq!(c.fix("Our Sast and Php scans. Nx does both, and the Cves too."), "Our SAST and PHP scans. NX does both, and the CVEs too.");
        assert_eq!(c.fix("The c v e list"), "The CVE list");
        // The same abbreviation in a glossary is the user's word: always spelled.
        let own = fixer(&[("NX", &[])], &[]);
        assert_eq!(own.fix("we talked about nx"), "we talked about NX");
    }

    #[test]
    fn names_from_documents_replace_only_what_is_not_a_word() {
        let c = with_documents(&["Snyk", "Veracode", "Entra", "Terraform", "Jira"], &[], "en");
        assert_eq!(c.fix("we use snik and Vericode with taraform and jira"), "we use Snyk and Veracode with Terraform and Jira");
        // English words are left: teaching "heard as" once is the way.
        assert_eq!(c.fix("we use sneak and then enter the snake"), "we use sneak and then enter the snake");
        // Unless the transcript took the word for a name, inside a sentence.
        assert_eq!(c.fix("we used Snake last year"), "we used Snyk last year");
        assert_eq!(c.fix("Snake is long. Enter here."), "Snake is long. Enter here.");
        // On a French or Spanish call nothing says what is a word: spelling and names only.
        let fr = with_documents(&["Snyk", "Veracode"], &[], "fr");
        assert_eq!(fr.fix("nous utilisons snik et snyk depuis Vericode"), "nous utilisons snik et Snyk depuis Veracode");
        // Without the word list, the same.
        let none = Corrector::from(Sources { mined: Mined { terms: vec![], names: vec!["Snyk".into()] }, language: "en", ..Default::default() });
        assert_eq!(none.fix("we use snik and snyk"), "we use snik and Snyk");
    }

    #[test]
    fn accents_do_not_change_the_sound() {
        assert_eq!(sound("vérakode"), sound("Veracode"));
        assert_eq!(sound("garçon"), sound("garson"));
        let c = fixer(&[], &["Veracode", "Norvant"]);
        assert_eq!(c.fix("on utilise vérakode chez norvante"), "on utilise Veracode chez Norvant");
    }

    #[test]
    fn documents_are_read_as_prose() {
        let doc = "\
# Snyk And Jira Setup\n\
We compared it with Snyk last year, and Snyk again; teams on Snyk and Jira move to NX. People use Jira daily, or Jira Cloud.\n\
On Monday the Security team met; on Monday again, then Monday. The Security Platform, a Security review, more Security.\n\
Our security platform has findings. Many Findings, the Findings page, some Findings.\n\
```powershell\nStart -ExecutionPolicy Bypass -ExecutionPolicy x -ExecutionPolicy y\n$InstallRoot = 1; $InstallRoot; $InstallRoot\n```\n\
Run `ToString` and `ToString` and `ToString`. See [GitHub](https://github.com/ServiceNow/ServiceNow/ServiceNow), GitHub and GitHub.\n\
Flags: -NoProfile, -NoProfile and -NoProfile. Call x.ToString(), y.ToString() and z.ToString().\n\
SBOM, SBOM and SBOM.";
        let found = terms_in_text(&[doc.to_string()], Some(&english()));
        assert_eq!(found.terms, vec!["GitHub".to_string(), "SBOM".to_string()]);
        assert_eq!(found.names, vec!["Jira".to_string(), "Snyk".to_string()]);
        assert_eq!(terms_in_text(&[doc.to_string()], None).names, Vec::<String>::new());
    }

    #[test]
    fn switched_off_terms_are_not_used() {
        let mined = Mined { terms: vec!["SAST".into(), "GitHub".into()], names: vec![] };
        let off = vec!["sast".to_string(), "Snyk".to_string()];
        let own = vec![Term { text: "Snyk".into(), heard_as: vec![] }];
        let c = Corrector::from(Sources { glossary: &own, names: &["Wiz".to_string()], mined, off: &off, language: "en", ..Default::default() });
        // "SAST" was found and switched off; "Snyk" is in the glossary, so it stays.
        assert_eq!(c.fix("Our Sast on github, wiz and snyk"), "Our Sast on GitHub, Wiz and Snyk");
    }

    #[test]
    fn the_copilot_is_told_the_useful_terms() {
        let c = with_documents(&["Snyk"], &["GitHub", "PA", "NY", "SBOM"], "en");
        assert_eq!(c.terms(), vec!["Snyk".to_string(), "GitHub".to_string(), "SBOM".to_string()]);
    }

    #[test]
    fn only_names_are_learned_from_corrections() {
        assert!(worth_learning("sneak", "Snyk"));
        assert!(worth_learning("s bomb", "SBOM"));
        assert!(worth_learning("log for j", "Log4j"));
        // A reworded sentence, or an everyday word: that line only.
        assert!(!worth_learning("weather", "whether"));
        assert!(!worth_learning("Weather", "Whether"));
        assert!(!worth_learning("principle", "principal"));
        assert!(!worth_learning("with", "Wiz"));
        assert!(!worth_learning("avec", "Aveq"));
    }

    #[test]
    fn past_calls_never_get_an_everyday_word_replaced() {
        let t = Term { text: "Wiz".into(), heard_as: vec!["with".into(), "whiz".into(), "avec".into()] };
        assert_eq!(for_past_calls(&t), Term { text: "Wiz".into(), heard_as: vec!["whiz".into()] });
        let c = Corrector::new(&[for_past_calls(&t)], &[], &[]);
        assert_eq!(c.fix_exact("I was with whiz and wiz, close to wis"), "I was with Wiz and Wiz, close to wis");
    }

    #[test]
    fn found_terms_are_switched_off_per_glossary() {
        let dir = std::env::temp_dir().join(format!("apartee-gloss-off-{}", std::process::id()));
        let f = GlossaryFile::new(dir.join("glossary-org1.json"));
        assert_eq!(f.load_off(), Vec::<String>::new());
        f.set_off("PAT", true).unwrap();
        assert_eq!(f.set_off("Entra", true).unwrap(), vec!["Entra".to_string(), "PAT".to_string()]);
        assert!(dir.join("glossary-off-org1.json").exists());
        assert_eq!(f.set_off("pat", false).unwrap(), vec!["Entra".to_string()]);
        assert_eq!(f.load(), Vec::<Term>::new(), "the glossary itself is another file");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn glossary_file_learns_corrections() {
        let dir = std::env::temp_dir().join(format!("apartee-gloss-{}", std::process::id()));
        let f = GlossaryFile::new(dir.join("glossary.json"));
        f.save(&[Term { text: "Snyk".into(), heard_as: vec![] }]).unwrap();
        let terms = f.learn("sneak", "Snyk").unwrap();
        assert_eq!(terms, vec![Term { text: "Snyk".into(), heard_as: vec!["sneak".into()] }]);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The glossary on real transcripts, to measure it before a release (by hand: real calls
/// are never committed). One line of transcript per line of APARTEE_GLOSS_IN:
///   APARTEE_DATA="$HOME/Library/Application Support/com.apartee.app" \
///   APARTEE_KB_DIR="$APARTEE_DATA/knowledge" APARTEE_TERMS="Norvant, Kjartan" \
///   APARTEE_GLOSS_IN=lines.txt APARTEE_GLOSS_OUT=fixed.txt \
///   cargo test --lib glossary_on_a_transcript -- --ignored --nocapture
/// APARTEE_DATA reads the encrypted knowledge with this Mac's key (the Keychain asks);
/// APARTEE_KB_TEXT=<folder of plain .md files> replaces both; APARTEE_TERMS stands for
/// the call's own names (the brief's people, the prospect); APARTEE_LANG is the call's
/// language (default "en"); APARTEE_PROFILE a project's profile.json. It prints the terms
/// and every kind of change with how often it was made: read them all, each one is either
/// a word spelled right or a word damaged.
#[cfg(test)]
mod measure {
    #[test]
    #[ignore]
    fn glossary_on_a_transcript() {
        if let Ok(d) = std::env::var("APARTEE_DATA") {
            crate::vault::use_keychain_key(std::path::Path::new(&d));
        }
        // APARTEE_KB_TEXT: a folder of plain .md files instead (no Keychain).
        let files: Vec<(String, String)> = match std::env::var("APARTEE_KB_TEXT") {
            Ok(dir) => {
                let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
                paths.sort();
                paths.into_iter().map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), std::fs::read_to_string(&p).unwrap())).collect()
            }
            Err(_) => crate::knowledge::Knowledge::new(std::path::Path::new(&std::env::var("APARTEE_KB_DIR").unwrap())).files_with_text(),
        };
        let mut found = crate::battlecards::Deck::from_files(&files).names();
        let extra = std::env::var("APARTEE_TERMS").unwrap_or_default();
        found.extend(extra.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
        // APARTEE_PROFILE=a project's profile.json: its people, tools and competitors, as in a call.
        if let Ok(path) = std::env::var("APARTEE_PROFILE") {
            let p: crate::profile::Profile = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            for item in p.stakeholders.iter().chain(&p.tools).chain(&p.competitors) {
                found.extend(super::name_in(item));
            }
        }
        let dictionary = super::dictionary();
        let mined = super::terms_in_text(&files.into_iter().map(|(_, t)| t).collect::<Vec<_>>(), dictionary.as_deref());
        eprintln!("{} names from the call and battlecards: {}", found.len(), found.join(", "));
        eprintln!("{} names in the documents: {}", mined.names.len(), mined.names.join(", "));
        eprintln!("{} product names and abbreviations in the documents: {}", mined.terms.len(), mined.terms.join(", "));
        let language = std::env::var("APARTEE_LANG").unwrap_or_else(|_| "en".into());
        let c = super::Corrector::from(super::Sources { names: &found, mined, dictionary, language: &language, ..Default::default() });
        eprintln!("{} terms, {} given to the copilot", c.len(), c.terms().len());
        let input = std::fs::read_to_string(std::env::var("APARTEE_GLOSS_IN").unwrap()).unwrap();
        let t = std::time::Instant::now();
        let out: Vec<String> = input.lines().map(|l| c.fix(l)).collect();
        eprintln!("{} lines in {:?}", out.len(), t.elapsed());
        // Each kind of change, with how often: "Nx → NX  ×18".
        let mut kinds: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
        let mut lines_changed = 0;
        for (a, b) in input.lines().zip(&out) {
            if a == b {
                continue;
            }
            lines_changed += 1;
            let (aw, bw): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
            if aw.len() == bw.len() {
                for (x, y) in aw.iter().zip(&bw).filter(|(x, y)| x != y) {
                    let strip = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                    *kinds.entry((strip(x), strip(y))).or_default() += 1;
                }
            } else {
                // Words joined ("nor vant" → "Norvant"): the whole line.
                *kinds.entry((a.to_string(), b.to_string())).or_default() += 1;
            }
        }
        let mut kinds: Vec<_> = kinds.into_iter().collect();
        kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        eprintln!("{lines_changed} lines changed, {} kinds of change:", kinds.len());
        for ((a, b), n) in kinds {
            eprintln!("  ×{n}  {a}  →  {b}");
        }
        std::fs::write(std::env::var("APARTEE_GLOSS_OUT").unwrap(), out.join("\n")).unwrap();
    }
}
