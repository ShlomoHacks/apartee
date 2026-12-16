//! The company knowledge base as the copilot sends it.
//!
//! A small file goes in whole, in the cached system prompt. A large one would
//! be sent at its full size on every call, so instead the cached prompt carries
//! only its outline (every heading), and each call adds the sections that best match the conversation, picked
//! locally with BM25.

use std::collections::HashMap;

/// Files up to this size are sent whole (about 20K tokens).
pub const SEND_WHOLE_MAX_CHARS: usize = 60_000;
/// Excerpts added to one call (about 8K tokens). Was 40K; with meaning-based
/// search the right page still ranks in, with 40% less sent (request replay).
pub const EXCERPT_BUDGET_CHARS: usize = 24_000;

const K1: f64 = 1.2;
const B: f64 = 0.75;
/// Heading words count this many times when matching.
const HEADING_WEIGHT: usize = 3;
/// Characters of a section its meaning vector is computed from.
const EMBED_CHARS: usize = 1_200;
/// How much meaning counts next to words (both scaled to the best match).
const SEMANTIC_WEIGHT: f64 = 1.5;
/// Sections ranked by meaning (the rest get no meaning score).
const SEMANTIC_TOP_K: usize = 40;
/// Sections scoring below this share of the best match are not sent.
const MIN_SCORE_RATIO: f64 = 0.35;
/// At most this many sections go with one request, however many pass the floor.
const MAX_SECTIONS: usize = usize::MAX;

/// Whether near-empty sections are set aside (see MIN_BODY_CHARS); the eval can switch it (APARTEE_HOLLOW=0 or 1).
fn hollow_on() -> bool {
    #[cfg(test)]
    if let Ok(v) = std::env::var("APARTEE_HOLLOW") {
        return v == "1";
    }
    SKIP_HOLLOW
}

/// The floor and the cap as used; the eval can try others (APARTEE_MIN_RATIO, APARTEE_MAX_SECTIONS).
fn limits() -> (f64, usize) {
    #[cfg(test)]
    {
        let env = |k: &str| std::env::var(k).ok();
        return (env("APARTEE_MIN_RATIO").and_then(|v| v.parse().ok()).unwrap_or(MIN_SCORE_RATIO), env("APARTEE_MAX_SECTIONS").and_then(|v| v.parse().ok()).unwrap_or(MAX_SECTIONS));
    }
    #[allow(unreachable_code)]
    (MIN_SCORE_RATIO, MAX_SECTIONS)
}
/// How much a title matching the question multiplies a section's score (at full match).
const TITLE_BOOST: f64 = 3.0;
/// Words of the page and section titles above a section count this many times.
const ANCESTOR_WEIGHT: usize = 2;
/// Answers written after earlier calls outrank the docs on the same question.
const LEARNED_BOOST: f64 = 2.0;
/// A section with less text than this under its heading (a file's title, a chapter heading
/// above its sub-sections; a short answer such as "No. Mac only." is longer) holds nothing
/// to answer from: it is never sent by itself, and
/// the meaning search skips it. A short vague question ("is that a problem?") is close in
/// meaning to a short empty title, and such titles used to take the first places.
const MIN_BODY_CHARS: usize = 16;
/// Whether near-empty sections are set aside at all. Off: measured on 19 Nov 2026, it
/// lowered the answers on clean questions (61 and 63 of 67 with it, 66 and 66 without):
/// with fewer near-empty sections to fill a request, questions the knowledge doesn't cover
/// got no card instead of "Not in your knowledge".
const SKIP_HOLLOW: bool = false;
/// A section longer than this is cut into parts at paragraph breaks, each carrying its
/// heading: a 30,000-character page would never fit one request, and its meaning vector
/// only reads its start (answer accuracy audit, C1 and C2).
const MAX_SECTION_CHARS: usize = 6_000;
/// About how long each part is.
const PART_CHARS: usize = 3_000;
/// The outline is cached but still sent on every call: with many files, keep
/// only the upper heading levels (about 4K tokens at most).
pub const OUTLINE_MAX_CHARS: usize = 12_000;

struct Section {
    /// Heading level (1 for `#`), 0 for text before the first heading.
    level: usize,
    /// The heading line as written, e.g. `## Repo Health`.
    heading: String,
    /// Index of the parent section (for its heading line).
    parent: Option<usize>,
    /// Heading line and body, as written.
    text: String,
    terms: HashMap<String, usize>,
    len: usize,
    /// Words of its own heading and the page/section titles above it.
    title_terms: std::collections::HashSet<String>,
    /// A later part of a long section (the first part stands for it in the outline).
    part: bool,
    /// Nothing under the heading but a line or two (see MIN_BODY_CHARS).
    hollow: bool,
}

pub struct KnowledgeBase {
    whole: Option<String>,
    sections: Vec<Section>,
    idf: HashMap<String, f64>,
    avg_len: f64,
    outline: String,
    /// Section is (under) the "Learned answers" heading.
    learned: Vec<bool>,
    /// Meaning vectors per section (empty without the embedding model).
    vectors: Vec<Option<Vec<f32>>>,
    /// Per section, the meaning vectors of the questions it answers, as a prospect would
    /// ask them aloud (written once by the AI: asks.rs). A vague spoken question is much
    /// closer to another question than to a page of documentation.
    asks: Vec<Vec<Vec<f32>>>,
}

/// Excerpts with numbered sources: `sources[n - 1]` is the text of section `[n]`.
pub struct Cited {
    pub text: String,
    pub sources: Vec<String>,
}

/// Lines before the latest one that the meaning search reads with it. 0 for now (as
/// released): with 1 and the questions per section (asks.rs), answers on 36 call-like
/// questions rose from 28-29 to 34, but two questions the knowledge doesn't cover lost
/// their "Not in your knowledge" card, which the release gate refuses. To switch on once
/// that is solved (answer accuracy audit, build log of 19 Nov 2026).
pub const MEANING_CONTEXT_LINES: usize = 0;

/// What the meaning search looks for: the client's latest words with the lines just
/// before them (`before`, most recent first). "Is that a problem?" means nothing alone;
/// with "some still have the 2019 MacBook Pros" before it, it finds the Intel Macs section.
pub fn meaning_query(latest: &str, before: &[&str], lines: usize) -> String {
    let mut parts: Vec<&str> = before.iter().filter(|l| !l.trim().is_empty() && l.trim() != latest.trim()).take(lines).copied().collect();
    parts.reverse();
    parts.push(latest);
    let text = parts.join(" ");
    // The model reads about 500 tokens: keep the end, where the question is.
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(1_200)..].iter().collect::<String>().trim().to_string()
}

