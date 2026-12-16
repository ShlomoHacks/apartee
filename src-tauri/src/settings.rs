//! The AI the app uses (a local server or the person's own key, the keys in the macOS
//! Keychain), and Markdown knowledge files saved in the app data folder (the company
//! file, prospect briefs).

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

const KEYCHAIN_SERVICE: &str = "com.apartee.app";
/// Where keys were saved before the rename to Apartee.
const LEGACY_KEYCHAIN_SERVICE: &str = "com.sepower.app";

/// The keys kept in the Keychain. `OpenRouter` is an entry older builds wrote: never read,
/// "Delete all data" removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Anthropic,
    Compatible,
    OpenRouter,
}

impl ProviderKind {
    fn keychain_account(self) -> &'static str {
        match self {
            ProviderKind::Anthropic => "anthropic-api-key",
            ProviderKind::Compatible => "openai-compatible-api-key",
            ProviderKind::OpenRouter => "openrouter-api-key",
        }
    }
    pub const ALL: [ProviderKind; 3] = [ProviderKind::Anthropic, ProviderKind::Compatible, ProviderKind::OpenRouter];
}

/// Which AI answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiKind {
    /// A server on this Mac that speaks the OpenAI API (Ollama, LM Studio, llama.cpp…):
    /// nothing leaves the Mac.
    #[default]
    Local,
    /// Claude, on the person's own Anthropic key.
    Anthropic,
    /// Any service that speaks the OpenAI API (OpenAI, OpenRouter, Groq…), on their key.
    Compatible,
}

pub const DEFAULT_LOCAL_URL: &str = "http://localhost:11434/v1";
pub const DEFAULT_COMPATIBLE_URL: &str = "https://api.openai.com/v1";

/// The AI choices that aren't secret, in `ai.json` (keys live in the Keychain).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiPrefs {
    pub kind: AiKind,
    pub local_url: String,
    /// Empty: the first model the local server lists.
    pub local_model: String,
    pub anthropic_model: String,
    pub compatible_url: String,
    pub compatible_model: String,
}

impl Default for AiPrefs {
    fn default() -> Self {
        Self {
            kind: AiKind::Local,
            local_url: DEFAULT_LOCAL_URL.into(),
            local_model: String::new(),
            anthropic_model: crate::copilot::anthropic::MODEL.into(),
            compatible_url: DEFAULT_COMPATIBLE_URL.into(),
            compatible_model: String::new(),
        }
    }
}

impl AiPrefs {
    /// Trimmed, with an address that has its scheme and no trailing slash.
    pub fn cleaned(mut self) -> Self {
        let url = |u: &str, default: &str| {
            let u = u.trim().trim_end_matches('/');
            if u.is_empty() {
                default.to_string()
            } else if u.starts_with("http://") || u.starts_with("https://") {
                u.to_string()
            } else {
                format!("http://{u}")
            }
        };
        self.local_url = url(&self.local_url, DEFAULT_LOCAL_URL);
        self.compatible_url = url(&self.compatible_url, DEFAULT_COMPATIBLE_URL);
        self.local_model = self.local_model.trim().into();
        self.compatible_model = self.compatible_model.trim().into();
        self.anthropic_model = match self.anthropic_model.trim() {
            "" => crate::copilot::anthropic::MODEL.into(),
            m => m.into(),
        };
        self
    }
}

pub fn load_ai_prefs(dir: &Path) -> AiPrefs {
    std::fs::read(dir.join("ai.json")) // vault: plain (an address and model names, never a key)
        .ok()
        .and_then(|b| serde_json::from_slice::<AiPrefs>(&b).ok())
        .unwrap_or_default()
        .cleaned()
}

pub fn save_ai_prefs(dir: &Path, prefs: &AiPrefs) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("ai.json"), serde_json::to_vec_pretty(&prefs.clone().cleaned())?)?; // vault: plain (no key)
    Ok(())
}

/// Keys, read from the Keychain once each and then kept in memory.
static KEYS: std::sync::Mutex<Vec<(ProviderKind, Option<String>)>> = std::sync::Mutex::new(Vec::new());

pub fn load_api_key(kind: ProviderKind) -> Option<String> {
    let mut cached = KEYS.lock().unwrap();
    if let Some((_, k)) = cached.iter().find(|(c, _)| *c == kind) {
        return k.clone();
    }
    let k = entry(kind).ok().and_then(|e| e.get_password().ok()).filter(|k| !k.trim().is_empty());
    cached.push((kind, k.clone()));
    k
}

fn remember_key(kind: ProviderKind, key: Option<String>) {
    let mut cached = KEYS.lock().unwrap();
    cached.retain(|(c, _)| *c != kind);
    cached.push((kind, key));
}

pub fn save_api_key(kind: ProviderKind, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        bail!("the key is empty");
    }
    entry(kind)?.set_password(key).map_err(|e| anyhow!("keychain: {e}"))?;
    remember_key(kind, Some(key.to_string()));
    Ok(())
}

