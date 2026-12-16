//! "Report a problem" (build plan, card 11.2): the person's message, the app
//! and macOS versions, and, only if they tick it, the end of the app's log,
//! scrubbed here first: anything in quotes (where call text could appear),
//! email addresses, the user's folder name, web addresses' paths and long
//! numbers are removed.

use std::path::{Path, PathBuf};

/// The end of the log: enough to cover a whole call (pilot audit MAC-7; was 300).
const MAX_LINES: usize = 1_500;
const MAX_LINE: usize = 300;
/// In a log folder: earlier versions' lines about the AI's use are cleaned (`clean_old_logs`).
pub const LOGS_CLEANED_MARKER: &str = ".old-lines-removed-v1";

/// macOS's version, like "26.1".
pub fn os_version() -> Option<String> {
    let out = std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// The last lines of the newest log file in `dir`, scrubbed.
pub fn recent_logs(dir: &Path) -> Option<String> {
    let newest = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())?;
    let text = std::fs::read_to_string(newest.path()).ok()?;
    let lines: Vec<String> = text.lines().filter_map(without_ai_use).collect();
    let start = lines.len().saturating_sub(MAX_LINES);
    Some(lines[start..].iter().map(|l| scrub_line(l)).collect::<Vec<_>>().join("\n"))
}

/// A log line without what earlier versions wrote about the AI's use (token counts, what a
/// request cost): those parts are cut, a line that was only about it is dropped (None).
pub fn without_ai_use(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("session cost") {
        return None;
    }
    if !(lower.contains('=') || lower.contains("cost")) {
        return Some(line.to_string());
    }
    let counted = |w: &str| {
        let Some((k, v)) = w.split_once('=') else { return false };
        let v = v.trim_end_matches([',', ')']);
        match k {
            "in" | "out" | "cache_read" | "cache_write" => !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()),
            "cost" => true,
            _ => false,
        }
    };
    let words: Vec<&str> = line.split(' ').collect();
    let mut kept: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        // "cost Some(0.01)" / "cost None", or "in=12", "cost=$0.001".
        let skip = if w == "cost" && words.get(i + 1).is_some_and(|n| n.starts_with("Some(") || *n == "None") {
            2
        } else if counted(w) {
            1
        } else {
            0
        };
        if skip == 0 {
            kept.push(w.to_string());
            i += 1;
            continue;
        }
        if let Some(prev) = kept.last_mut() {
            if prev.ends_with(',') {
                prev.pop();
            }
        }
        i += skip;
    }
    let cut = kept.join(" ");
    let l = cut.to_ascii_lowercase();
    // Anything still naming a cost or a token count goes whole.
    let left = (l.contains("cost") && (l.contains('$') || l.contains("usd"))) || ["_tokens", "cache_read", "cache_write"].iter().any(|k| l.contains(k));
    (!left).then_some(cut)
}

/// Once per log folder: the lines earlier versions wrote about the AI's use are cut out of
/// every `.log` file in `dirs` (`without_ai_use`), each rewritten through a temp file and a
/// rename only when it changes. Run before the log opens its file. The marker is set in
/// each folder once all its files are done. Returns how many files changed.
pub fn clean_old_logs(dirs: &[PathBuf]) -> usize {
    let mut changed = 0;
    for dir in dirs {
        let marker = dir.join(LOGS_CLEANED_MARKER);
        if !dir.is_dir() || marker.exists() {
            continue;
        }
        let mut failed = false;
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|x| x != "log") {
                continue;
            }
            match clean_log(&path) {
                Ok(true) => changed += 1,
                Ok(false) => {}
                Err(_) => failed = true,
            }
        }
        if !failed {
            let _ = std::fs::write(&marker, b"");
        }
    }
    changed
}

fn clean_log(path: &Path) -> std::io::Result<bool> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        // Earlier versions also wrote the prospect's words into the copilot call line: emptied.
        match without_ai_use(body).map(|l| if l.contains("Question(") { scrub_line(&l) } else { l }) {
            Some(kept) => {
                changed |= kept != body;
                out.push_str(&kept);
                if line.ends_with('\n') {
                    out.push('\n');
                }
            }
            None => changed = true,
        }
    }
    if !changed {
        return Ok(false);
    }
    let tmp = path.with_extension("log.tmp");
    std::fs::write(&tmp, out.as_bytes())?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