/// What a call adds to the query, most important first.
pub struct Query<'a> {
    /// The client's latest words (or empty).
    pub latest: &'a str,
    /// What the salesperson says is being demoed.
    pub now_showing: Option<&'a str>,
    /// Recent transcript lines.
    pub recent: &'a [&'a str],
    /// The meaning of the latest words read with the lines before them (`meaning_query`),
    /// beside the vector of the latest words alone: a section counts by the closer of the
    /// two. "Is that a problem?" needs what came before; "do you train on our data?" is
    /// clearer alone, and the line before it would only pull elsewhere.
    pub also: Option<&'a [f32]>,
}

impl KnowledgeBase {
    pub fn new(markdown: &str) -> Self {
        Self::build(markdown, true)
    }

    /// Split into sections whatever the size (tests: a small knowledge base searched
    /// the way a large one is).
    #[cfg(test)]
    fn split_always(markdown: &str) -> Self {
        Self::build(markdown, false)
    }

    fn build(markdown: &str, whole_if_small: bool) -> Self {
        let markdown = markdown.trim();
        if whole_if_small && markdown.len() <= SEND_WHOLE_MAX_CHARS {
            return Self {
                whole: Some(markdown.to_string()),
                sections: vec![],
                idf: HashMap::new(),
                avg_len: 0.0,
                outline: String::new(),
                learned: vec![],
                vectors: vec![],
                asks: vec![],
            };
        }
        let sections = split(markdown);
        let mut df: HashMap<String, usize> = HashMap::new();
        for s in &sections {
            for t in s.terms.keys() {
                *df.entry(t.clone()).or_default() += 1;
            }
        }
        let n = sections.len() as f64;
        let idf = df.into_iter().map(|(t, d)| (t, ((n - d as f64 + 0.5) / (d as f64 + 0.5) + 1.0).ln())).collect();
        let avg_len = sections.iter().map(|s| s.len).sum::<usize>() as f64 / n.max(1.0);
        let outline = outline(&sections);
        let mut learned: Vec<bool> = Vec::with_capacity(sections.len());
        for s in &sections {
            let own = s.level == 1 && s.heading.trim_start_matches('#').trim() == crate::knowledge::LEARNED_HEADING;
            let inherited = s.parent.map(|p| learned[p]).unwrap_or(false);
            learned.push(own || inherited);
        }
        Self { whole: None, sections, idf, avg_len, outline, learned, vectors: vec![], asks: vec![] }
    }

    /// True when the file is sent whole (no per-call excerpts).
    pub fn is_whole(&self) -> bool {
        self.whole.is_some()
    }

    /// The knowledge itself when it is small enough to be sent whole.
    pub fn whole_text(&self) -> Option<&str> {
        self.whole.as_deref()
    }

    /// The stable system-prompt block (cached).
    pub fn system_block(&self) -> String {
        match &self.whole {
            Some(kb) => format!("<knowledge_base>\n{kb}\n</knowledge_base>"),
            None => format!(
                "The company knowledge base is too large to include in full. Its outline (headings; with many files only the upper levels) is below. \
                 With each request you get <knowledge_base_excerpts>: the sections that best match the conversation, picked automatically. \
                 Answer only from those excerpts. If they do not contain the answer, use NOT_IN_KB, even when the outline suggests a section on the topic exists. \
                 SOURCE must be a heading from the excerpts.\n\n<knowledge_base_outline>\n{}\n</knowledge_base_outline>",
                self.outline
            ),
        }
    }

    /// The stable block with numbered sources (the copilot's cited mode): each section
    /// starts with its number, "[12] ## Heading", and `sources[11]` is that section's text.
    /// A large knowledge base keeps its outline here; its sources are numbered per request,
    /// in `excerpts_cited`, so the list returned is empty.
    pub fn system_block_cited(&self) -> (String, Vec<String>) {
        match &self.whole {
            Some(kb) => {
                let mut sources = Vec::new();
                let mut out = String::new();
                for s in split(kb) {
                    let text = s.text.trim_end();
                    if text.trim().is_empty() {
                        continue;
                    }
                    sources.push(text.to_string());
                    out.push_str(&format!("[{}] {text}\n\n", sources.len()));
                }
                (format!("<knowledge_base>\n{}\n</knowledge_base>", out.trim_end()), sources)
            }
            None => (self.system_block(), Vec::new()),
        }
    }

    /// `excerpts_with`, each section starting with its number ("[3] ## Heading"); the
    /// parent headings shown for context carry none. None when the file is sent whole.
    pub fn excerpts_cited(&self, q: &Query, budget: usize, query_vec: Option<&[f32]>) -> Option<Cited> {
        if self.whole.is_some() {
            return None;
        }
        let scored = match query_vec {
            Some(v) if self.has_vectors() => self.ranked_hybrid(q, v, SEMANTIC_WEIGHT),
            _ => self.ranked(q),
        };
        let mut sources = Vec::new();
        let text = self.render_into(&scored, budget, MIN_SCORE_RATIO, Some(&mut sources));
        Some(Cited { text, sources })
    }

    /// Sections matching the query, in file order, with their parent headings,
    /// within the budget. None when the file is sent whole.
    pub fn excerpts(&self, q: &Query, budget: usize) -> Option<String> {
        if self.whole.is_some() {
            return None;
        }
        let scored = self.ranked(q);
        Some(self.render(&scored, budget, MIN_SCORE_RATIO))
    }

    /// What each section's meaning vector is computed from: its titles and its start.
    pub fn embedding_texts(&self) -> Vec<String> {
        (0..self.sections.len())
            .map(|i| {
                let mut titles = Vec::new();
                let mut p = self.sections[i].parent;
                while let Some(pi) = p {
                    if self.sections[pi].level >= 2 {
                        titles.push(self.sections[pi].heading.trim_start_matches('#').trim());
                    }
                    p = self.sections[pi].parent;
                }
                titles.reverse();
                let body: String = self.sections[i].text.chars().take(EMBED_CHARS).collect();
                if titles.is_empty() {
                    body
                } else {
                    format!("{}\n{body}", titles.join(" > "))
                }
            })
            .collect()
    }

