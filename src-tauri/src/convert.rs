//! Turn PDF, Word, PowerPoint, Excel, CSV, text and web pages into Markdown knowledge, on the Mac.

use std::io::Read;

use anyhow::{anyhow, bail, Context, Result};

/// File types accepted as knowledge.
#[allow(dead_code)]
pub const EXTENSIONS: [&str; 10] = ["md", "markdown", "txt", "pdf", "docx", "pptx", "xlsx", "csv", "html", "htm"];

fn extension(file_name: &str) -> String {
    file_name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// "Security questionnaire 2026.pdf" -> "Security questionnaire 2026"
fn title_of(file_name: &str) -> String {
    file_name.rsplit_once('.').map(|(s, _)| s).unwrap_or(file_name).replace(['_'], " ").trim().to_string()
}

/// Markdown for a file's bytes, chosen by its extension.
pub fn to_markdown(file_name: &str, bytes: &[u8]) -> Result<String> {
    let title = title_of(file_name);
    let md = match extension(file_name).as_str() {
        "md" | "markdown" => String::from_utf8_lossy(bytes).into_owned(),
        "txt" => format!("# {title}\n\n{}", String::from_utf8_lossy(bytes)),
        "html" | "htm" => html_to_markdown(&String::from_utf8_lossy(bytes))?,
        "docx" => docx_to_markdown(bytes)?,
        "pptx" => pptx_to_markdown(&title, bytes)?,
        "xlsx" => xlsx_to_markdown(&title, bytes)?,
        "csv" => csv_to_markdown(&title, &String::from_utf8_lossy(bytes)),
        "pdf" => pdf_to_markdown(&title, bytes)?,
        other => bail!(
            "{} files can't be added: use PDF, Word (.docx), PowerPoint (.pptx), Excel (.xlsx), CSV, Markdown, text or HTML",
            if other.is_empty() { "these" } else { other }
        ),
    };
    if md.trim().is_empty() {
        bail!("no text found in {file_name} (a scanned PDF has no text to read)");
    }
    Ok(md)
}

/// Text page by page, each page a section (PDFs rarely keep their headings).
fn pdf_to_markdown(title: &str, bytes: &[u8]) -> Result<String> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| anyhow!("read PDF: {e}"))?;
    let mut out = format!("# {title}\n\n");
    for (i, page) in pages.iter().enumerate() {
        let text = tidy_pdf_text(page);
        if text.is_empty() {
            continue;
        }
        out.push_str(&format!("## {title}, page {}\n\n{text}\n\n", i + 1));
    }
    if out.lines().count() <= 2 {
        return Ok(String::new());
    }
    Ok(out)
}

/// Join lines broken mid-sentence; keep paragraph breaks.
fn tidy_pdf_text(page: &str) -> String {
    let mut out = String::new();
    for para in page.split("\n\n") {
        let joined = para.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
        let joined = joined.split_whitespace().collect::<Vec<_>>().join(" ").replace('ﬁ', "fi").replace('ﬂ', "fl").replace('ﬀ', "ff");
        if !joined.is_empty() {
            out.push_str(&joined);
            out.push_str("\n\n");
        }
    }
    out.trim().to_string()
}