/// One log line without content: quotes emptied, emails, home folder, URL paths and long numbers removed.
pub fn scrub_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) => {
                let closes = match q {
                    '“' => c == '”',
                    '«' => c == '»',
                    _ => c == q,
                };
                if closes {
                    out.push('…');
                    out.push(c);
                    quote = None;
                }
            }
            None => {
                out.push(c);
                if matches!(c, '"' | '“' | '«') {
                    quote = Some(c);
                }
            }
        }
    }
    if quote.is_some() {
        out.push('…');
    }
    let words: Vec<String> = out
        .split(' ')
        .map(|w| {
            if w.contains('@') && w.contains('.') {
                "[email]".to_string()
            } else if let Some(at) = w.find("https://").or_else(|| w.find("http://")) {
                // Anywhere in the word, "(https://…)" included: keep only the host.
                let rest = w[at..].split_once("://").map(|x| x.1).unwrap_or("");
                let host: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '.' || *c == '-').collect();
                format!("{}https://{host}/…", &w[..at])
            } else if w.chars().filter(|c| c.is_ascii_digit()).count() >= 7 && !w.starts_with('[') {
                "#".to_string()
            } else {
                w.to_string()
            }
        })
        .collect();
    let mut s = words.join(" ");
    if let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().to_string()).filter(|h| h.len() > 1) {
        s = s.replace(&home, "~");
    }
    // Any other user folder.
    while let Some(i) = s.find("/Users/") {
        let rest = &s[i + 7..];
        let end = rest.find('/').unwrap_or(rest.len());
        s = format!("{}~{}", &s[..i], &rest[end..]);
    }
    s.chars().take(MAX_LINE).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_lines_about_the_ai_use_are_cut() {
        let call = r#"[2026-11-12][12:55:23][apartee_lib::copilot][INFO] copilot call 1 (copilot-v7, x, Question("Hi")): stop=Some("end_turn") cancelled=false in=3937 cache_read=0 cache_write=12 out=40 kb_excerpt_chars=0 cost=$0.00123 done=[]"#;
        assert_eq!(
            without_ai_use(call).unwrap(),
            r#"[2026-11-12][12:55:23][apartee_lib::copilot][INFO] copilot call 1 (copilot-v7, x, Question("Hi")): stop=Some("end_turn") cancelled=false kb_excerpt_chars=0 done=[]"#
        );
        let second = "copilot call 3 second pass: card cancelled=false in=10 cache_read=2 cache_write=0 out=5 cost=$?";
        assert_eq!(without_ai_use(second).unwrap(), "copilot call 3 second pass: card cancelled=false");
        assert_eq!(without_ai_use("speaker check (v1): 1 unsure of 9 lines, 0 fixed, in=812 out=4 cost=$0.00009 in 900 ms").unwrap(), "speaker check (v1): 1 unsure of 9 lines, 0 fixed in 900 ms");
        assert_eq!(without_ai_use("recap generated: 9000 chars in, cost Some(0.0042)").unwrap(), "recap generated: 9000 chars in");
        assert_eq!(without_ai_use("copilot session cost: $0.0123 over 4 calls (in=1 cache_read=2 cache_write=3 out=4, 0 without usage)"), None);
        let plain = "copilot time to card: median 900 ms, p90 1200 ms over 3 cards";
        assert_eq!(without_ai_use(plain).unwrap(), plain);
        assert_eq!(without_ai_use("checklist item=3 done").unwrap(), "checklist item=3 done");
    }

    /// The Mac never prices, counts or logs what the AI uses:
    /// no rate, no token count read from a response, no cost in a saved file or a log line.
    #[test]
    fn nothing_on_the_mac_measures_the_ai_use() {
        let sources: &[(&str, &str)] = &[
            ("lib.rs", include_str!("lib.rs")),
            ("store.rs", include_str!("store.rs")),
            ("recap.rs", include_str!("recap.rs")),
            ("profile.rs", include_str!("profile.rs")),
            ("speaker_check.rs", include_str!("speaker_check.rs")),
            ("ask.rs", include_str!("ask.rs")),
            ("copilot/openai.rs", include_str!("copilot/openai.rs")),
            ("copilot/mod.rs", include_str!("copilot/mod.rs")),
            ("copilot/anthropic.rs", include_str!("copilot/anthropic.rs")),
            ("copilot/kb.rs", include_str!("copilot/kb.rs")),
            ("copilot/replay.rs", include_str!("copilot/replay.rs")),
            ("../../src/api.ts", include_str!("../../src/api.ts")),
        ];
        // Split so this test doesn't find itself.
        let banned = [concat!("us", "d"), concat!("PRI", "CE"), concat!("HAI", "KU_"), concat!("input", "_tokens"), concat!("output", "_tokens"), concat!("Cost", "Meter"), concat!("cost", "=$"), concat!("haiku", "_cost"), concat!("copilot-", "cost"), concat!("set_ai", "_cost")];
        // The one-time cleanup of earlier versions' files names the fields it removes.
        let cleanup = [concat!("\"cost", "_usd\""), concat!("\"ai", "_cost\"")];
        let mut found = Vec::new();
        for (name, src) in sources {
            let code = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
            for (i, line) in code.lines().enumerate() {
                if cleanup.iter().any(|c| line.contains(c)) {
                    continue;
                }
                if let Some(b) = banned.iter().find(|b| line.contains(**b)) {
                    found.push(format!("{name}:{}: {b}", i + 1));
                }
            }
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn old_logs_are_cleaned_once() {
        let dir = std::env::temp_dir().join(format!("apartee-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Apartee.log");
        std::fs::write(&log, "a start\ncopilot session cost: $0.01 over 1 calls (in=1 out=2)\ncopilot call 1 (v): stop=None cancelled=false in=5 cache_read=0 cache_write=0 out=1 cost=$0.00001 done=[]\nthe end\n").unwrap();
        std::fs::write(dir.join("Apartee_2026-11-01_10-00-00.log"), "fine\n").unwrap();
        assert_eq!(clean_old_logs(std::slice::from_ref(&dir)), 1);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "a start\ncopilot call 1 (v): stop=None cancelled=false done=[]\nthe end\n");
        assert!(dir.join(LOGS_CLEANED_MARKER).exists());
        // Once: a line written after it is left alone.
        std::fs::write(&log, "x in=1 out=2\n").unwrap();
        assert_eq!(clean_old_logs(std::slice::from_ref(&dir)), 0);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "x in=1 out=2\n");
        // And the support preview never shows such a line.
        assert_eq!(recent_logs(&dir).unwrap().contains("in=1"), false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_is_scrubbed() {
        let l = r#"[2026-11-10][14:06:32][apartee_lib::copilot][INFO] question "Do you support Okta for Acme?" from ana@acme.com at https://acme.zoom.us/j/123456789?pwd=x in /Users/someone/Library/x.md id 12345678901"#;
        let s = scrub_line(l);
        assert!(!s.contains("Okta") && !s.contains("ana@acme.com") && !s.contains("pwd") && !s.contains("someone") && !s.contains("12345678901"), "{s}");
        assert!(s.starts_with("[2026-11-10][14:06:32][apartee_lib::copilot][INFO] question \"…\""), "{s}");
        assert!(s.contains("https://acme.zoom.us/…") && s.contains("[email]") && s.contains("~/Library/x.md"), "{s}");
    }

    #[test]
    fn web_addresses_inside_brackets_lose_their_path() {
        let s = scrub_line("error sending request for url (https://acme.zoom.us/j/123?pwd=secret)");
        assert!(s.contains("(https://acme.zoom.us/…") && !s.contains("pwd") && !s.contains("123"), "{s}");
    }

    #[test]
    fn names_logged_in_quotes_are_removed() {
        let line = format!("voice 2 recognised as {:?}", "Maya Chen");
        assert_eq!(scrub_line(&line), "voice 2 recognised as \"…\"");
    }

    #[test]
    fn french_quotes_and_unclosed_quotes() {
        assert_eq!(scrub_line("dit « bonjour » puis “salut” et \"fin"), "dit «…» puis “…” et \"…");
    }

    #[test]
    fn old_logs_lose_the_prospects_words() {
        let dir = std::env::temp_dir().join(format!("apartee-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Apartee.log");
        std::fs::write(&log, "copilot call 7 (copilot-v13, Included by Acme, Question(\"Do you support SAML with Okta?\")): stop=Some(\"end_turn\") cancelled=false done=[]\nother \"kept\" line\n").unwrap();
        clean_old_logs(std::slice::from_ref(&dir));
        let out = std::fs::read_to_string(&log).unwrap();
        assert!(!out.contains("SAML"), "{out}");
        assert!(out.contains("copilot call 7"), "{out}");
        assert!(out.contains("other \"kept\" line"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