    /// Use cached meaning vectors (sections without one rely on words only).
    pub fn attach_vectors(&mut self, cache: &crate::semantic::VectorCache) {
        self.vectors = self.embedding_texts().iter().map(|t| cache.vectors.get(&crate::semantic::text_key(t)).cloned()).collect();
    }

    /// Use the questions' vectors: `by_section` maps a section's embedding-text key
    /// (`semantic::text_key`) to the vectors of its questions.
    pub fn attach_asks(&mut self, by_section: &HashMap<u64, Vec<Vec<f32>>>) {
        self.asks = self.embedding_texts().iter().map(|t| by_section.get(&crate::semantic::text_key(t)).cloned().unwrap_or_default()).collect();
    }

    pub fn has_vectors(&self) -> bool {
        self.vectors.iter().any(Option::is_some)
    }

    /// Like `excerpts`, also ranking by meaning when the question's vector is given.
    pub fn excerpts_with(&self, q: &Query, budget: usize, query_vec: Option<&[f32]>) -> Option<String> {
        if self.whole.is_some() {
            return None;
        }
        let scored = match query_vec {
            Some(v) if self.has_vectors() => self.ranked_hybrid(q, v, SEMANTIC_WEIGHT),
            _ => self.ranked(q),
        };
        Some(self.render(&scored, budget, MIN_SCORE_RATIO))
    }

    /// Word score and meaning score, each scaled to the best match, added up.
    fn ranked_hybrid(&self, q: &Query, query_vec: &[f32], weight: f64) -> Vec<(usize, f64)> {
        let words = self.ranked(q);
        let top_words = words.first().map(|(_, s)| *s).unwrap_or(0.0).max(1e-9);
        let mut combined: HashMap<usize, f64> = words.into_iter().map(|(i, s)| (i, s / top_words)).collect();
        let mut sims: Vec<(usize, f32)> = self
            .vectors
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.sections[*i].hollow)
            .filter_map(|(i, v)| {
                let v = v.as_ref()?;
                // The closest of the section itself and the questions it answers, to the
                // question alone or with its context.
                let near = |q: &[f32]| self.asks.get(i).into_iter().flatten().map(|a| crate::semantic::dot(a, q)).fold(crate::semantic::dot(v, q), f32::max);
                Some((i, q.also.map(near).unwrap_or(f32::MIN).max(near(query_vec))))
            })
            .collect();
        sims.sort_by(|a, b| b.1.total_cmp(&a.1));
        sims.truncate(SEMANTIC_TOP_K);
        if let (Some(&(_, best)), Some(&(_, last))) = (sims.first(), sims.last()) {
            let span = (best - last).max(1e-6) as f64;
            for (i, sim) in sims {
                let boost = if self.learned[i] { LEARNED_BOOST } else { 1.0 };
                *combined.entry(i).or_default() += weight * boost * (sim - last) as f64 / span;
            }
        }
        let mut out: Vec<(usize, f64)> = combined.into_iter().collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Every matching section, best first: (index, score).
    fn ranked(&self, q: &Query) -> Vec<(usize, f64)> {
        let mut weights: HashMap<String, f64> = HashMap::new();
        let mut add = |text: &str, w: f64| {
            for t in tokenize(text) {
                *weights.entry(t).or_default() += w;
            }
        };
        add(q.latest, 3.0);
        if let Some(n) = q.now_showing {
            add(n, 2.0);
        }
        for l in q.recent {
            add(l, 1.0);
        }

        let mut scored: Vec<(usize, f64)> = self
            .sections
            .iter()
            .enumerate()
            .map(|(i, s)| (i, self.score(s, &weights) * if self.learned[i] { LEARNED_BOOST } else { 1.0 }))
            .filter(|(_, sc)| *sc > 0.0)
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored
    }

    fn render(&self, scored: &[(usize, f64)], budget: usize, min_ratio: f64) -> String {
        self.render_into(scored, budget, min_ratio, None)
    }

    /// The sections one request carries: best first, down to the score floor, within the budget.
    fn choose(&self, scored: &[(usize, f64)], budget: usize, min_ratio: f64) -> Vec<usize> {
        let mut chosen: Vec<usize> = Vec::new();
        let mut used = 0;
        // Weak matches far below the best one are noise (and make the request larger).
        let (ratio, most) = limits();
        // (A caller's own ratio stands; the shipped one can be tried at another value.)
        let min_ratio = if min_ratio == MIN_SCORE_RATIO { ratio } else { min_ratio };
        let floor = scored.first().map(|(_, top)| top * min_ratio).unwrap_or(0.0);
        for &(i, score) in scored {
            if score < floor || chosen.len() >= most {
                break;
            }
            // A bare heading is shown above its sections when one of them is sent; alone it says nothing.
            if self.sections[i].hollow {
                continue;
            }
            let len = self.sections[i].text.len();
            if used + len > budget {
                continue;
            }
            used += len;
            chosen.push(i);
        }
        chosen
    }

    /// `numbered`: each section gets its number in front and its text is added to the list.
    fn render_into(&self, scored: &[(usize, f64)], budget: usize, min_ratio: f64, mut numbered: Option<&mut Vec<String>>) -> String {
        let mut chosen = self.choose(scored, budget, min_ratio);
        // Learned answers first, then the docs in file order.
        chosen.sort_by_key(|&i| (!self.learned[i], i));

        // Emit in file order; parent headings (without their bodies) give context.
        let mut out = String::new();
        let mut shown: Vec<bool> = vec![false; self.sections.len()];
        for i in chosen {
            let mut chain = Vec::new();
            let mut p = self.sections[i].parent;
            while let Some(pi) = p {
                if shown[pi] {
                    break;
                }
                chain.push(pi);
                p = self.sections[pi].parent;
            }
            for pi in chain.into_iter().rev() {
                shown[pi] = true;
                out.push_str(&self.sections[pi].heading);
                out.push('\n');
            }
            shown[i] = true;
            let text = self.sections[i].text.trim_end();
            if let Some(sources) = numbered.as_deref_mut() {
                sources.push(text.to_string());
                out.push_str(&format!("[{}] ", sources.len()));
            }
            out.push_str(text);
            out.push_str("\n\n");
        }
        out.trim_end().to_string()
    }