/// Word: headings (Heading 1-6, Title, and translated style names such as
/// "Titre 1"), lists and tables, from word/document.xml.
fn docx_to_markdown(bytes: &[u8]) -> Result<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("not a Word (.docx) file")?;
    let mut xml = String::new();
    zip.by_name("word/document.xml").context("not a Word (.docx) file")?.read_to_string(&mut xml)?;
    let doc = roxmltree::Document::parse(&xml).context("read the Word document")?;
    let body = doc.descendants().find(|n| n.tag_name().name() == "body").ok_or_else(|| anyhow!("empty Word document"))?;

    // First pass: what each block is. Many documents (Google Docs, Pages exports)
    // mark headings with bold, larger text instead of heading styles.
    enum Block {
        Para { text: String, style_level: Option<usize>, list: bool, size: u32, bold: bool },
        Table(String),
    }
    let mut blocks = Vec::new();
    for block in body_blocks(body) {
        match block.tag_name().name() {
            "p" => {
                let text = para_text(block).trim().to_string();
                if !text.is_empty() {
                    let (size, bold) = run_format(block);
                    blocks.push(Block::Para { style_level: heading_level(block), list: is_list_item(block), size, bold, text });
                }
            }
            "tbl" => {
                let mut t = String::new();
                for (i, row) in block.children().filter(|n| n.tag_name().name() == "tr").enumerate() {
                    let cells: Vec<String> = row
                        .children()
                        .filter(|n| n.tag_name().name() == "tc")
                        .map(|c| c.descendants().filter(|n| n.tag_name().name() == "p").map(para_text).collect::<Vec<_>>().join(" ").replace('|', "/"))
                        .collect();
                    t.push_str(&format!("| {} |\n", cells.join(" | ")));
                    if i == 0 {
                        t.push_str(&format!("|{}\n", " --- |".repeat(cells.len())));
                    }
                }
                blocks.push(Block::Table(t));
            }
            _ => {}
        }
    }
    // Body text size: the most common size, weighted by text length.
    let mut by_size: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for b in &blocks {
        if let Block::Para { text, size, style_level: None, .. } = b {
            *by_size.entry(*size).or_default() += text.len();
        }
    }
    let body_size = by_size.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s).unwrap_or(0);
    let looks_like_heading = |text: &str, size: u32, bold: bool| {
        bold && text.chars().count() <= 120 && !text.ends_with('.') && !text.ends_with(',') && size >= body_size
    };
    let mut heading_sizes: Vec<u32> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Para { text, size, bold, style_level: None, list: false } if looks_like_heading(text, *size, *bold) => Some(*size),
            _ => None,
        })
        .collect();
    heading_sizes.sort_unstable_by(|a, b| b.cmp(a));
    heading_sizes.dedup();

    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Table(t) => {
                out.push_str(&t);
                out.push('\n');
            }
            Block::Para { text, style_level, list, size, bold } => {
                let bullet = text.strip_prefix('•').or_else(|| text.strip_prefix('·')).or_else(|| text.strip_prefix('–')).map(str::trim);
                let level = style_level.or_else(|| {
                    (!list && bullet.is_none() && looks_like_heading(&text, size, bold))
                        .then(|| heading_sizes.iter().position(|s| *s == size).map(|p| p + 1).unwrap_or(1).min(6))
                });
                match (level, bullet) {
                    (Some(l), _) => out.push_str(&format!("\n{} {}\n\n", "#".repeat(l), text)),
                    (None, Some(b)) => out.push_str(&format!("- {b}\n")),
                    (None, None) if list => out.push_str(&format!("- {text}\n")),
                    (None, None) => out.push_str(&format!("{text}\n\n")),
                }
            }
        }
    }
    // Footnotes and endnotes hold conditions and sources ("* on the Enterprise plan only").
    for part in ["word/footnotes.xml", "word/endnotes.xml"] {
        let mut notes = String::new();
        if zip.by_name(part).ok().and_then(|mut f| f.read_to_string(&mut notes).ok()).is_none() {
            continue;
        }
        let Ok(doc) = roxmltree::Document::parse(&notes) else { continue };
        let texts: Vec<String> = doc
            .descendants()
            .filter(|n| matches!(n.tag_name().name(), "footnote" | "endnote"))
            .map(|n| n.descendants().filter(|p| p.tag_name().name() == "p").map(para_text).collect::<Vec<_>>().join(" ").trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if !texts.is_empty() {
            out.push_str("\n\n## Notes\n\n");
            for t in texts {
                out.push_str(&format!("- {t}\n"));
            }
        }
    }
    Ok(out.trim().to_string())
}

/// The body's paragraphs and tables in order, including those inside content controls
/// (form fields and template blocks, `w:sdt`), which wrap them one or more levels down.
fn body_blocks<'a>(parent: roxmltree::Node<'a, 'a>) -> Vec<roxmltree::Node<'a, 'a>> {
    let mut out = Vec::new();
    for n in parent.children().filter(|n| n.is_element()) {
        match n.tag_name().name() {
            "p" | "tbl" => out.push(n),
            "sdt" => {
                if let Some(content) = n.children().find(|c| c.tag_name().name() == "sdtContent") {
                    out.extend(body_blocks(content));
                }
            }
            _ => {}
        }
    }
    out
}

