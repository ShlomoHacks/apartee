//! Import a GitBook docs site into knowledge files, and draft answers from it.
//!
//! GitBook sites publish `llms.txt` (every page, as links to `<page>.md`) and an
//! "ask" interface (`index.md?ask=…&goal=…`). Import reads the index, skips the
//! API reference (huge, never useful on a sales call), downloads each page's
//! Markdown, cleans it (no images, no per-page boilerplate) and writes one
//! knowledge file per top-level docs section. Refreshing replaces them.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};

use crate::knowledge::Knowledge;

/// Under the 2 MB knowledge-file limit.
const MAX_FILE_BYTES: usize = 1_800_000;
const MAX_PAGES: usize = 2_000;
const PARALLEL: usize = 4;

/// A docs site imported into knowledge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocSource {
    /// e.g. "https://docs.northwind.dev"
    pub url: String,
    pub title: String,
    pub imported_at: u64,
    pub pages: usize,
    pub skipped_api_pages: usize,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

/// A suggested answer from the docs, for the salesperson to check.
#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    pub answer: String,
    pub sources: Vec<(String, String)>,
    pub site: String,
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Apartee/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .build()?)
}

/// "docs.northwind.dev/some/page" -> "https://docs.northwind.dev"
pub fn site_root(input: &str) -> Result<String> {
    let t = input.trim().trim_end_matches('/');
    let t = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t);
    let host = t.split('/').next().unwrap_or("");
    if host.is_empty() || !host.contains('.') || host.contains(' ') {
        bail!("enter the docs address, like docs.example.com");
    }
    Ok(format!("https://{}", host.to_lowercase()))
}

pub struct Page {
    pub url: String,
    /// First path segment, e.g. "nx-code" ("" for top-level pages).
    pub section: String,
}

/// Links of `llms.txt`: `- [Title](https://site/path.md)`.
pub fn parse_index(site: &str, text: &str) -> Vec<Page> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("- [") else { continue };
        let Some((_title, rest)) = rest.split_once("](") else { continue };
        let Some(url) = rest.split(')').next() else { continue };
        let url = if url.starts_with('/') { format!("{site}{url}") } else { url.to_string() };
        // Pages of this site: GitBook and Mintlify link Markdown (.md); other
        // llms.txt files link web pages, converted on download.
        if !url.starts_with(site) || url.ends_with(".txt") || url.contains('#') {
            continue;
        }
        let path = url[site.len()..].trim_start_matches('/');
        let section = if path.contains('/') { path.split('/').next().unwrap_or("").to_string() } else { String::new() };
        out.push(Page { url, section });
    }
    out
}

/// API reference pages (endpoint by endpoint): not for sales calls.
pub fn is_api_reference(p: &Page) -> bool {
    let s = p.section.to_lowercase();
    s == "api" || s.starts_with("api-") || s.ends_with("-api") || s.contains("api-reference") || s.contains("api-documentation")
}

/// Page Markdown without images and GitBook's per-page index note.
pub fn clean_page(text: &str) -> String {
    // GitBook appends instructions for AI agents to every page: not documentation,
    // and not something to put in the copilot's prompt.
    let text = match text.find("\n# Agent Instructions") {
        Some(i) => text[..i].trim_end().trim_end_matches("---"),
        None => text,
    };
    let mut out = String::with_capacity(text.len());
    let mut in_figure = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("> For the complete documentation index") {
            continue;
        }
        if t.starts_with("<figure") {
            in_figure = !t.contains("</figure>");
            continue;
        }
        if in_figure {
            in_figure = !t.contains("</figure>");
            continue;
        }
        if t.starts_with("<img") || t.starts_with("![") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    // Collapse runs of blank lines.
    let mut collapsed = String::with_capacity(out.len());
    let mut blank = 0;
    for line in out.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        collapsed.push_str(line);
        collapsed.push('\n');
    }
    let mut page = collapsed.trim().to_string();
    // An unclosed code block would swallow the headings of every page after it.
    if page.lines().filter(|l| l.trim_start().starts_with("```")).count() % 2 == 1 {
        page.push_str("\n```");
    }
    page
}