    /// The sections one request carries, as titles from the file down ("Faq › Is there a
    /// free trial?"), best match first; a long section cut into parts is named once. Empty
    /// when the knowledge is sent whole. (For "Test a question": what was read.)
    pub fn sent_titles(&self, q: &Query, budget: usize, query_vec: Option<&[f32]>) -> Vec<String> {
        if self.whole.is_some() {
            return Vec::new();
        }
        let scored = match query_vec {
            Some(v) if self.has_vectors() => self.ranked_hybrid(q, v, SEMANTIC_WEIGHT),
            _ => self.ranked(q),
        };
        let mut out: Vec<String> = Vec::new();
        for i in self.choose(&scored, budget, MIN_SCORE_RATIO) {
            let title = self.chain(i).into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" › ");
            if !title.is_empty() && !out.contains(&title) {
                out.push(title);
            }
        }
        out
    }

    /// A section's titles from its file down: ["Faq", "Apartee FAQ", "Does Apartee record the call?"].
    fn chain(&self, i: usize) -> Vec<String> {
        let mut out = vec![self.sections[i].heading.trim_start_matches('#').trim().to_string()];
        let mut p = self.sections[i].parent;
        while let Some(pi) = p {
            out.push(self.sections[pi].heading.trim_start_matches('#').trim().to_string());
            p = self.sections[pi].parent;
        }
        out.reverse();
        out
    }

    /// The answer test's search scores (eval.rs): every section in ranked order as
    /// (titles, sent with this request), for a knowledge base searched in sections.
    #[cfg(test)]
    pub(super) fn ranking(&self, q: &Query, budget: usize, query_vec: Option<&[f32]>) -> Vec<(Vec<String>, bool)> {
        let scored = match query_vec {
            Some(v) if self.has_vectors() => self.ranked_hybrid(q, v, SEMANTIC_WEIGHT),
            _ => self.ranked(q),
        };
        let chosen: std::collections::HashSet<usize> = self.choose(&scored, budget, MIN_SCORE_RATIO).into_iter().collect();
        scored.iter().map(|&(i, _)| (self.chain(i), chosen.contains(&i))).collect()
    }

    /// Every section as (titles, text), for the answer test's reference passages.
    #[cfg(test)]
    pub(super) fn all_sections(&self) -> Vec<(Vec<String>, &str)> {
        (0..self.sections.len()).map(|i| (self.chain(i), self.sections[i].text.as_str())).collect()
    }

    fn score(&self, s: &Section, weights: &HashMap<String, f64>) -> f64 {
        let body = self.bm25(s, weights);
        if body == 0.0 {
            return 0.0;
        }
        // A title that names what was asked is the strongest signal: "Issue
        // Prioritization" for "how do you prioritize issues". Weighted by rarity.
        let idf = |t: &String| self.idf.get(t).copied().unwrap_or(0.0);
        let total: f64 = weights.iter().map(|(t, w)| w * idf(t)).sum();
        let in_title: f64 = weights.iter().filter(|(t, _)| s.title_terms.contains(*t)).map(|(t, w)| w * idf(t)).sum();
        body * (1.0 + TITLE_BOOST * in_title / total.max(1e-9))
    }

    fn bm25(&self, s: &Section, weights: &HashMap<String, f64>) -> f64 {
        let norm = K1 * (1.0 - B + B * s.len as f64 / self.avg_len.max(1.0));
        weights
            .iter()
            .filter_map(|(t, w)| {
                let tf = *s.terms.get(t)? as f64;
                Some(w * self.idf.get(t).copied().unwrap_or(0.0) * tf * (K1 + 1.0) / (tf + norm))
            })
            .sum()
    }
}

/// Every heading, or only the upper levels when that is too long.
fn outline(sections: &[Section]) -> String {
    for max_level in [6, 3, 2, 1] {
        let o = sections.iter().filter(|s| !s.part && s.level > 0 && s.level <= max_level).map(|s| s.heading.as_str()).collect::<Vec<_>>().join("\n");
        if o.len() <= OUTLINE_MAX_CHARS || max_level == 1 {
            return o.chars().take(OUTLINE_MAX_CHARS).collect();
        }
    }
    String::new()
}

fn heading_level(line: &str) -> Option<usize> {
    let t = line.trim_start();
    let n = t.chars().take_while(|c| *c == '#').count();
    (n > 0 && t[n..].starts_with(' ')).then_some(n)
}

fn split(markdown: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    // Open headings by level, for parents.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut current: Option<Section> = None;
    let finish_one = |s: Section, out: &mut Vec<Section>| {
        let mut s = s;
        let heading_text = s.heading.trim_start_matches('#').to_string();
        let mut terms: HashMap<String, usize> = HashMap::new();
        let mut len = 0;
        // The page and section titles above it say what it's about.
        let mut p = s.parent;
        let mut hops = 0;
        let mut title_terms: std::collections::HashSet<String> = tokenize(&heading_text).into_iter().collect();
        while let (Some(pi), true) = (p, hops < 3) {
            let parent = &out[pi];
            if parent.level >= 2 {
                for t in tokenize(parent.heading.trim_start_matches('#')) {
                    *terms.entry(t.clone()).or_default() += ANCESTOR_WEIGHT;
                    len += ANCESTOR_WEIGHT;
                    title_terms.insert(t);
                }
            }
            p = parent.parent;
            hops += 1;
        }
        for t in tokenize(&s.text) {
            *terms.entry(t).or_default() += 1;
            len += 1;
        }
        for t in tokenize(&heading_text) {
            *terms.entry(t).or_default() += HEADING_WEIGHT - 1;
            len += HEADING_WEIGHT - 1;
        }
        s.terms = terms;
        s.title_terms = title_terms;
        s.len = len;
        let body = if s.level > 0 { s.text.split_once('\n').map(|(_, b)| b).unwrap_or("") } else { s.text.as_str() };
        s.hollow = hollow_on() && body.chars().filter(|c| !c.is_whitespace()).count() < MIN_BODY_CHARS;
        out.push(s);
    };
    // A long section goes in as several, each starting with the heading line.
    let finish = |s: Section, out: &mut Vec<Section>| {
        if s.text.len() <= MAX_SECTION_CHARS {
            return finish_one(s, out);
        }
        let (head, body) = if s.level > 0 { s.text.split_once('\n').unwrap_or((s.text.as_str(), "")) } else { ("", s.text.as_str()) };
        for (n, part) in parts_of(body).into_iter().enumerate() {
            let text = if head.is_empty() { part } else { format!("{head}\n{part}") };
            finish_one(Section { level: s.level, heading: s.heading.clone(), parent: s.parent, text, terms: HashMap::new(), len: 0, title_terms: Default::default(), part: n > 0, hollow: false }, out);
        }
    };
    for line in markdown.lines() {
        if let Some(level) = heading_level(line) {
            if let Some(s) = current.take() {
                finish(s, &mut sections);
            }
            while stack.last().map(|(l, _)| *l >= level).unwrap_or(false) {
                stack.pop();
            }
            let idx = sections.len();
            current = Some(Section {
                level,
                heading: line.trim().to_string(),
                parent: stack.last().map(|(_, i)| *i),
                text: format!("{}\n", line.trim()),
                terms: HashMap::new(),
                len: 0,
                title_terms: Default::default(),
                part: false,
                hollow: false,
            });
            stack.push((level, idx));
        } else {
            let s = current.get_or_insert_with(|| Section {
                level: 0,
                heading: String::new(),
                parent: None,
                text: String::new(),
                terms: HashMap::new(),
                len: 0,
                title_terms: Default::default(),
                part: false,
                hollow: false,
            });
            s.text.push_str(line);
            s.text.push('\n');
        }
    }
    if let Some(s) = current.take() {
        finish(s, &mut sections);
    }
    sections
}