/// One Markdown table from rows of cells; the first row is its header. Cells lose their
/// line breaks and "|"; empty rows and columns that are empty everywhere are left out.
fn table(rows: &[Vec<String>]) -> String {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| r.iter().map(|c| c.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "/")).collect::<Vec<String>>())
        .filter(|r: &Vec<String>| r.iter().any(|c| !c.is_empty()))
        .collect();
    let width = rows.iter().map(|r| r.iter().rposition(|c| !c.is_empty()).map(|i| i + 1).unwrap_or(0)).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (i, r) in rows.iter().enumerate() {
        let cells: Vec<&str> = (0..width).map(|k| r.get(k).map(String::as_str).unwrap_or("")).collect();
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
        if i == 0 {
            out.push_str(&format!("|{}\n", " --- |".repeat(width)));
        }
    }
    out
}

/// The most rows and columns of one sheet that are kept.
const MAX_ROWS: usize = 2_000;
const MAX_COLS: usize = 40;

/// PowerPoint: each slide a section, "## <its title>, slide N", with its text boxes as
/// points, its tables as tables, and its speaker notes (often where the answer is).
fn pptx_to_markdown(title: &str, bytes: &[u8]) -> Result<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("not a PowerPoint (.pptx) file")?;
    let mut slides: Vec<usize> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter_map(|n| n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok())
        .collect();
    slides.sort_unstable();
    if slides.is_empty() {
        bail!("not a PowerPoint (.pptx) file");
    }
    let read = |zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str| -> Option<String> {
        let mut xml = String::new();
        zip.by_name(name).ok()?.read_to_string(&mut xml).ok()?;
        Some(xml)
    };
    // The text of one a:p, its runs joined.
    let para = |p: roxmltree::Node| -> String {
        p.descendants().filter(|n| n.tag_name().name() == "t").filter_map(|n| n.text()).collect::<Vec<_>>().join("").split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let mut out = format!("# {title}\n\n");
    for n in slides {
        let Some(xml) = read(&mut zip, &format!("ppt/slides/slide{n}.xml")) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
        let mut heading = None;
        let mut body = String::new();
        for shape in doc.descendants().filter(|s| matches!(s.tag_name().name(), "sp" | "graphicFrame")) {
            if shape.tag_name().name() == "graphicFrame" {
                let rows: Vec<Vec<String>> = shape
                    .descendants()
                    .filter(|r| r.tag_name().name() == "tr")
                    .map(|r| r.children().filter(|c| c.tag_name().name() == "tc").map(|c| c.descendants().filter(|p| p.tag_name().name() == "p").map(para).collect::<Vec<_>>().join(" ")).collect())
                    .collect();
                let t = table(&rows);
                if !t.is_empty() {
                    body.push_str(&format!("\n{t}\n"));
                }
                continue;
            }
            let kind = shape.descendants().find(|p| p.tag_name().name() == "ph").and_then(|p| p.attribute("type")).unwrap_or("");
            // Slide numbers, dates and footers say nothing.
            if matches!(kind, "sldNum" | "dt" | "ftr") {
                continue;
            }
            let lines: Vec<String> = shape.descendants().filter(|p| p.tag_name().name() == "p").map(para).filter(|t| !t.is_empty()).collect();
            if lines.is_empty() {
                continue;
            }
            if heading.is_none() && matches!(kind, "title" | "ctrTitle") {
                heading = Some(lines.join(" "));
            } else {
                for l in lines {
                    body.push_str(&format!("- {l}\n"));
                }
            }
        }
        let notes = read(&mut zip, &format!("ppt/notesSlides/notesSlide{n}.xml")).and_then(|xml| {
            let doc = roxmltree::Document::parse(&xml).ok()?;
            let text: Vec<String> = doc
                .descendants()
                .filter(|s| s.tag_name().name() == "sp")
                .filter(|s| s.descendants().find(|p| p.tag_name().name() == "ph").and_then(|p| p.attribute("type")) == Some("body"))
                .flat_map(|s| s.descendants().filter(|p| p.tag_name().name() == "p").map(para).collect::<Vec<_>>())
                .filter(|t| !t.is_empty())
                .collect();
            (!text.is_empty()).then(|| text.join(" "))
        });
        if heading.is_none() && body.trim().is_empty() && notes.is_none() {
            continue;
        }
        out.push_str(&format!("## {}, slide {n}\n\n{}", heading.as_deref().unwrap_or(title), body.trim_start_matches('\n')));
        if let Some(notes) = notes {
            out.push_str(&format!("\nNotes: {notes}\n"));
        }
        out.push('\n');
    }
    if out.lines().count() <= 2 {
        return Ok(String::new());
    }
    Ok(out.trim().to_string())
}