/// "nx-code" -> "Nx code"
fn humanize(section: &str) -> String {
    if section.is_empty() {
        return "Overview".into();
    }
    let s = section.replace(['-', '_'], " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// A page address (with a path), as opposed to a whole site.
fn page_url(input: &str) -> Option<String> {
    let t = input.trim();
    let t = if t.starts_with("http://") || t.starts_with("https://") { t.to_string() } else { format!("https://{t}") };
    let after_host = t.splitn(4, '/').nth(3).unwrap_or("");
    (!after_host.trim_matches('/').is_empty() && !after_host.ends_with("llms.txt")).then(|| t.trim_end_matches('/').to_string())
}

/// Import (or refresh) a docs site with an llms.txt (GitBook, Mintlify, others),
/// or one web page when given a page address or a site without llms.txt.
/// Replaces the files of an earlier import of the same address.
pub async fn import<F>(knowledge_dir: &Path, input: &str, mut on_progress: F) -> Result<DocSource>
where
    F: FnMut(Progress),
{
    if let Some(page) = page_url(input) {
        return import_page(knowledge_dir, &page).await;
    }
    let site = site_root(input)?;
    let client = client()?;
    let (site, index) = match client.get(format!("{site}/llms.txt")).send().await.and_then(|r| r.error_for_status()) {
        // After redirects (mintlify.com -> www.mintlify.com) the final host is the site.
        Ok(r) => (site_root(r.url().as_str())?, r.text().await?),
        // No page index: take the home page alone.
        Err(_) => return import_page(knowledge_dir, &site).await,
    };
    let title = index.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(&site).trim().to_string();
    let all = parse_index(&site, &index);
    if all.is_empty() {
        bail!("no pages found in {site}/llms.txt");
    }
    let (api, mut pages): (Vec<Page>, Vec<Page>) = all.into_iter().partition(is_api_reference);
    pages.truncate(MAX_PAGES);
    let total = pages.len();
    on_progress(Progress { done: 0, total });

    // Download pages in parallel, keeping llms.txt order.
    let mut fetched: Vec<Option<String>> = vec![None; total];
    let jobs: Vec<(usize, String)> = pages.iter().enumerate().map(|(i, p)| (i, p.url.clone())).collect();
    let mut results = stream::iter(jobs.into_iter().map(|(i, url)| fetch_page(client.clone(), i, url))).buffer_unordered(PARALLEL);
    let mut done = 0;
    let mut failed = 0;
    while let Some((i, r)) = results.next().await {
        match r {
            Ok(t) => fetched[i] = Some(if looks_like_html(&t) { crate::convert::html_to_markdown(&t).unwrap_or_default() } else { t }),
            Err(e) => {
                failed += 1;
                log::warn!("docs page {} failed: {e}", pages[i].url);
            }
        }
        done += 1;
        if done % 10 == 0 || done == total {
            on_progress(Progress { done, total });
        }
    }
    if failed * 2 > total {
        bail!("{failed} of {total} pages could not be downloaded");
    }

    // One file per docs section (split when too big for one file).
    let mut sections: BTreeMap<usize, (String, Vec<String>)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for (p, text) in pages.iter().zip(fetched) {
        let Some(text) = text else { continue };
        let pos = order.iter().position(|s| *s == p.section).unwrap_or_else(|| {
            order.push(p.section.clone());
            order.len() - 1
        });
        let body = format!("{}\n\nSource: {}", clean_page(&text), p.url.trim_end_matches(".md"));
        sections.entry(pos).or_insert_with(|| (p.section.clone(), Vec::new())).1.push(body);
    }
    let site_slug = slug(site.trim_start_matches("https://").trim_start_matches("docs."));
    let mut files: Vec<(String, String)> = Vec::new();
    for (_, (section, bodies)) in sections {
        let base = format!("{site_slug}-{}", slug(&humanize(&section)));
        let mut part = String::new();
        let mut n = 1;
        for b in bodies {
            if !part.is_empty() && part.len() + b.len() > MAX_FILE_BYTES {
                files.push((format!("{base}-{n}.md"), std::mem::take(&mut part)));
                n += 1;
            }
            part.push_str(&b);
            part.push_str("\n\n");
        }
        if !part.is_empty() {
            let name = if n == 1 { format!("{base}.md") } else { format!("{base}-{n}.md") };
            files.push((name, part));
        }
    }

    let k = Knowledge::new(knowledge_dir);
    k.replace_source_files(&site, &files)?;
    let source = DocSource {
        url: site.clone(),
        title,
        imported_at: crate::store::now_ms(),
        pages: total - failed,
        skipped_api_pages: api.len(),
        files: files.len(),
    };
    save_source(knowledge_dir, source.clone())?;
    Ok(source)
}

fn looks_like_html(text: &str) -> bool {
    let head = text.trim_start().get(..200).unwrap_or(text).to_lowercase();
    head.starts_with("<!doctype html") || head.starts_with("<html") || head.contains("<head")
}

/// One web page as a knowledge file (refreshable like a site).
async fn import_page(knowledge_dir: &Path, url: &str) -> Result<DocSource> {
    let resp = client()?.get(url).send().await?.error_for_status().with_context(|| format!("couldn't open {url}"))?;
    let body = resp.text().await?;
    let (title, markdown) = if looks_like_html(&body) {
        let title = crate::convert::html_title(&body).unwrap_or_else(|| url.to_string());
        (title, crate::convert::html_to_markdown(&body)?)
    } else {
        (url.rsplit('/').next().unwrap_or(url).to_string(), body)
    };
    if markdown.trim().len() < 40 {
        bail!("no readable text on {url} (pages built by scripts can't be read; try its docs or a PDF)");
    }
    let host = url.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or("site");
    let name = format!("{}-{}.md", slug(host.trim_start_matches("www.").trim_start_matches("docs.")), slug(&title).chars().take(60).collect::<String>());
    let k = Knowledge::new(knowledge_dir);
    k.replace_source_files(url, &[(name, format!("{markdown}\n\nSource: {url}"))])?;
    let source = DocSource { url: url.to_string(), title, imported_at: crate::store::now_ms(), pages: 1, skipped_api_pages: 0, files: 1 };
    save_source(knowledge_dir, source.clone())?;
    Ok(source)
}

async fn fetch_page(client: reqwest::Client, i: usize, url: String) -> (usize, reqwest::Result<String>) {
    let r = match client.get(&url).send().await.and_then(|r| r.error_for_status()) {
        Ok(resp) => resp.text().await,
        Err(e) => Err(e),
    };
    (i, r)
}

fn sources_path(dir: &Path) -> std::path::PathBuf {
    dir.join("sources.json")
}

pub fn sources(dir: &Path) -> Vec<DocSource> {
    crate::vault::read(&sources_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_source(dir: &Path, s: DocSource) -> Result<()> {
    let mut all = sources(dir);
    all.retain(|x| x.url != s.url);
    all.push(s);
    std::fs::create_dir_all(dir)?;
    crate::vault::write(&sources_path(dir), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

/// Remove an imported site and its files.
pub fn remove(dir: &Path, url: &str) -> Result<()> {
    Knowledge::new(dir).replace_source_files(url, &[])?;
    let mut all = sources(dir);
    all.retain(|x| x.url != url);
    crate::vault::write(&sources_path(dir), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

/// Ask the docs site (GitBook's ask interface) for an answer to a prospect's
/// question. Takes ~20 s; used after calls, never live.
pub async fn draft_answer(dir: &Path, question: &str) -> Result<Draft> {
    let site = sources(dir).into_iter().max_by_key(|s| s.imported_at).map(|s| s.url).ok_or_else(|| anyhow!("import your docs site first (Knowledge)"))?;
    let text = client()?
        .get(format!("{site}/index.md"))
        .query(&[("ask", question), ("goal", "answer a prospect's question accurately during a sales demo, including what is not supported")])
        .timeout(Duration::from_secs(90))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse_draft(&site, &text).ok_or_else(|| anyhow!("the docs had no answer"))
}

/// Answer text (relative links made absolute) and the sources list.
pub fn parse_draft(site: &str, text: &str) -> Option<Draft> {
    let mut answer = String::new();
    let mut sources = Vec::new();
    let mut part = 0; // 0 title, 1 answer, 2 follow-ups, 3 sources
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("# ") {
            part = match (part, h.trim().to_lowercase()) {
                (0, _) => 1,
                (_, h) if h.starts_with("suggested follow-up") => 2,
                (_, h) if h.starts_with("sources") => 3,
                (p, _) => p,
            };
            continue;
        }
        match part {
            1 => {
                answer.push_str(&line.replace("](/", &format!("]({site}/")));
                answer.push('\n');
            }
            3 => {
                if let Some(rest) = line.trim().strip_prefix("- [") {
                    if let Some((t, u)) = rest.split_once("](") {
                        sources.push((t.to_string(), u.trim_end_matches(')').trim_end_matches(".md").to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    let answer = plain_text(answer.trim());
    (!answer.is_empty()).then(|| Draft { answer, sources: sources.into_iter().take(5).collect(), site: site.to_string() })
}

/// Markdown to the plain text a salesperson edits: "[Issues](url)" -> "Issues", no bold markers.
fn plain_text(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find("](").and_then(|mid| after[mid + 2..].find(')').map(|end| (mid, mid + 2 + end))) {
            Some((mid, end)) if !after[..mid].contains('\n') => {
                out.push_str(&after[..mid]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_sites_are_told_apart() {
        assert_eq!(page_url("docs.northwind.dev"), None);
        assert_eq!(page_url("https://docs.northwind.dev/"), None);
        assert_eq!(page_url("https://docs.northwind.dev/llms.txt"), None);
        assert_eq!(page_url("acme.com/pricing/").as_deref(), Some("https://acme.com/pricing"));
    }

    #[test]
    fn site_roots() {
        assert_eq!(site_root("docs.northwind.dev").unwrap(), "https://docs.northwind.dev");
        assert_eq!(site_root("https://docs.northwind.dev/llms.txt").unwrap(), "https://docs.northwind.dev");
        assert!(site_root("hello").is_err());
    }

    #[test]
    fn index_is_parsed_and_api_reference_skipped() {
        let site = "https://docs.northwind.dev";
        let idx = "# Northwind docs\n## Docs\n- [Welcome](https://docs.northwind.dev/readme.md)\n- [Repo Health](https://docs.northwind.dev/nx-code/git-posture.md)\n- [Get issues](https://docs.northwind.dev/api-documentation/queries/get-issues.md)\n- [Elsewhere](https://other.site/x.md)\n- [Full](https://docs.northwind.dev/llms-full.txt)\n";
        let pages = parse_index(site, idx);
        assert_eq!(pages.len(), 3, "same site only, no .txt indexes");
        assert_eq!(pages[1].section, "nx-code");
        assert_eq!(pages[0].section, "");
        assert_eq!(pages.iter().filter(|p| is_api_reference(p)).count(), 1);
    }

    #[test]
    fn pages_are_cleaned() {
        let page = "> For the complete documentation index, see [llms.txt](x).\n\n# Secrets\n\nText.\n\n<figure><img src=\"a\"><figcaption></figcaption></figure>\n\n\n\n<figure>\n<img src=\"b\">\n</figure>\n![x](y.png)\nMore.";
        assert_eq!(clean_page(page), "# Secrets\n\nText.\n\nMore.");
        assert_eq!(clean_page("# A\n```yaml\nx: 1"), "# A\n```yaml\nx: 1\n```", "open code block closed");
        assert_eq!(clean_page("# A\nBody.\n\n---\n\n# Agent Instructions\nQuery this site…"), "# A\nBody.", "agent instructions cut");
    }

    #[test]
    fn drafts_are_parsed() {
        let t = "# How does dedup work?\n\nNX deduplicates. See [Issues](/analyze/issues.md).\n\n# Suggested Follow-up Questions:\n\n- [x](y)\n\n# Sources:\n\n- [Issues](https://docs.northwind.dev/analyze/issues.md)\n";
        let d = parse_draft("https://docs.northwind.dev", t).unwrap();
        assert_eq!(d.answer, "NX deduplicates. See Issues.");
        assert_eq!(plain_text("**No.** See [A](x) and [B](y)[c]."), "No. See A and B[c].");
        assert_eq!(d.sources, vec![("Issues".to_string(), "https://docs.northwind.dev/analyze/issues".to_string())]);
    }
}

/// Imports a real site into a real knowledge folder (network):
/// APARTEE_KNOWLEDGE=<dir> APARTEE_DOCS=docs.example.com
#[cfg(test)]
#[test]
#[ignore]
fn import_real_site() {
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_KNOWLEDGE").unwrap());
    let site = std::env::var("APARTEE_DOCS").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = std::time::Instant::now();
    let s = rt.block_on(import(&dir, &site, |p| if p.done % 50 == 0 { eprintln!("{}/{}", p.done, p.total) })).unwrap();
    eprintln!("{s:?} in {:?}", t.elapsed());
    if let Ok(q) = std::env::var("APARTEE_ASK") {
        let d = rt.block_on(draft_answer(&dir, &q)).unwrap();
        eprintln!("DRAFT: {}\nSOURCES: {:?}", d.answer, d.sources);
    }
}
