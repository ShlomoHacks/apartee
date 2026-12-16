//! Export a recap, transcript, follow-up email or prep sheet to a file in
//! Downloads: Markdown as written, or Word (.docx, converted by macOS's
//! `textutil` from simple HTML). PDF goes through the print dialog instead.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// A file name that is safe and not taken yet in `dir`.
fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let clean: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.,()'".contains(c) { c } else { '-' })
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect();
    let stem = if clean.is_empty() { "Apartee".to_string() } else { clean };
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    p
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Inline **bold**.
fn inline(s: &str) -> String {
    let e = esc(s);
    let mut out = String::new();
    let mut bold = false;
    for (i, part) in e.split("**").enumerate() {
        if i > 0 {
            out.push_str(if bold { "</b>" } else { "<b>" });
            bold = !bold;
        }
        out.push_str(part);
    }
    if bold {
        out.push_str("</b>");
    }
    out
}

/// The small Markdown the app writes (headings, bullets, paragraphs) as HTML.
pub fn to_html(title: &str, md: &str) -> String {
    let mut body = String::new();
    let mut in_list = false;
    let mut para: Vec<String> = Vec::new();
    let flush_para = |para: &mut Vec<String>, body: &mut String| {
        if !para.is_empty() {
            body.push_str(&format!("<p>{}</p>\n", para.iter().map(|l| inline(l)).collect::<Vec<_>>().join("<br>")));
            para.clear();
        }
    };
    for line in md.lines() {
        let t = line.trim_end();
        let bullet = t.trim_start().strip_prefix("- ").or_else(|| t.trim_start().strip_prefix("* "));
        if bullet.is_none() && in_list {
            body.push_str("</ul>\n");
            in_list = false;
        }
        if let Some(b) = bullet {
            flush_para(&mut para, &mut body);
            if !in_list {
                body.push_str("<ul>\n");
                in_list = true;
            }
            body.push_str(&format!("<li>{}</li>\n", inline(b)));
        } else if let Some(h) = t.strip_prefix("### ") {
            flush_para(&mut para, &mut body);
            body.push_str(&format!("<h3>{}</h3>\n", inline(h)));
        } else if let Some(h) = t.strip_prefix("## ") {
            flush_para(&mut para, &mut body);
            body.push_str(&format!("<h2>{}</h2>\n", inline(h)));
        } else if let Some(h) = t.strip_prefix("# ") {
            flush_para(&mut para, &mut body);
            body.push_str(&format!("<h1>{}</h1>\n", inline(h)));
        } else if t.trim().is_empty() {
            flush_para(&mut para, &mut body);
        } else {
            para.push(t.to_string());
        }
    }
    flush_para(&mut para, &mut body);
    if in_list {
        body.push_str("</ul>\n");
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title>\
<style>body{{font-family:-apple-system,Helvetica,Arial,sans-serif;font-size:11pt;line-height:1.45}}h1{{font-size:18pt}}h2{{font-size:13pt;margin-top:14pt}}</style>\
</head><body>\n{body}</body></html>",
        esc(title)
    )
}

/// Write the document to `dir`; returns the file's path.
pub fn export(dir: &Path, file_stem: &str, markdown: &str, format: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    match format {
        "md" => {
            let path = free_path(dir, file_stem, "md");
            std::fs::write(&path, markdown)?;
            Ok(path)
        }
        "docx" => {
            let path = free_path(dir, file_stem, "docx");
            let html = std::env::temp_dir().join(format!("apartee-export-{}.html", crate::store::now_ms()));
            std::fs::write(&html, to_html(file_stem, markdown))?;
            let out = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", "docx", "-inputencoding", "UTF-8", "-output"])
                .arg(&path)
                .arg(&html)
                .output()
                .context("Word export needs macOS's textutil")?;
            let _ = std::fs::remove_file(&html);
            if !out.status.success() {
                bail!("Word export failed: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            Ok(path)
        }
        other => bail!("unknown format {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_simple_html() {
        let h = to_html("T", "# Title\n\nA **bold** line\nnext\n\n## Next steps\n- one\n- two & three\n\nEnd");
        assert!(h.contains("<h1>Title</h1>"));
        assert!(h.contains("<p>A <b>bold</b> line<br>next</p>"));
        assert!(h.contains("<ul>\n<li>one</li>\n<li>two &amp; three</li>\n</ul>"));
        assert!(h.contains("<p>End</p>"));
    }

    #[test]
    fn exports_markdown_and_word_without_overwriting() {
        let dir = std::env::temp_dir().join("apartee-export-test");
        let _ = std::fs::remove_dir_all(&dir);
        let a = export(&dir, "Acme / Demo", "# Hi\n- x", "md").unwrap();
        let b = export(&dir, "Acme / Demo", "# Hi\n- x", "md").unwrap();
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("Acme - Demo"));
        if Path::new("/usr/bin/textutil").exists() {
            let w = export(&dir, "Recap", "# Recap\n\nSummary **here**\n\n## Next steps\n- Send pricing", "docx").unwrap();
            let bytes = std::fs::read(&w).unwrap();
            assert_eq!(&bytes[..2], b"PK", "a .docx is a zip");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