/// Excel: each sheet a section with its cells as one table (the first row its header),
/// up to 2,000 rows and 40 columns. Values as stored: a formula gives its last result.
fn xlsx_to_markdown(title: &str, bytes: &[u8]) -> Result<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("not an Excel (.xlsx) file")?;
    let mut read = |name: &str| -> Option<String> {
        let mut xml = String::new();
        zip.by_name(name).ok()?.read_to_string(&mut xml).ok()?;
        Some(xml)
    };
    let workbook = read("xl/workbook.xml").context("not an Excel (.xlsx) file")?;
    // Shared strings: a cell of type "s" holds an index into them.
    let strings: Vec<String> = read("xl/sharedStrings.xml")
        .and_then(|xml| {
            let doc = roxmltree::Document::parse(&xml).ok()?;
            Some(doc.descendants().filter(|n| n.tag_name().name() == "si").map(|si| si.descendants().filter(|t| t.tag_name().name() == "t").filter_map(|t| t.text()).collect::<String>()).collect())
        })
        .unwrap_or_default();
    // Sheet names in order, and which file holds each (workbook.xml.rels).
    let wb = roxmltree::Document::parse(&workbook).context("read the Excel workbook")?;
    let rels = read("xl/_rels/workbook.xml.rels").unwrap_or_default();
    let rels_doc = roxmltree::Document::parse(&rels).ok();
    let target = |rid: &str| -> Option<String> {
        let t = rels_doc.as_ref()?.descendants().find(|r| r.attribute("Id") == Some(rid))?.attribute("Target")?;
        Some(if let Some(abs) = t.strip_prefix('/') { abs.to_string() } else { format!("xl/{t}") })
    };
    let sheets: Vec<(String, String)> = wb
        .descendants()
        .filter(|n| n.tag_name().name() == "sheet")
        .enumerate()
        .map(|(i, s)| {
            let name = s.attribute("name").unwrap_or("Sheet").to_string();
            let rid = s.attributes().find(|a| a.name() == "id").map(|a| a.value().to_string()).unwrap_or_default();
            (name, target(&rid).unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1)))
        })
        .collect();
    let column = |cell_ref: &str| -> usize {
        cell_ref.chars().take_while(|c| c.is_ascii_alphabetic()).fold(0usize, |n, c| n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1)).saturating_sub(1)
    };
    let mut out = format!("# {title}\n\n");
    for (name, file) in sheets {
        let Some(xml) = read(&file) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row in doc.descendants().filter(|n| n.tag_name().name() == "row").take(MAX_ROWS) {
            let mut cells: Vec<String> = Vec::new();
            for (k, c) in row.children().filter(|n| n.tag_name().name() == "c").enumerate() {
                let col = c.attribute("r").map(column).unwrap_or(k);
                if col >= MAX_COLS {
                    continue;
                }
                let v = c.children().find(|n| n.tag_name().name() == "v").and_then(|v| v.text()).unwrap_or("");
                let text = match c.attribute("t") {
                    Some("s") => v.parse::<usize>().ok().and_then(|i| strings.get(i)).cloned().unwrap_or_default(),
                    Some("inlineStr") => c.descendants().filter(|t| t.tag_name().name() == "t").filter_map(|t| t.text()).collect(),
                    Some("b") => if v == "1" { "yes" } else { "no" }.to_string(),
                    _ => v.to_string(),
                };
                if cells.len() <= col {
                    cells.resize(col + 1, String::new());
                }
                cells[col] = text;
            }
            rows.push(cells);
        }
        let t = table(&rows);
        if !t.is_empty() {
            out.push_str(&format!("## {name}\n\n{t}\n"));
        }
    }
    if out.lines().count() <= 2 {
        return Ok(String::new());
    }
    Ok(out.trim().to_string())
}

/// CSV (commas or semicolons, quoted cells): one table.
fn csv_to_markdown(title: &str, text: &str) -> String {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut row, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.truncate(MAX_ROWS);
    for r in &mut rows {
        r.truncate(MAX_COLS);
    }
    let t = table(&rows);
    if t.is_empty() {
        String::new()
    } else {
        format!("# {title}\n\n{t}")
    }
}

