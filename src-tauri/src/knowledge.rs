//! What the copilot knows about your company: several Markdown files (docs
//! exports, battlecards, security answers, release notes…) and the answers you
//! add after calls ("Learned answers").
//!
//! Stored in `knowledge/files/<id>.md` + `<id>.json`, and `knowledge/learned.json`.
//! For the copilot they are combined into one Markdown document: each file
//! becomes a `# <file name>` section (its own headings moved one level down),
//! followed by `# Learned answers`. Large documents are never sent whole: the
//! copilot gets an outline and the best-matching sections (see copilot/kb.rs).

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::settings::FileInfo;

/// Heading of the learned answers in the combined document (kb.rs ranks it first).
pub const LEARNED_HEADING: &str = "Learned answers";
/// The most knowledge files kept.
const MAX_FILES: usize = 50;
const MAX_LEARNED: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeFile {
    pub id: String,
    pub added_at: u64,
    /// The docs site it was imported from (None = added by hand).
    #[serde(default)]
    pub source: Option<String>,
    #[serde(flatten)]
    pub info: FileInfo,
}

/// An answer written by the salesperson for a question the copilot couldn't answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LearnedAnswer {
    pub id: String,
    pub question: String,
    pub answer: String,
    pub created_at: u64,
    /// Where the question came up.
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub recording_id: Option<String>,
}

/// An answer's source (build plan, card 3.2).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SourcePassage {
    pub file_name: String,
    pub heading: String,
    /// The section's text, shortened.
    pub text: String,
    /// A docs-site page: its address, with the heading's anchor.
    pub url: Option<String>,
    /// A PDF page, when the heading is "<title>, page N".
    pub page: Option<u32>,
    /// "Open" can show something: the docs page or the original file.
    pub can_open: bool,
    #[serde(skip)]
    pub original: Option<PathBuf>,
    /// The local knowledge file's id.
    #[serde(skip)]
    pub file_id: String,
    /// A saved answer, not a file: "own".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<&'static str>,
    /// When the file was last put on this Mac (it is replaced when it changes), or when
    /// the saved answer was written: so a rep can tell last week's page from last year's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

const PASSAGE_CHARS: usize = 1_500;

/// A Markdown heading: its level and text.
fn heading_of(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    let level = t.chars().take_while(|c| *c == '#').count();
    (level > 0 && level <= 6 && t[level..].starts_with(' ')).then(|| (level, t[level..].trim()))
}