/// Above this the prompt gets slow and expensive (Haiku 5.5 bills prompts
/// over 100K tokens at a higher rate; keep room for the transcript).
pub const COMPANY_TOKEN_WARNING: u64 = 80_000;
const COMPANY_MAX_BYTES: usize = 2_000_000;

fn entry(kind: ProviderKind) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, kind.keychain_account()).map_err(|e| anyhow!("keychain: {e}"))
}

pub fn delete_api_key(kind: ProviderKind) -> Result<()> {
    remember_key(kind, None);
    // The copy under the old SePower entry too.
    if let Ok(old) = keyring::Entry::new(LEGACY_KEYCHAIN_SERVICE, kind.keychain_account()) {
        let _ = old.delete_credential();
    }
    match entry(kind)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("keychain: {e}")),
    }
}

/// A Markdown knowledge file: the company file (global) or a prospect brief (per project).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileInfo {
    pub file_name: String,
    pub size_bytes: u64,
    /// Rough estimate; the warning threshold leaves a wide margin.
    pub est_tokens: u64,
    pub sections: usize,
    /// Section headings, for display.
    #[serde(default)]
    pub headings: Vec<String>,
    pub too_large: bool,
}

/// Rough token estimate for Markdown (about 3 characters per token).
pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(3)
}

fn info_for(file_name: &str, content: &str) -> FileInfo {
    let est = estimate_tokens(content);
    let headings = crate::copilot::prompt::headings(content);
    FileInfo {
        file_name: file_name.to_string(),
        size_bytes: content.len() as u64,
        est_tokens: est,
        sections: headings.len(),
        headings,
        too_large: est > COMPANY_TOKEN_WARNING,
    }
}

/// Save `<dir>/<base>.md` plus its metadata.
pub fn save_markdown(dir: &Path, base: &str, file_name: &str, content: &str) -> Result<FileInfo> {
    let lower = file_name.to_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".markdown") {
        bail!("choose a Markdown file (.md)");
    }
    save_markdown_any(dir, base, file_name, content)
}

/// Like `save_markdown`, for Markdown converted from another file type
/// (the file name keeps its own extension, e.g. "security.pdf").
pub fn save_markdown_any(dir: &Path, base: &str, file_name: &str, content: &str) -> Result<FileInfo> {
    if content.trim().is_empty() {
        bail!("the file is empty");
    }
    if content.len() > COMPANY_MAX_BYTES {
        bail!("the file is over 2 MB; split it or trim it");
    }
    std::fs::create_dir_all(dir)?;
    crate::vault::write(&dir.join(format!("{base}.md")), content)?;
    let info = info_for(file_name, content);
    crate::vault::write(&dir.join(format!("{base}.json")), serde_json::to_vec_pretty(&info)?)?;
    Ok(info)
}

pub fn load_markdown(dir: &Path, base: &str) -> Option<(FileInfo, String)> {
    let content = crate::vault::read_to_string(&dir.join(format!("{base}.md"))).ok()?;
    let name = crate::vault::read(&dir.join(format!("{base}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<FileInfo>(&b).ok())
        .map(|m| m.file_name)
        .unwrap_or_else(|| format!("{base}.md"));
    Some((info_for(&name, &content), content))
}

pub fn delete_markdown(dir: &Path, base: &str) -> Result<()> {
    for p in [dir.join(format!("{base}.md")), dir.join(format!("{base}.json"))] {
        if p.exists() {
            std::fs::remove_file(p)?;
        }
    }
    Ok(())
}

/// The old single company file (still read, to migrate it into knowledge files).
#[cfg(test)]
pub fn save_company(dir: &Path, file_name: &str, content: &str) -> Result<FileInfo> {
    save_markdown(dir, "company", file_name, content)
}

pub fn load_company(dir: &Path) -> Option<(FileInfo, String)> {
    load_markdown(dir, "company")
}

pub fn delete_company(dir: &Path) -> Result<()> {
    delete_markdown(dir, "company")
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apartee-settings-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn saves_and_loads_company_file() {
        let dir = temp("roundtrip");
        let md = "# Acme\n## Pricing\n$30 per user\n## Security\nSOC 2\n";
        let info = save_company(&dir, "acme.md", md).unwrap();
        assert_eq!(info.sections, 3);
        assert!(!info.too_large);
        let (loaded, content) = load_company(&dir).unwrap();
        assert_eq!(loaded.file_name, "acme.md");
        assert_eq!(content, md);
        delete_company(&dir).unwrap();
        assert!(load_company(&dir).is_none());
    }

    #[test]
    fn rejects_wrong_files() {
        let dir = temp("reject");
        assert!(save_company(&dir, "notes.txt", "# x").is_err());
        assert!(save_company(&dir, "empty.md", "   \n").is_err());
    }

    #[test]
    fn flags_files_too_large_for_the_prompt() {
        let big = "a".repeat((COMPANY_TOKEN_WARNING as usize + 10) * 3);
        assert!(info_for("big.md", &big).too_large);
    }
}