/// The largest text size in a paragraph (half-points) and whether all its text is bold.
fn run_format(p: roxmltree::Node) -> (u32, bool) {
    let mut size = 0;
    let mut all_bold = true;
    let mut any = false;
    for r in p.descendants().filter(|n| n.tag_name().name() == "r") {
        if !r.descendants().any(|n| n.tag_name().name() == "t" && !n.text().unwrap_or("").trim().is_empty()) {
            continue;
        }
        any = true;
        let rpr = r.children().find(|n| n.tag_name().name() == "rPr");
        let bold = rpr.is_some_and(|x| {
            x.children().any(|n| n.tag_name().name() == "b" && n.attributes().find(|a| a.name() == "val").map(|a| a.value() != "0" && a.value() != "false").unwrap_or(true))
        });
        all_bold &= bold;
        if let Some(sz) = rpr.and_then(|x| x.children().find(|n| n.tag_name().name() == "sz")).and_then(|n| n.attributes().find(|a| a.name() == "val")).and_then(|a| a.value().parse::<u32>().ok()) {
            size = size.max(sz);
        }
    }
    (size, any && all_bold)
}

fn para_text(p: roxmltree::Node) -> String {
    let mut s = String::new();
    for n in p.descendants() {
        match n.tag_name().name() {
            "t" => s.push_str(n.text().unwrap_or("")),
            "tab" => s.push(' '),
            "br" | "cr" => s.push(' '),
            _ => {}
        }
    }
    s
}

fn style_of<'a>(p: roxmltree::Node<'a, 'a>) -> Option<&'a str> {
    p.children()
        .find(|n| n.tag_name().name() == "pPr")?
        .children()
        .find(|n| n.tag_name().name() == "pStyle")?
        .attributes()
        .find(|a| a.name() == "val")
        .map(|a| a.value())
}