/// The anchor docs sites (GitBook, Mintlify…) give a heading: "Azure DevOps" → "azure-devops".
fn slug(heading: &str) -> String {
    let mut out = String::new();
    for c in heading.trim().to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if (c.is_whitespace() || c == '-') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// The extension to keep an original under (only document types Apartee reads).
fn original_ext(file_name: &str) -> Option<String> {
    let ext = file_name.rsplit_once('.')?.1.to_ascii_lowercase();
    ["pdf", "docx", "pptx", "xlsx", "csv", "md", "markdown", "txt", "html", "htm"].contains(&ext.as_str()).then_some(ext)
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub files: Vec<KnowledgeFile>,
    /// Imported docs sites.
    pub sources: Vec<crate::gitbook::DocSource>,
    pub learned: usize,
    pub est_tokens: u64,
}

pub struct Knowledge {
    dir: PathBuf,
    /// At most this many files added by hand.
    max_files: Option<usize>,
}

impl Knowledge {
    pub fn new(knowledge_dir: &Path) -> Self {
        let k = Self { dir: knowledge_dir.to_path_buf(), max_files: Some(MAX_FILES) };
        k.migrate_single_company_file();
        k
    }

    fn full(&self, existing: usize) -> Option<usize> {
        self.max_files.filter(|max| existing >= *max)
    }

    fn files_dir(&self) -> PathBuf {
        self.dir.join("files")
    }

    /// The old single `company.md` becomes the first knowledge file.
    fn migrate_single_company_file(&self) {
        let Some((info, content)) = crate::settings::load_company(&self.dir) else { return };
        match self.add_file(&info.file_name, &content) {
            Ok(_) => {
                let _ = crate::settings::delete_company(&self.dir);
                log::info!("company file moved to knowledge files");
            }
            Err(e) => log::warn!("could not move the company file: {e:#}"),
        }
    }

    pub fn list_files(&self) -> Vec<KnowledgeFile> {
        let mut out: Vec<KnowledgeFile> = std::fs::read_dir(self.files_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice(&crate::vault::read(&e.path()).ok()?).ok())
            .collect();
        out.sort_by_key(|f| f.added_at);
        out
    }

    /// Add a file, or replace the file with the same name.
    pub fn add_file(&self, file_name: &str, content: &str) -> Result<KnowledgeFile> {
        let existing = self.list_files();
        let id = match existing.iter().find(|f| f.info.file_name.eq_ignore_ascii_case(file_name)) {
            Some(f) => f.id.clone(),
            None if self.full(existing.len()).is_some() => bail!("at most {} knowledge files", self.max_files.unwrap_or_default()),
            None => crate::store::new_id(),
        };
        let info = crate::settings::save_markdown(&self.files_dir(), &id, file_name, content)?;
        let file = KnowledgeFile { id, added_at: crate::store::now_ms(), source: None, info };
        crate::vault::write(&self.files_dir().join(format!("{}.json", file.id)), serde_json::to_vec_pretty(&file)?)?;
        Ok(file)
    }

    /// Replace every file imported from `source` with `files` (name, Markdown).
    pub fn replace_source_files(&self, source: &str, files: &[(String, String)]) -> Result<()> {
        for f in self.list_files().into_iter().filter(|f| f.source.as_deref() == Some(source)) {
            self.remove_file(&f.id)?;
        }
        for (name, content) in files {
            let id = crate::store::new_id();
            let info = crate::settings::save_markdown_any(&self.files_dir(), &id, name, content)?;
            let file = KnowledgeFile { id, added_at: crate::store::now_ms(), source: Some(source.to_string()), info };
            crate::vault::write(&self.files_dir().join(format!("{}.json", file.id)), serde_json::to_vec_pretty(&file)?)?;
        }
        Ok(())
    }

    /// Add a PDF, Word, text, HTML or Markdown file (converted to Markdown on the Mac).
    pub fn add_document(&self, file_name: &str, bytes: &[u8]) -> Result<KnowledgeFile> {
        let markdown = crate::convert::to_markdown(file_name, bytes)?;
        let existing = self.list_files();
        let id = match existing.iter().find(|f| f.info.file_name.eq_ignore_ascii_case(file_name)) {
            Some(f) => f.id.clone(),
            None if self.full(existing.len()).is_some() => bail!("at most {} knowledge files", self.max_files.unwrap_or_default()),
            None => crate::store::new_id(),
        };
        let info = crate::settings::save_markdown_any(&self.files_dir(), &id, file_name, &markdown)?;
        let file = KnowledgeFile { id, added_at: crate::store::now_ms(), source: None, info };
        crate::vault::write(&self.files_dir().join(format!("{}.json", file.id)), serde_json::to_vec_pretty(&file)?)?;
        // The original too, so "Open" on an answer's source shows the real file (card 3.2).
        if let Some(ext) = original_ext(file_name) {
            self.remove_original(&file.id);
            if let Err(e) = crate::vault::write(&self.files_dir().join(format!("{}.original.{ext}", file.id)), bytes) {
                log::warn!("couldn't keep the original of {file_name:?}: {e}");
            }
        }
        Ok(file)
    }

    /// The original file kept for a knowledge file (PDF, Word…), if any.
    pub fn original(&self, id: &str) -> Option<PathBuf> {
        let prefix = format!("{id}.original.");
        std::fs::read_dir(self.files_dir())
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix)))
    }

    fn remove_original(&self, id: &str) {
        while let Some(p) = self.original(id) {
            if std::fs::remove_file(p).is_err() {
                break;
            }
        }
    }

    /// A file as Apartee read it (answer accuracy audit, step 2): its text, at most
    /// `FILE_TEXT_SHOWN` characters of it, and the PDF pages that gave no text.
    pub fn file_text(&self, id: &str) -> Option<FileRead> {
        // An id is a file name without its extension: never a path.
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let (info, md) = crate::settings::load_markdown(&self.files_dir(), id)?;
        Some(FileRead {
            name: info.file_name,
            text: md.chars().take(FILE_TEXT_SHOWN).collect(),
            chars: md.chars().count(),
            sections: md.lines().filter(|l| heading_of(l).is_some()).count(),
            empty_pages: empty_pages(&md),
        })
    }

    /// Where an answer's SOURCE heading comes from (card 3.2): the section's
    /// text, and what "Open" can show (the docs page, or the original file).
    /// An exact heading wins over a partial match.
    pub fn find_source(&self, source: &str) -> Option<SourcePassage> {
        let wanted = crate::copilot::prompt::norm(source);
        if wanted.is_empty() {
            return None;
        }
        let mut partial: Option<SourcePassage> = None;
        for f in self.list_files() {
            let Some((_, md)) = crate::settings::load_markdown(&self.files_dir(), &f.id) else { continue };
            let lines: Vec<&str> = md.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let Some((level, heading)) = heading_of(line) else { continue };
                let h = crate::copilot::prompt::norm(heading);
                if h.is_empty() {
                    continue;
                }
                let exact = h == wanted;
                if !exact && !(wanted.contains(&h) || h.contains(&wanted)) {
                    continue;
                }
                let passage = self.passage(&f, &md, &lines, i, level, heading);
                if exact {
                    return Some(passage);
                }
                partial.get_or_insert(passage);
            }
        }
        // A saved answer is a source too (its question is its heading): an exact one wins
        // over a file's partial match.
        let saved = |l: &LearnedAnswer| SourcePassage {
            file_name: String::new(),
            heading: l.question.clone(),
            text: l.answer.trim().to_string(),
            url: None,
            page: None,
            can_open: false,
            original: None,
            file_id: String::new(),
            saved: Some("own"),
            at: Some(l.created_at).filter(|t| *t > 0),
        };
        let learned = self.learned();
        let norm = |l: &LearnedAnswer| crate::copilot::prompt::norm(&l.question);
        if let Some(l) = learned.iter().find(|l| norm(l) == wanted) {
            return Some(saved(l));
        }
        partial.or_else(|| learned.iter().find(|l| !norm(l).is_empty() && (wanted.contains(&norm(l)) || norm(l).contains(&wanted))).map(saved))
    }

    fn passage(&self, f: &KnowledgeFile, md: &str, lines: &[&str], at: usize, level: usize, heading: &str) -> SourcePassage {
        let mut text = String::new();
        for line in &lines[at + 1..] {
            if heading_of(line).is_some_and(|(l, _)| l <= level) {
                break;
            }
            if line.starts_with("Source: http") {
                continue;
            }
            text.push_str(line);
            text.push('\n');
        }
        let text = text.trim();
        let text = if text.chars().count() > PASSAGE_CHARS {
            format!("{}…", text.chars().take(PASSAGE_CHARS).collect::<String>().trim_end())
        } else {
            text.to_string()
        };
        // A docs-site page ends with "Source: <its address>"; a heading below its title gets an anchor.
        let url = f.source.as_ref().and_then(|_| {
            let page = md.lines().rev().find_map(|l| l.strip_prefix("Source: ").filter(|u| u.starts_with("https://")))?.trim().to_string();
            let is_title = lines.iter().find_map(|l| heading_of(l)).is_some_and(|(_, h)| h == heading);
            Some(if is_title { page } else { format!("{page}#{}", slug(heading)) })
        });
        let page = heading.rsplit_once(", page ").and_then(|(_, n)| n.trim().parse::<u32>().ok());
        let original = if url.is_some() { None } else { self.original(&f.id) };
        SourcePassage {
            file_name: f.info.file_name.clone(),
            heading: heading.to_string(),
            text,
            can_open: url.is_some() || original.is_some(),
            url,
            page,
            original,
            file_id: f.id.clone(),
            saved: None,
            at: Some(f.added_at).filter(|t| *t > 0),
        }
    }

    pub fn remove_file(&self, id: &str) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("unknown file");
        }
        self.remove_original(id);
        crate::settings::delete_markdown(&self.files_dir(), id)
    }

    fn learned_path(&self) -> PathBuf {
        self.dir.join("learned.json")
    }

    /// The answers saved on this Mac.
    pub fn learned(&self) -> Vec<LearnedAnswer> {
        self.own_learned()
    }

    /// The battlecards.
    pub fn deck(&self) -> crate::battlecards::Deck {
        crate::battlecards::Deck::from_files(&self.files_with_text())
    }

    /// The saved answers as the copilot knows them, to mark a card built from one.
    pub fn saved_answers(&self) -> Vec<crate::copilot::SavedAnswer> {
        self.learned()
            .into_iter()
            .map(|l| crate::copilot::SavedAnswer { question: l.question, answer: l.answer, at: l.created_at })
            .collect()
    }

    /// Only the answers written on this Mac (the ones that can be edited here).
    fn own_learned(&self) -> Vec<LearnedAnswer> {
        crate::vault::read(&self.learned_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save_learned(&self, items: &[LearnedAnswer]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        crate::vault::write(&self.learned_path(), serde_json::to_vec_pretty(items)?)?;
        Ok(())
    }

    /// Add an answer, or edit one (`id` given).
    pub fn put_learned(
        &self,
        id: Option<&str>,
        question: &str,
        answer: &str,
        project_id: Option<String>,
        recording_id: Option<String>,
    ) -> Result<LearnedAnswer> {
        let question = one_line(question, 300);
        let answer = answer.trim().chars().take(4_000).collect::<String>();
        if question.is_empty() || answer.is_empty() {
            bail!("write both the question and the answer");
        }
        let mut items = self.own_learned();
        let item = match id {
            Some(id) => {
                let it = items.iter_mut().find(|l| l.id == id).ok_or_else(|| anyhow!("unknown answer"))?;
                it.question = question;
                it.answer = answer;
                it.clone()
            }
            None => {
                if items.len() >= MAX_LEARNED {
                    bail!("at most {MAX_LEARNED} learned answers");
                }
                let it = LearnedAnswer { id: crate::store::new_id(), question, answer, created_at: crate::store::now_ms(), project_id, recording_id };
                items.push(it.clone());
                it
            }
        };
        self.save_learned(&items)?;
        Ok(item)
    }

    pub fn delete_learned(&self, id: &str) -> Result<()> {
        let mut items = self.own_learned();
        items.retain(|l| l.id != id);
        self.save_learned(&items)
    }

    pub fn summary(&self) -> Summary {
        let files = self.list_files();
        let learned = self.learned();
        let est_tokens = files.iter().map(|f| f.info.est_tokens).sum::<u64>()
            + learned.iter().map(|l| crate::settings::estimate_tokens(&l.question) + crate::settings::estimate_tokens(&l.answer)).sum::<u64>();
        Summary { files, sources: crate::gitbook::sources(&self.dir), learned: learned.len(), est_tokens }
    }

    /// Each knowledge file's name and text.
    pub fn files_with_text(&self) -> Vec<(String, String)> {
        self.list_files()
            .into_iter()
            .filter_map(|f| Some((f.info.file_name, crate::vault::read_to_string(&self.files_dir().join(format!("{}.md", f.id))).ok()?)))
            .collect()
    }

    /// Everything as one Markdown document for the copilot, or None when empty. Kept in
    /// memory while the files are unchanged (audit C.7): Ask, quick prompts and "open source"
    /// used to read and join every file each time. Checking costs only the files' sizes and dates.
    pub fn combined(&self) -> Option<String> {
        use std::hash::Hasher;
        static CACHE: std::sync::Mutex<Option<(PathBuf, u64, Option<String>)>> = std::sync::Mutex::new(None);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        crate::store::fingerprint_dir(&self.dir, &mut h, 4);
        let print = h.finish();
        let mut cache = CACHE.lock().unwrap();
        if let Some((_, _, doc)) = cache.as_ref().filter(|(d, p, _)| *d == self.dir && *p == print) {
            return doc.clone();
        }
        let doc = self.combine_now();
        *cache = Some((self.dir.clone(), print, doc.clone()));
        doc
    }

    fn combine_now(&self) -> Option<String> {
        let files: Vec<(String, String)> = self
            .list_files()
            .into_iter()
            .filter_map(|f| {
                let text = crate::vault::read_to_string(&self.files_dir().join(format!("{}.md", f.id))).ok()?;
                Some((f.info.file_name, text))
            })
            .collect();
        let doc = combine(&files, &self.learned());
        (!doc.trim().is_empty()).then_some(doc)
    }
}

fn one_line(s: &str, max: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// "security-questionnaire.md" -> "Security questionnaire".
fn title_of(file_name: &str) -> String {
    let stem = file_name.rsplit_once('.').map(|(s, _)| s).unwrap_or(file_name);
    let words = stem.replace(['-', '_'], " ");
    let mut c = words.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => file_name.to_string(),
    }
}

/// How much of a file "What Apartee read" shows.
const FILE_TEXT_SHOWN: usize = 60_000;

/// A knowledge file as Apartee read it.
#[derive(Debug, Clone, Serialize)]
pub struct FileRead {
    pub name: String,
    pub text: String,
    /// The whole text's length, in characters.
    pub chars: usize,
    pub sections: usize,
    /// PDF pages with no text (pictures of pages), up to the last page that had some.
    pub empty_pages: Vec<u32>,
}

/// The pages a converted PDF is missing (pure): its sections are headed "<title>, page N",
/// and a page with no text has none. Pages after the last one read can't be known from here.
fn empty_pages(md: &str) -> Vec<u32> {
    let pages: std::collections::BTreeSet<u32> =
        md.lines().filter_map(heading_of).filter_map(|(_, h)| h.rsplit_once(", page ").and_then(|(_, n)| n.trim().parse().ok())).collect();
    match pages.iter().next_back() {
        Some(&last) if pages.len() > 1 || last > 1 => (1..last).filter(|p| !pages.contains(p)).collect(),
        _ => Vec::new(),
    }
}

/// One document: `# <file title>` per file with its headings one level deeper
/// (outside code blocks), then the learned answers.
pub fn combine(files: &[(String, String)], learned: &[LearnedAnswer]) -> String {
    let mut out = String::new();
    for (name, text) in files {
        out.push_str(&format!("# {}\n\n", title_of(name)));
        let mut in_code = false;
        for line in text.lines() {
            let t = line.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                in_code = !in_code;
            }
            if !in_code && t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') && t.chars().take_while(|c| *c == '#').count() < 6 {
                out.push('#');
                out.push_str(t);
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }
        out.push('\n');
    }
    if !learned.is_empty() {
        out.push_str(&format!("# {LEARNED_HEADING}\n\nAnswers the salesperson wrote after earlier calls. Prefer them.\n\n"));
        for l in learned {
            out.push_str(&format!("## {}\n\n{}\n\n", l.question, l.answer.trim()));
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apartee-knowledge-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn personal_knowledge_stops_at_its_cap_but_company_knowledge_doesnt() {
        let dir = tmp("cap");
        let k = Knowledge::new(&dir);
        for i in 0..MAX_FILES {
            k.add_file(&format!("f{i}.md"), "text").unwrap();
        }
        assert!(k.add_file("one-more.md", "text").is_err());
        // Replacing a file of the same name is always allowed.
        assert!(k.add_file("f0.md", "new text").is_ok());
    }

    #[test]
    fn finds_an_answers_source_with_its_passage_and_where_to_open_it() {
        let dir = tmp("find-source");
        let k = Knowledge::new(&dir);
        // A docs-site page: its address, and an anchor for a heading below the title.
        k.replace_source_files(
            "https://docs.acme.com",
            &[("Integrations".into(), "# Integrations\n\nIntro.\n\n## Azure DevOps\n\nRepos and pipelines are supported.\n\n## Jira\n\nNot yet.\n\nSource: https://docs.acme.com/integrations".into())],
        )
        .unwrap();
        let p = k.find_source("Azure DevOps").unwrap();
        assert_eq!(p.url.as_deref(), Some("https://docs.acme.com/integrations#azure-devops"));
        assert_eq!(p.text, "Repos and pipelines are supported.");
        assert!(p.can_open);
        assert_eq!(k.find_source("Integrations").unwrap().url.as_deref(), Some("https://docs.acme.com/integrations"));

        // A file added by hand keeps its original; a PDF page heading gives the page.
        let f = k.add_document("pricing.md", b"# Pricing\n\n## pricing, page 4\n\n$59 a seat.\n").unwrap();
        let p = k.find_source("pricing, page 4").unwrap();
        assert_eq!((p.page, p.url.is_none(), p.can_open), (Some(4), true, true));
        assert!(k.original(&f.id).is_some());
        k.remove_file(&f.id).unwrap();
        assert!(k.original(&f.id).is_none());
        assert!(k.find_source("Nothing like this").is_none());

        // A saved answer is a source too: its question is its heading.
        std::fs::write(
            k.dir.join("learned.json"),
            r#"[{"id":"a1","question":"Do you support single sign-on?","answer":"Not yet: it is planned.","created_at":1,"team":"Company"}]"#, // a field older versions wrote: ignored
        )
        .unwrap();
        let p = k.find_source("Do you support single sign-on?").unwrap();
        assert_eq!((p.saved, p.text.as_str(), p.can_open), (Some("own"), "Not yet: it is planned.", false));
    }

    #[test]
    fn pages_without_text_are_named() {
        assert_eq!(empty_pages("## deck, page 1\n\nA\n\n## deck, page 4\n\nB\n\n## deck, page 5\n\nC\n"), vec![2, 3]);
        assert_eq!(empty_pages("## deck, page 1\n\nA\n\n## deck, page 2\n\nB\n"), Vec::<u32>::new());
        assert_eq!(empty_pages("# Notes\n\n## Pricing\n\nText.\n"), Vec::<u32>::new(), "not a PDF");
    }

    #[test]
    fn heading_anchors_like_docs_sites() {
        assert_eq!(slug("Azure DevOps & GitHub"), "azure-devops-github");
        assert_eq!(slug("  SSO (SAML) — setup "), "sso-saml-setup");
    }

    #[test]
    fn files_are_nested_under_their_title_and_learned_answers_come_last() {
        let learned = vec![LearnedAnswer {
            id: "a".into(),
            question: "Do you offer hardened images?".into(),
            answer: "No. We scan the images you use.".into(),
            created_at: 0,
            project_id: None,
            recording_id: None,
        }];
        let doc = combine(
            &[("nx-docs.md".into(), "# Repo Health\nText\n## Azure\nMore\n```\n# not a heading\n```".into()), ("battlecard.md".into(), "## Snyk\nx".into())],
            &learned,
        );
        assert!(doc.starts_with("# Nx docs\n\n## Repo Health\nText\n### Azure"));
        assert!(doc.contains("```\n# not a heading\n```"), "code untouched");
        assert!(doc.contains("# Battlecard\n\n### Snyk"));
        assert!(doc.ends_with("# Learned answers\n\nAnswers the salesperson wrote after earlier calls. Prefer them.\n\n## Do you offer hardened images?\n\nNo. We scan the images you use."));
    }

    #[test]
    fn files_and_answers_round_trip_and_the_old_company_file_migrates() {
        let dir = tmp("roundtrip");
        crate::settings::save_company(&dir, "nimbly.md", "# Nimbly\nhello").unwrap();
        let k = Knowledge::new(&dir);
        assert_eq!(k.list_files().len(), 1, "migrated");
        assert!(crate::settings::load_company(&dir).is_none());
        let b = k.add_file("battlecard.md", "# Snyk\nwe win").unwrap();
        k.add_file("Battlecard.md", "# Snyk\nwe win more").unwrap();
        assert_eq!(k.list_files().len(), 2, "same name replaces");
        let l = k.put_learned(None, "  Hardened\n images? ", "No.", Some("p".into()), None).unwrap();
        assert_eq!(l.question, "Hardened images?");
        k.put_learned(Some(&l.id), "Hardened images?", "No, but we scan them.", None, None).unwrap();
        let doc = k.combined().unwrap();
        assert!(doc.contains("we win more") && doc.contains("No, but we scan them."));
        k.remove_file(&b.id).unwrap();
        k.delete_learned(&l.id).unwrap();
        assert_eq!(k.summary().files.len(), 1);
        assert_eq!(k.summary().learned, 0);
        assert!(k.put_learned(None, "q", "  ", None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Which sections the copilot would get for real questions (APARTEE_KNOWLEDGE=<dir>).
#[cfg(test)]
#[test]
#[ignore]
fn real_knowledge_retrieval() {
    use crate::copilot::kb::{KnowledgeBase, Query, EXCERPT_BUDGET_CHARS};
    let dir = PathBuf::from(std::env::var("APARTEE_KNOWLEDGE").unwrap());
    let doc = Knowledge::new(&dir).combined().unwrap();
    let kb = KnowledgeBase::new(&doc);
    eprintln!("combined {:.1} MB, system block {} chars", doc.len() as f64 / 1e6, kb.system_block().len());
    for q in [
        "Does Repo Health work with Azure DevOps, or only GitHub?",
        "How does NX handle duplicate findings across many projects and solutions?",
        "Do you support Azure Container Registry for container scanning?",
        "Can we define custom patterns for Norwegian personal numbers?",
    ] {
        let ex = kb.excerpts(&Query { latest: q, now_showing: None, recent: &[], also: None }, EXCERPT_BUDGET_CHARS).unwrap_or_default();
        let heads: Vec<&str> = ex.lines().filter(|l| l.starts_with("## ")).collect();
        eprintln!("\nQ: {q}\n  {} chars, pages: {}", ex.len(), heads.join(" | "));
    }
}