/// A long section's body in parts of about PART_CHARS, cut between paragraphs: a table or
/// a code block stays in one part, unless it alone is longer than a part (then it is cut
/// between its lines).
fn parts_of(body: &str) -> Vec<String> {
    // Blocks: runs of lines between blank lines, a fenced code block being one block.
    let mut blocks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    for line in body.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
        }
        if line.trim().is_empty() && !in_code {
            if !cur.trim().is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            cur.clear();
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    if !cur.trim().is_empty() {
        blocks.push(cur);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut part = String::new();
    let add = |piece: &str, part: &mut String, parts: &mut Vec<String>| {
        if !part.is_empty() && part.len() + piece.len() > PART_CHARS {
            parts.push(std::mem::take(part));
        }
        if !part.is_empty() {
            part.push('\n');
        }
        part.push_str(piece);
    };
    for b in blocks {
        if b.len() <= PART_CHARS {
            add(&b, &mut part, &mut parts);
        } else {
            // One very long block (a long table, a wall of text): between its lines. A table's
            // header goes at the top of every part, or a row's figures lose their columns.
            let lines: Vec<&str> = b.lines().collect();
            let header = (lines.len() > 2 && lines[0].trim_start().starts_with('|') && lines[1].trim_start().starts_with('|') && lines[1].contains("---"))
                .then(|| format!("{}\n{}\n", lines[0], lines[1]));
            // What came before this block ends its own part; the block's lines then fill
            // parts of their own, one line after the other (no blank line between rows).
            if !part.is_empty() {
                parts.push(std::mem::take(&mut part));
            }
            for line in &lines {
                if !part.is_empty() && part.len() + line.len() + 1 > PART_CHARS {
                    parts.push(std::mem::take(&mut part));
                    if let Some(h) = &header {
                        part.push_str(h);
                    }
                }
                part.push_str(line);
                part.push('\n');
            }
            if !part.is_empty() {
                parts.push(std::mem::take(&mut part));
            }
        }
    }
    if !part.trim().is_empty() {
        parts.push(part);
    }
    parts
}

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "you", "your", "are", "with", "that", "this", "can", "how", "what", "does", "our", "out", "not",
    "but", "from", "have", "has", "was", "were", "will", "would", "could", "should", "they", "them", "their", "there",
    "here", "then", "than", "into", "about", "also", "just", "like", "all", "any", "some", "one", "two", "use", "using",
    "used", "get", "got", "see", "let", "its", "it's", "we're", "you're", "i'm", "don't", "yes", "yeah", "okay", "so",
    "is", "it", "to", "of", "in", "on", "an", "a", "be", "do", "we", "me", "my", "or", "if", "as", "at", "by", "up", "am", "per",
    "les", "des", "une", "est", "pour", "que", "qui", "dans", "avec", "pas", "sur", "vous", "nous", "est-ce", "c'est",
    "le", "la", "de", "du", "et", "un", "il", "on", "ça", "au", "aux", "non",
    // Spanish (audit F.11): a Spanish call's filler words no longer pick knowledge sections.
    "el", "los", "las", "del", "por", "con", "unos", "unas", "qué", "cómo", "pero", "más", "sus", "esto", "esta", "este", "ese",
    "esa", "hay", "son", "está", "están", "usted", "ustedes", "nosotros", "muy", "cuando", "donde", "porque", "tiene", "tienen",
    "es", "una", "para", "como", "dos",
];

/// Lowercase words of 2+ characters, without stopwords; a light plural strip.
pub fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '-'))
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(w))
        .flat_map(|w| {
            let own = stem(w);
            // "deduplicate" also matches "duplicate", "unsupported" "supported",
            // "misconfiguration" "configuration".
            let base = ["mis", "non", "de", "un"]
                .iter()
                .find_map(|p| w.strip_prefix(p).filter(|rest| rest.len() >= 7 && rest.chars().all(|c| c.is_alphabetic())))
                .map(stem);
            std::iter::once(own).chain(base)
        })
        .collect()
}