/// "Heading2", "heading 2", "Titre2", "Titulo2", "Title" -> level.
fn heading_level(p: roxmltree::Node) -> Option<usize> {
    let style = style_of(p)?.to_lowercase().replace(' ', "");
    if style == "title" || style == "titre" {
        return Some(1);
    }
    for prefix in ["heading", "titre", "titulo", "título", "kop"] {
        if let Some(pos) = style.find(prefix) {
            let digits: String = style[pos + prefix.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<usize>() {
                return Some(n.clamp(1, 6));
            }
        }
    }
    None
}

fn is_list_item(p: roxmltree::Node) -> bool {
    p.children().find(|n| n.tag_name().name() == "pPr").is_some_and(|ppr| ppr.children().any(|n| n.tag_name().name() == "numPr"))
        || style_of(p).is_some_and(|s| s.to_lowercase().contains("list"))
}

/// The page's title, from <title> or the first <h1>.
pub fn html_title(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    for (open, close) in [("<title", "</title>"), ("<h1", "</h1>")] {
        if let Some(start) = lower.find(open) {
            let after = start + lower[start..].find('>')? + 1;
            let end = after + lower[after..].find(close)?;
            let t = strip_tags(&html[after..end]);
            let t = t.split(" | ").next().unwrap_or(&t).split(" – ").next().unwrap_or(&t).trim().to_string();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&nbsp;", " ").replace("&#39;", "'").replace("&quot;", "\"")
}

/// The main content of a web page as Markdown (no menus, scripts or footers).
pub fn html_to_markdown(html: &str) -> Result<String> {
    let lower = html.to_lowercase();
    // Prefer <main> or <article> when the page has one.
    let main = ["<main", "<article"].iter().find_map(|tag| {
        let start = lower.find(tag)?;
        let close = format!("</{}>", &tag[1..]);
        let end = lower.rfind(&close)? + close.len();
        (end > start).then(|| &html[start..end])
    });
    let converter = htmd::HtmlToMarkdown::builder()
        .skip_tags(vec!["script", "style", "noscript", "nav", "header", "footer", "aside", "form", "svg", "img", "iframe", "button"])
        .build();
    let mut md = converter.convert(main.unwrap_or(html)).map_err(|e| anyhow!("read the web page: {e}"))?;
    if let Some(title) = html_title(html) {
        if !md.trim_start().starts_with("# ") {
            md = format!("# {title}\n\n{md}");
        }
    }
    // Collapse blank lines.
    let mut out = String::new();
    let mut blank = 0;
    for l in md.lines() {
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l.trim_end());
        out.push('\n');
    }
    Ok(out.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn docx(document_xml: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(document_xml.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn word_headings_lists_and_tables_become_markdown() {
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Security</w:t></w:r></w:p>
            <w:p><w:r><w:t>We are SOC 2 </w:t></w:r><w:r><w:t>Type II.</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Titre2"/></w:pPr><w:r><w:t>Données</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>EU hosting</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Feature</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Azure</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>Repo Health</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Yes</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body></w:document>"#;
        let md = to_markdown("Security answers.docx", &docx(xml)).unwrap();
        assert!(md.starts_with("# Security\n\nWe are SOC 2 Type II."), "{md}");
        assert!(md.contains("## Données\n\n- EU hosting"), "{md}");
        assert!(md.contains("| Feature | Azure |\n| --- | --- |\n| Repo Health | Yes |"), "{md}");
    }

    #[test]
    fn web_pages_keep_the_main_content() {
        let html = "<html><head><title>Pricing | Acme</title><script>x()</script></head><body><nav>Home Docs</nav><main><h2>Plans</h2><p>Pro is <b>$49</b>.</p></main><footer>© Acme</footer></body></html>";
        let md = to_markdown("pricing.html", html.as_bytes()).unwrap();
        assert!(md.starts_with("# Pricing"), "{md}");
        assert!(md.contains("## Plans") && md.contains("**$49**"), "{md}");
        assert!(!md.contains("Home Docs") && !md.contains("x()") && !md.contains("© Acme"), "{md}");
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, content) in files {
                z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(content.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn word_form_fields_and_footnotes_are_read() {
        let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
        let doc = format!(
            r#"<w:document {w}><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plans</w:t></w:r></w:p>
            <w:sdt><w:sdtContent><w:p><w:r><w:t>SCIM is included.</w:t></w:r></w:p>
              <w:sdt><w:sdtContent><w:p><w:r><w:t>Nested field text.</w:t></w:r></w:p></w:sdtContent></w:sdt></w:sdtContent></w:sdt>
            </w:body></w:document>"#
        );
        let notes = format!(r#"<w:footnotes {w}><w:footnote><w:p><w:r><w:t>On the Enterprise plan only.</w:t></w:r></w:p></w:footnote></w:footnotes>"#);
        let md = to_markdown("plans.docx", &zipped(&[("word/document.xml", &doc), ("word/footnotes.xml", &notes)])).unwrap();
        assert!(md.contains("SCIM is included.") && md.contains("Nested field text."), "{md}");
        assert!(md.ends_with("## Notes\n\n- On the Enterprise plan only."), "{md}");
    }

    #[test]
    fn slides_become_sections_with_their_notes_and_tables() {
        let ns = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
        let slide = |title: &str, body: &str, extra: &str| {
            format!(
                r#"<p:sld {ns}><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p><a:p><a:r><a:t>From 3 </a:t></a:r><a:r><a:t>seats</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>7</a:t></a:r></a:p></p:txBody></p:sp>
                {extra}</p:spTree></p:cSld></p:sld>"#
            )
        };
        let tbl = r#"<p:graphicFrame><a:graphic><a:graphicData><a:tbl><a:tr><a:tc><a:txBody><a:p><a:r><a:t>Plan</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>Price</a:t></a:r></a:p></a:txBody></a:tc></a:tr><a:tr><a:tc><a:txBody><a:p><a:r><a:t>Team</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>$59</a:t></a:r></a:p></a:txBody></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#;
        let notes = format!(r#"<p:notes {ns}><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Yearly billing is $49.</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>2</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#);
        // Slide 10 comes after slide 2, whatever the order in the file.
        let deck = zipped(&[
            ("ppt/slides/slide10.xml", &slide("Security", "No audio is kept", "")),
            ("ppt/slides/slide2.xml", &slide("Pricing", "Team plan", tbl)),
            ("ppt/notesSlides/notesSlide2.xml", &notes),
        ]);
        let md = to_markdown("Sales deck.pptx", &deck).unwrap();
        assert!(md.starts_with("# Sales deck\n\n## Pricing, slide 2\n\n- Team plan\n- From 3 seats\n"), "{md}");
        assert!(md.contains("| Plan | Price |\n| --- | --- |\n| Team | $59 |"), "{md}");
        assert!(md.contains("Notes: Yearly billing is $49."), "{md}");
        assert!(md.find("## Security, slide 10").unwrap() > md.find("slide 2").unwrap(), "{md}");
        assert!(!md.contains("- 7"), "the slide number is left out: {md}");
    }

    #[test]
    fn sheets_become_tables() {
        let ns = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
        let workbook = format!(r#"<workbook {ns}><sheets><sheet name="Prices" sheetId="1" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/></sheets></workbook>"#);
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="worksheets/sheet2.xml"/></Relationships>"#;
        let strings = format!(r#"<sst {ns}><si><t>Plan</t></si><si><t>Price a seat</t></si><si><r><t>Te</t></r><r><t>am</t></r></si><si><t>Notes | more</t></si></sst>"#);
        let sheet1 = format!(
            r#"<worksheet {ns}><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="D1" t="s"><v>3</v></c></row>
            <row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>59</v></c><c r="D2" t="inlineStr"><is><t>billed monthly</t></is></c></row>
            <row r="3"></row>
            </sheetData></worksheet>"#
        );
        let sheet2 = format!(r#"<worksheet {ns}><sheetData/></worksheet>"#);
        let book = zipped(&[("xl/workbook.xml", &workbook), ("xl/_rels/workbook.xml.rels", rels), ("xl/sharedStrings.xml", &strings), ("xl/worksheets/sheet1.xml", &sheet1), ("xl/worksheets/sheet2.xml", &sheet2)]);
        let md = to_markdown("Price list.xlsx", &book).unwrap();
        assert_eq!(md, "# Price list\n\n## Prices\n\n| Plan | Price a seat |  | Notes / more |\n| --- | --- | --- | --- |\n| Team | 59 |  | billed monthly |");
    }

    #[test]
    fn csv_becomes_a_table() {
        let md = to_markdown("limits.csv", "\u{feff}Plan;Seats;Note\r\nTeam;3;\"from 3; pooled\"\r\nTrial;1;\"says \"\"free\"\"\"\r\n".as_bytes()).unwrap();
        assert_eq!(md, "# limits\n\n| Plan | Seats | Note |\n| --- | --- | --- |\n| Team | 3 | from 3; pooled |\n| Trial | 1 | says \"free\" |\n");
        assert!(to_markdown("empty.csv", b"\n\n").is_err());
    }

    #[test]
    fn text_and_unsupported_files() {
        assert_eq!(to_markdown("notes.txt", b"Hello").unwrap(), "# notes\n\nHello");
        assert!(to_markdown("deck.pptx", b"x").is_err(), "not a real deck");
        assert!(to_markdown("deck.key", b"x").is_err());
        assert!(to_markdown("empty.pdf", b"not a pdf").is_err());
    }
}

/// A real spreadsheet or deck: APARTEE_TEST_FILE=<path>. Prints its size as Markdown and its first lines.
#[cfg(test)]
#[test]
#[ignore]
fn real_office_file() {
    let path = std::path::PathBuf::from(std::env::var("APARTEE_TEST_FILE").unwrap());
    let md = to_markdown(&path.file_name().unwrap().to_string_lossy(), &std::fs::read(&path).unwrap()).unwrap();
    eprintln!("{} characters, {} lines, {} table rows", md.len(), md.lines().count(), md.lines().filter(|l| l.starts_with('|')).count());
    for l in md.lines().take(6) {
        eprintln!("  {}", l.chars().take(140).collect::<String>());
    }
}

/// Real files made by macOS tools: APARTEE_TEST_DOCS=<dir with sec.docx, sec.pdf>
#[cfg(test)]
#[test]
#[ignore]
fn real_word_and_pdf_files() {
    let dir = std::path::PathBuf::from(std::env::var("APARTEE_TEST_DOCS").unwrap());
    for f in ["sec.docx", "sec.pdf"] {
        let md = to_markdown(f, &std::fs::read(dir.join(f)).unwrap()).unwrap();
        eprintln!("==== {f}\n{md}\n");
        assert!(md.contains("Frankfurt") && md.contains("ISO 27001"), "{f}");
    }
}