/// Light English stemming so word forms match: "prioritize", "prioritization"
/// and "priorities" share a stem, as do "generate" and "generated".
fn stem(w: &str) -> String {
    if !w.chars().all(|c| c.is_ascii_alphabetic()) || w.len() <= 4 {
        return w.to_string();
    }
    let mut s = w.to_string();
    if s.ends_with("ies") {
        s.truncate(s.len() - 3);
        s.push('y');
    } else if s.ends_with('s') && !s.ends_with("ss") && !s.ends_with("us") && !s.ends_with("is") {
        s.pop();
    }
    const SUFFIXES: [&str; 19] = [
        "izations", "ization", "isation", "ations", "ation", "izing", "ising", "ized", "ised", "izes", "ize", "ise", "ments", "ment", "ions",
        "ion", "ing", "ed", "ly",
    ];
    for suf in SUFFIXES {
        if s.len() >= suf.len() + 4 && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    for suf in ["ity", "ive", "er", "e", "y"] {
        if s.len() >= suf.len() + 4 && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_section_is_cut_into_parts_that_can_be_sent() {
        // One heading over 40,000 characters: more than a request's whole budget.
        let mut doc = String::from("# Handbook\n## Deployment\n");
        for i in 0..400 {
            doc.push_str(&format!("Paragraph {i} about regions, clusters and rollout windows of the platform, with detail number {i}.\n\n"));
        }
        doc.push_str("The zebra clause: on-premise installs need the Kubernetes operator.\n\n## Other\nShort.\n");
        let mut i = 0;
        while doc.len() <= SEND_WHOLE_MAX_CHARS {
            doc.push_str(&format!("## Filler {i}\nLorem ipsum dolor sit amet {i}.\n"));
            i += 1;
        }
        let kb = KnowledgeBase::new(&doc);
        let parts: Vec<&Section> = kb.sections.iter().filter(|s| s.heading == "## Deployment").collect();
        assert!(parts.len() > 5, "{} parts", parts.len());
        assert!(parts.iter().all(|s| s.text.len() <= MAX_SECTION_CHARS && s.text.starts_with("## Deployment\n")));
        assert!(!parts[0].part && parts[1..].iter().all(|s| s.part));
        // Nothing is lost, and the outline names the section once.
        for i in [0, 199, 399] {
            assert_eq!(parts.iter().filter(|s| s.text.contains(&format!("detail number {i}."))).count(), 1);
        }
        assert_eq!(kb.outline.matches("## Deployment").count(), 1);
        // The answer at the end of the long section is found and sent.
        let q = Query { latest: "do on-premise installs need the Kubernetes operator?", now_showing: None, recent: &[], also: None };
        let sent = kb.excerpts(&q, EXCERPT_BUDGET_CHARS).unwrap();
        assert!(sent.contains("zebra clause"), "the part holding the answer is sent");
        assert!(sent.len() <= EXCERPT_BUDGET_CHARS);
    }

    #[test]
    fn a_long_table_keeps_its_header_in_every_part() {
        let mut t = String::from("| Plan | Seats | Price a seat |\n| --- | --- | --- |\n");
        for i in 0..300 {
            t.push_str(&format!("| Plan number {i} | {i} | ${} |\n", 10 + i));
        }
        let parts = parts_of(&t);
        assert!(parts.len() >= 3, "{}", parts.len());
        for p in &parts {
            assert!(p.starts_with("| Plan | Seats | Price a seat |\n| --- | --- | --- |\n"), "{}", &p[..80.min(p.len())]);
        }
        // Every row is there once.
        for i in [0, 150, 299] {
            assert_eq!(parts.iter().filter(|p| p.contains(&format!("| Plan number {i} |"))).count(), 1);
        }
    }

    #[test]
    fn parts_keep_tables_and_code_together() {
        let table: String = (0..30).map(|i| format!("| plan {i} | {i} seats |\n")).collect();
        let code = "```\nline one\n\nline two after a blank\n```\n";
        let filler = "word ".repeat(550);
        let body = format!("{filler}\n\n{table}\n{filler}\n\n{code}\n{filler}\n");
        let parts = parts_of(&body);
        assert!(parts.len() >= 3);
        assert_eq!(parts.iter().filter(|p| p.contains("| plan 0 |") && p.contains("| plan 29 |")).count(), 1);
        assert_eq!(parts.iter().filter(|p| p.contains("line one") && p.contains("line two after a blank")).count(), 1);
    }

    fn big_kb() -> String {
        let mut kb = String::from("# Acme KB\nIntro.\n# Integrations\n## Source control\nWe support GitHub, GitLab and Azure DevOps repositories.\n## Ticketing\nJira and ServiceNow tickets.\n# Security\n## Compliance\nSOC 2 Type II and ISO 27001.\n");
        // Pad with unrelated sections so the file is over the whole-file limit.
        let mut i = 0;
        while kb.len() <= SEND_WHOLE_MAX_CHARS {
            kb.push_str(&format!("## Filler {i}\nLorem ipsum dolor sit amet consectetur adipiscing elit sed tempor {i}.\n"));
            i += 1;
        }
        kb
    }

    #[test]
    fn small_file_is_sent_whole() {
        let kb = KnowledgeBase::new("# A\nfacts");
        assert!(kb.is_whole());
        assert!(kb.system_block().contains("facts"));
        assert!(kb.excerpts(&Query { latest: "facts", now_showing: None, recent: &[], also: None }, 1000).is_none());
    }

    #[test]
    fn large_file_sends_outline_and_matching_sections_with_parents() {
        let kb = KnowledgeBase::new(&big_kb());
        assert!(!kb.is_whole());
        let sys = kb.system_block();
        assert!(sys.contains("## Source control") && sys.contains("## Compliance"));
        assert!(!sys.contains("Azure DevOps repositories"), "outline only, no bodies");

        let ex = kb.excerpts(&Query { latest: "Do you support Azure DevOps?", now_showing: None, recent: &[], also: None }, 2_000).unwrap();
        assert!(ex.starts_with("# Integrations\n## Source control\nWe support GitHub"), "{ex}");
        assert!(!ex.contains("Lorem"));

        let ex = kb.excerpts(&Query { latest: "are you SOC 2 certified", now_showing: Some("Compliance"), recent: &[], also: None }, 2_000).unwrap();
        assert!(ex.contains("SOC 2 Type II"));
        assert!(ex.contains("# Security\n## Compliance"));
    }

    #[test]
    fn learned_answers_outrank_docs_and_long_outlines_keep_upper_levels() {
        let mut md = String::from("# Docs\n\n");
        for i in 0..800 {
            md.push_str(&format!("## Topic {i}\n### Detail heading number {i}\nContainer images registry scanning text {i}. {}\n", "filler ".repeat(20)));
        }
        md.push_str("# Learned answers\n\n## Do you offer hardened container images?\n\nNo, we scan the images you use.\n");
        let kb = KnowledgeBase::new(&md);
        assert!(!kb.is_whole());
        let block = kb.system_block();
        assert!(block.len() < OUTLINE_MAX_CHARS + 1_000, "outline capped: {}", block.len());
        assert!(!block.contains("### Detail heading"), "deep levels dropped");
        let ex = kb
            .excerpts(&Query { latest: "Do you offer hardened container images?", now_showing: None, recent: &[], also: None }, 2_000)
            .unwrap();
        assert!(ex.starts_with("# Learned answers\n## Do you offer hardened"), "learned answer first: {}", &ex[..80.min(ex.len())]);
    }

    #[test]
    fn cited_mode_numbers_each_section_and_keeps_its_text() {
        // Small: the whole file, every section numbered.
        let small = KnowledgeBase::new("# Product\n\nIntro.\n\n## Single sign-on\n\nSAML with Okta.\n\n## Pricing\n\n49 dollars a seat.");
        let (block, sources) = small.system_block_cited();
        assert_eq!(sources.len(), 3);
        assert!(block.contains("[2] ## Single sign-on"), "{block}");
        assert!(sources[2].contains("49 dollars"));
        assert!(small.excerpts_cited(&Query { latest: "sso", now_showing: None, recent: &[], also: None }, 4_000, None).is_none());
        // Large: the outline stays, the sections picked for the request are numbered from 1.
        let big = KnowledgeBase::new(&big_kb());
        assert!(big.system_block_cited().1.is_empty());
        let plain = big.excerpts(&Query { latest: "Do you support Azure DevOps?", now_showing: None, recent: &[], also: None }, 4_000).unwrap();
        let cited = big.excerpts_cited(&Query { latest: "Do you support Azure DevOps?", now_showing: None, recent: &[], also: None }, 4_000, None).unwrap();
        assert!(!cited.sources.is_empty());
        assert!(cited.text.starts_with("# Integrations\n[1] ## Source control\nWe support GitHub"), "{}", &cited.text[..200.min(cited.text.len())]);
        for (n, s) in cited.sources.iter().enumerate() {
            assert!(cited.text.contains(&format!("[{}] {}", n + 1, s.lines().next().unwrap())));
            assert!(plain.contains(s.as_str()), "the same sections as without numbers");
        }
    }

    #[test]
    fn excerpts_respect_the_budget() {
        let kb = KnowledgeBase::new(&big_kb());
        let ex = kb.excerpts(&Query { latest: "lorem ipsum filler", now_showing: None, recent: &[], also: None }, 3_000).unwrap();
        assert!(ex.len() <= 3_500, "{}", ex.len());
        assert!(kb.excerpts(&Query { latest: "", now_showing: None, recent: &[], also: None }, 3_000).unwrap().is_empty());
    }

    #[test]
    fn tokenizer_drops_stopwords_and_plurals() {
        assert_eq!(tokenize("Do you support the Repositories?"), vec!["support", "repositor"]);
        assert_eq!(tokenize("prioritize"), tokenize("Prioritization"));
        assert_eq!(tokenize("generated"), tokenize("generate"));
        assert!(tokenize("deduplicate").contains(&tokenize("duplicates")[0]));
        assert!(tokenize("misconfigurations").contains(&tokenize("configuration")[0]));
        assert!(tokenize("unsupported").contains(&tokenize("supported")[0]));
        assert_eq!(tokenize("SOC 2, ISO-27001"), vec!["soc", "iso-27001"]);
    }
}

/// Prints what a few real questions pull from a real company file. Run with:
///   APARTEE_TEST_KB=/path/to/company.md cargo test --lib kb_excerpts_on_real_file -- --ignored --nocapture
#[test]
#[ignore]
fn kb_excerpts_on_real_file() {
    let md = std::fs::read_to_string(std::env::var("APARTEE_TEST_KB").expect("set APARTEE_TEST_KB")).unwrap();
    let kb = KnowledgeBase::new(&md);
    eprintln!("file {} chars, system block {} chars", md.len(), kb.system_block().len());
    let cases: [(&str, Option<&str>); 4] = [
        ("We're using Azure DevOps to support that as well as GitHub.", Some("Repo Health")),
        ("Do you support SSO with Okta?", None),
        ("How is it priced, per developer?", None),
        ("Can it block a pull request when a secret is found?", None),
    ];
    for (latest, topic) in cases {
        let ex = kb.excerpts(&Query { latest, now_showing: topic, recent: &[], also: None }, EXCERPT_BUDGET_CHARS).unwrap();
        let heads: Vec<&str> = ex.lines().filter(|l| l.starts_with('#')).take(12).collect();
        eprintln!("\n{latest} [{topic:?}] -> {} chars\n  {}", ex.len(), heads.join("\n  "));
    }
}

/// Meaning search across call languages (0.1.21, the multilingual model): the same 18
/// questions from the public test set's product in English, French and Spanish,
/// each with the section that answers it. Counts how often that section ranks in the
/// top 3, words only and with each model, and prints the similarity of same-meaning and
/// different-topic questions (to set trends' SAME_MEANING).
///   APARTEE_EMBED_MODELS=<dir>[,<dir>...] (each with config.json, tokenizer.json, model.safetensors)
#[cfg(test)]
#[test]
#[ignore]
fn search_across_languages() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/public/knowledge");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    let doc = files.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect::<Vec<_>>().join("\n\n");
    // (section, [English, French, Spanish])
    let cases: [(&str, [&str; 3]); 18] = [
        ("Data residency", ["Can you keep our data in the EU?", "Pouvez-vous garder nos données dans l'UE ?", "¿Pueden guardar nuestros datos en la UE?"]),
        ("Certifications", ["What security certifications do you have?", "Quelles certifications de sécurité avez-vous ?", "¿Qué certificaciones de seguridad tienen?"]),
        ("Retention", ["How long do you keep our scan results?", "Combien de temps conservez-vous les résultats de nos analyses ?", "¿Cuánto tiempo conservan los resultados de nuestros análisis?"]),
        ("Encryption", ["Is our data encrypted?", "Nos données sont-elles chiffrées ?", "¿Nuestros datos están cifrados?"]),
        ("Single sign-on and user management", ["Can we use our identity provider to sign in?", "Peut-on se connecter avec notre fournisseur d'identité ?", "¿Podemos iniciar sesión con nuestro proveedor de identidad?"]),
        ("Self-hosted scanner", ["Can the scanner run inside our own network?", "Le scanner peut-il tourner dans notre propre réseau ?", "¿Puede el escáner ejecutarse en nuestra propia red?"]),
        ("Your source code", ["Do you store our source code?", "Stockez-vous notre code source ?", "¿Almacenan nuestro código fuente?"]),
        ("Dependencies (SCA)", ["Do you find vulnerable open-source libraries?", "Trouvez-vous les bibliothèques open source vulnérables ?", "¿Encuentran bibliotecas de código abierto vulnerables?"]),
        ("Containers", ["Can you scan our Docker images?", "Pouvez-vous analyser nos images Docker ?", "¿Pueden analizar nuestras imágenes Docker?"]),
        ("Ticketing", ["Can findings create tickets in our bug tracker?", "Les résultats peuvent-ils créer des tickets dans notre outil de suivi ?", "¿Los hallazgos pueden crear tickets en nuestro gestor de incidencias?"]),
        ("Notifications", ["Can we get alerted in our chat tool?", "Peut-on être alerté dans notre messagerie ?", "¿Podemos recibir alertas en nuestra herramienta de chat?"]),
        ("SIEM and data export", ["Can we send findings to our SIEM?", "Peut-on envoyer les résultats vers notre SIEM ?", "¿Podemos enviar los hallazgos a nuestro SIEM?"]),
        ("Auto-fix pull requests", ["Can it open a pull request with the fix?", "Peut-il ouvrir une pull request avec le correctif ?", "¿Puede abrir un pull request con la corrección?"]),
        ("Custom secret patterns", ["Can we add our own secret formats to detect?", "Peut-on ajouter nos propres formats de secrets à détecter ?", "¿Podemos añadir nuestros propios formatos de secretos a detectar?"]),
        ("Deduplication", ["Will we see the same issue twice from two scanners?", "Verra-t-on le même problème deux fois avec deux scanners ?", "¿Veremos el mismo problema dos veces desde dos escáneres?"]),
        ("Reports", ["Can we export a compliance report for auditors?", "Peut-on exporter un rapport de conformité pour les auditeurs ?", "¿Podemos exportar un informe de cumplimiento para los auditores?"]),
        ("Infrastructure as code", ["Do you check our cloud infrastructure templates?", "Vérifiez-vous nos modèles d'infrastructure cloud ?", "¿Revisan nuestras plantillas de infraestructura en la nube?"]),
        ("CI/CD", ["Can it block a build in our pipeline?", "Peut-il bloquer un build dans notre pipeline ?", "¿Puede bloquear una compilación en nuestro pipeline?"]),
    ];
    let langs = ["en", "fr", "es"];
    let kb = KnowledgeBase::split_always(&doc);
    // The level-2 heading at or above a section.
    let page_of = |kb: &KnowledgeBase, i: usize| -> String {
        let mut j = Some(i);
        while let Some(k) = j {
            if kb.sections[k].level == 2 {
                return kb.sections[k].heading.trim_start_matches('#').trim().to_string();
            }
            j = kb.sections[k].parent;
        }
        String::new()
    };
    let top3 = |kb: &KnowledgeBase, ranked: &[(usize, f64)], want: &str| -> bool {
        let mut pages: Vec<String> = Vec::new();
        for (i, _) in ranked {
            let p = page_of(kb, *i);
            if !pages.contains(&p) {
                pages.push(p);
            }
            if pages.len() == 3 {
                break;
            }
        }
        pages.iter().any(|p| p.eq_ignore_ascii_case(want))
    };
    let mut words = [0usize; 3];
    for (want, qs) in &cases {
        for (l, q) in qs.iter().enumerate() {
            words[l] += top3(&kb, &kb.ranked(&Query { latest: q, now_showing: None, recent: &[], also: None }), want) as usize;
        }
    }
    eprintln!("WORDS ONLY   top-3: {}", langs.iter().zip(words).map(|(l, n)| format!("{l} {n}/18")).collect::<Vec<_>>().join(" · "));
    let Ok(models) = std::env::var("APARTEE_EMBED_MODELS") else { return };
    for model_dir in models.split(',') {
        let e = crate::semantic::Embedder::load(std::path::Path::new(model_dir)).unwrap();
        let cache_dir = std::env::temp_dir().join(format!("apartee-lang-eval-{:?}", e.flavor));
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let mut cache = crate::semantic::VectorCache::load(&cache_dir);
        let texts = kb.embedding_texts();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let keys: Vec<u64> = texts.iter().map(|t| crate::semantic::text_key(t)).collect();
        for (k, v) in keys.iter().zip(e.embed_passages(&refs).unwrap()) {
            cache.vectors.insert(*k, v);
        }
        let mut kbv = KnowledgeBase::split_always(&doc);
        kbv.attach_vectors(&cache);
        let mut found = [0usize; 3];
        for (want, qs) in &cases {
            for (l, q) in qs.iter().enumerate() {
                let qv = e.embed_query(q).unwrap();
                let ranked = kbv.ranked_hybrid(&Query { latest: q, now_showing: None, recent: &[], also: None }, &qv, SEMANTIC_WEIGHT);
                let ok = top3(&kbv, &ranked, want);
                found[l] += ok as usize;
                if !ok {
                    eprintln!("   {:?} miss [{}] {}", e.flavor, langs[l], q);
                }
            }
        }
        eprintln!("{:?} + words top-3: {}", e.flavor, langs.iter().zip(found).map(|(l, n)| format!("{l} {n}/18")).collect::<Vec<_>>().join(" · "));
        // Trends' threshold: the same question in two languages vs two different questions.
        let all: Vec<&str> = cases.iter().flat_map(|(_, qs)| qs.iter().copied()).collect();
        let v = e.embed_similar(&all).unwrap();
        let (mut same, mut diff) = (Vec::new(), Vec::new());
        for a in 0..all.len() {
            for b in a + 1..all.len() {
                let s = crate::semantic::dot(&v[a], &v[b]);
                if a / 3 == b / 3 { same.push(s) } else { diff.push(s) }
            }
        }
        same.sort_by(|a, b| a.total_cmp(b));
        diff.sort_by(|a, b| a.total_cmp(b));
        let pct = |v: &[f32], p: f64| v[((v.len() - 1) as f64 * p) as usize];
        eprintln!(
            "{:?} similarity: same meaning min {:.3} p10 {:.3} median {:.3} · different topics median {:.3} p99 {:.3} max {:.3}",
            e.flavor, same[0], pct(&same, 0.1), pct(&same, 0.5), pct(&diff, 0.5), pct(&diff, 0.99), diff[diff.len() - 1]
        );
    }
}
