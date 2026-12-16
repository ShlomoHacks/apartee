//! Projects and recordings, stored as files in the app data folder, encrypted (vault.rs).
//!
//! projects/<project>/project.json
//! projects/<project>/recordings/<recording>/meta.json
//! projects/<project>/recordings/<recording>/transcript.jsonl   (final lines, appended live)
//! projects/<project>/recordings/<recording>/suggestions.jsonl  (finished suggestions)
//!
//! Lines are appended as they arrive, so a crash loses nothing already shown.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::copilot::Suggestion;
use crate::listen::TranscriptLine;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Sortable, unique-enough id: time in ms plus a counter, in base 36.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed) % 1296;
    format!("{}{}", to_base36(now_ms()), format!("{:0>2}", to_base36(n)))
}

fn to_base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

fn valid_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("invalid id");
    }
    Ok(())
}

/// How the call is captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Microphone (Me) and call audio (Client): you are speaking on the call.
    Call,
    /// Call audio only: you are listening (muted, shadowing, watching a demo).
    Listen,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    /// "Don't record calls with this prospect" (build plan, card 1.5): starting a
    /// recording in this project is refused, from the app and the menu bar.
    #[serde(default)]
    pub do_not_record: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingMeta {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub started_at: u64,
    /// None while recording, or if the app stopped unexpectedly.
    pub ended_at: Option<u64>,
    pub mode: Mode,
    pub language: String,
    #[serde(default)]
    pub line_count: u64,
    #[serde(default)]
    pub suggestion_count: u64,
    #[serde(default)]
    pub checklist: crate::checklist::Summary,
    /// The consent reminder: when it was shown, its wording's version, what the rep did (card 1.2).
    #[serde(default)]
    pub consent: Option<crate::consent::Log>,
    /// Time the Mac was asleep during the recording (a lid closed without Stop): not billed
    /// (pilot audit MAC-4).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub away_ms: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The call's billable minutes (pure): its length without the time the Mac slept, rounded up.
#[cfg(test)]
pub fn billable_minutes(m: &RecordingMeta) -> u64 {
    m.ended_at.unwrap_or_else(now_ms).saturating_sub(m.started_at).saturating_sub(m.away_ms).div_ceil(60_000)
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSummary {
    #[serde(flatten)]
    pub project: Project,
    pub has_prospect: bool,
    pub recording_count: usize,
    pub last_recording_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordingDetail {
    pub meta: RecordingMeta,
    pub lines: Vec<TranscriptLine>,
    pub suggestions: Vec<Suggestion>,
    pub checklist: Vec<crate::checklist::ItemState>,
    /// Names given to the voices on the call audio.
    pub speakers: crate::speakers::SpeakerNames,
    /// The after-call recap and follow-up email, once generated.
    pub recap: Option<crate::recap::Recap>,
    /// Moments the salesperson marked during the call.
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

/// The rep's notes about a prospect: one text, a line per note added from the notes window
/// (⌃⇧N during a call), editable on the prospect's page. Encrypted with the prospect on this
/// Mac; never sent anywhere (not to the AI or a problem report).
#[derive(Default, Serialize, Deserialize)]
struct ProspectNotes {
    #[serde(default)]
    text: String,
    #[serde(default)]
    updated_at: u64,
}

/// A prospect's notes are kept to this many characters.
pub const PROSPECT_NOTES_MAX: usize = 200_000;

/// Notes 0.1.40 to 0.1.42 kept with each call: a list, or (0.1.40) one text.
#[derive(Default, Deserialize)]
struct CallNotesFile {
    #[serde(default)]
    entries: Vec<CallNote>,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct CallNote {
    #[serde(default)]
    text: String,
}

fn call_notes_text(path: &Path) -> Vec<String> {
    let f: CallNotesFile = read_json(path).unwrap_or_default();
    let mut out: Vec<String> = f.entries.into_iter().map(|n| n.text.trim().to_string()).collect();
    if out.is_empty() {
        out.push(f.text.trim().to_string());
    }
    out.retain(|t| !t.is_empty());
    out
}

/// A note added at the end of the notes, on its own line (pure).
fn append_note(notes: &str, note: &str) -> String {
    let notes = notes.trim_end();
    if notes.is_empty() {
        note.to_string()
    } else {
        format!("{notes}\n{note}")
    }
}

/// A moment marked during a call (shortcut or button), with an optional note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    pub id: u64,
    /// Position in the call, ms since listening started.
    pub at_ms: u64,
    #[serde(default)]
    pub note: String,
}

fn update_bookmarks(path: &Path, f: impl FnOnce(&mut Vec<Bookmark>)) -> Result<Vec<Bookmark>> {
    let mut b: Vec<Bookmark> = read_json(path).unwrap_or_default();
    f(&mut b);
    b.sort_by_key(|x| x.at_ms);
    write_json(path, &b)?;
    Ok(b)
}

/// The saved prospects and calls.
pub struct Store {
    root: PathBuf,
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = crate::vault::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

/// Encrypted, via a temp file and rename, so a crash never leaves half a file (vault.rs).
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    crate::vault::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

/// Marks `Store::remove_ai_cost_fields` done.
pub const AI_COST_REMOVED_MARKER: &str = "old-fields-removed-v1";

/// Remove one top-level field from a JSON file, rewriting it (encrypted, temp file and
/// rename) only when the field is there. Ok(false): no such file, or nothing to remove.
fn remove_field(path: &Path, field: &str) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let bytes = crate::vault::read(path).with_context(|| format!("read {}", path.display()))?;
    // A damaged file is left as it is: it holds nothing readable.
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return Ok(false) };
    let Some(o) = v.as_object_mut() else { return Ok(false) };
    if o.remove(field).is_none() {
        return Ok(false);
    }
    write_json(path, &v)?;
    Ok(true)
}

/// Each line encrypted on its own (or plaintext, from before encryption).
fn read_jsonl<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    crate::vault::read_lines(path).into_iter().filter_map(|l| serde_json::from_slice(&l).ok()).collect()
}

/// The saved answer cards. A card saved again later (rated, card 3.1)
/// replaces the earlier copy, in its first place.
fn read_suggestions(path: &Path) -> Vec<Suggestion> {
    let mut by_id: HashMap<u64, Suggestion> = HashMap::new();
    let mut order: Vec<u64> = Vec::new();
    for s in read_jsonl::<Suggestion>(path) {
        if by_id.insert(s.id, s.clone()).is_none() {
            order.push(s.id);
        }
    }
    order.into_iter().filter_map(|id| by_id.remove(&id)).collect()
}

/// The saved transcript. A line saved again later (its speaker corrected)
/// replaces the earlier copy; order is by time in the call.
fn read_transcript(path: &Path) -> Vec<TranscriptLine> {
    let mut by_id: HashMap<u64, TranscriptLine> = HashMap::new();
    let mut order: Vec<u64> = Vec::new();
    for line in read_jsonl::<TranscriptLine>(path) {
        if by_id.insert(line.id, line.clone()).is_none() {
            order.push(line.id);
        }
    }
    let mut lines: Vec<TranscriptLine> = order.into_iter().filter_map(|id| by_id.remove(&id)).collect();
    lines.sort_by_key(|l| l.start_ms);
    lines
}

/// The transcript of a recording in progress, read as it grows (audit C.7): each `refresh`
/// reads only what was written since the last one, instead of the whole file again.
/// Corrected copies of a line replace it, as when the file is loaded.
pub struct TranscriptTail {
    path: PathBuf,
    offset: u64,
    rest: Vec<u8>,
    by_id: HashMap<u64, TranscriptLine>,
}

impl TranscriptTail {
    pub fn refresh(&mut self) -> Vec<TranscriptLine> {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = File::open(&self.path) else { return self.lines() }; // vault: plain read of sealed lines, opened below
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            // Rewritten from the start: read it all again.
            self.offset = 0;
            self.rest.clear();
            self.by_id.clear();
        }
        let mut buf = std::mem::take(&mut self.rest);
        if f.seek(SeekFrom::Start(self.offset)).is_ok() {
            if let Ok(n) = f.read_to_end(&mut buf) {
                self.offset += n as u64;
            }
        }
        // A line still being written stays for next time.
        let complete = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.rest = buf.split_off(complete);
        for raw in buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let Some(raw) = crate::vault::open_line(&self.path, raw) else { continue };
            if let Ok(line) = serde_json::from_slice::<TranscriptLine>(&raw) {
                self.by_id.insert(line.id, line);
            }
        }
        self.lines()
    }

    fn lines(&self) -> Vec<TranscriptLine> {
        let mut lines: Vec<TranscriptLine> = self.by_id.values().cloned().collect();
        lines.sort_by_key(|l| (l.start_ms, l.id));
        lines
    }
}

fn clean_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        bail!("the name is empty");
    }
    Ok(n.chars().take(120).collect())
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// A fingerprint of every saved file (path, size, time changed), read without opening
    /// them: when it's unchanged, results computed from the files are still right (audit A.4).
    pub fn fingerprint(&self) -> u64 {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        fingerprint_dir(&self.root, &mut h, 0);
        h.finish()
    }

    fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    fn project_dir(&self, id: &str) -> Result<PathBuf> {
        valid_id(id)?;
        Ok(self.projects_dir().join(id))
    }

    fn recording_dir(&self, project_id: &str, recording_id: &str) -> Result<PathBuf> {
        valid_id(recording_id)?;
        Ok(self.project_dir(project_id)?.join("recordings").join(recording_id))
    }

    pub fn create_project(&self, name: &str) -> Result<Project> {
        let project = Project { id: new_id(), name: clean_name(name)?, created_at: now_ms(), do_not_record: false };
        let dir = self.project_dir(&project.id)?;
        fs::create_dir_all(dir.join("recordings"))?;
        write_json(&dir.join("project.json"), &project)?;
        Ok(project)
    }

    pub fn rename_project(&self, id: &str, name: &str) -> Result<Project> {
        let path = self.project_dir(id)?.join("project.json");
        let mut p: Project = read_json(&path)?;
        p.name = clean_name(name)?;
        write_json(&path, &p)?;
        Ok(p)
    }

    pub fn set_do_not_record(&self, id: &str, on: bool) -> Result<Project> {
        let path = self.project_dir(id)?.join("project.json");
        let mut p: Project = read_json(&path)?;
        p.do_not_record = on;
        write_json(&path, &p)?;
        Ok(p)
    }

    pub fn delete_project(&self, id: &str) -> Result<()> {
        let dir = self.project_dir(id)?;
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// The prospect's calls, newest first.
    pub fn list_recordings(&self, project_id: &str) -> Result<Vec<RecordingMeta>> {
        self.all_recordings(project_id)
    }

    fn all_recordings(&self, project_id: &str) -> Result<Vec<RecordingMeta>> {
        let dir = self.project_dir(project_id)?.join("recordings");
        let mut out: Vec<RecordingMeta> = fs::read_dir(&dir)
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .filter_map(|e| read_json::<RecordingMeta>(&e.path().join("meta.json")).ok())
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        Ok(out)
    }

    pub fn list_projects(&self) -> Vec<ProjectSummary> {
        let mut out: Vec<ProjectSummary> = fs::read_dir(self.projects_dir())
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .filter_map(|e| read_json::<Project>(&e.path().join("project.json")).ok())
                    .map(|p| {
                        let recs = self.all_recordings(&p.id).unwrap_or_default();
                        ProjectSummary {
                            has_prospect: self.project_dir(&p.id).map(|d| d.join("prospect.md").exists()).unwrap_or(false),
                            recording_count: recs.len(),
                            last_recording_at: recs.first().map(|r| r.started_at),
                            project: p,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Most recently active first.
        out.sort_by_key(|s| std::cmp::Reverse(s.last_recording_at.unwrap_or(s.project.created_at)));
        out
    }

    pub fn get_project(&self, id: &str) -> Result<Project> {
        read_json(&self.project_dir(id)?.join("project.json"))
    }

    /// The project's checklist template (empty if none yet).
    pub fn get_checklist(&self, project_id: &str) -> Vec<crate::checklist::ChecklistItem> {
        self.project_dir(project_id)
            .ok()
            .and_then(|d| read_json(&d.join("checklist.json")).ok())
            .unwrap_or_default()
    }

    pub fn save_checklist(&self, project_id: &str, items: Vec<crate::checklist::ChecklistItem>) -> Result<Vec<crate::checklist::ChecklistItem>> {
        self.get_project(project_id).map_err(|_| anyhow!("project not found"))?;
        let items = crate::checklist::validate(items)?;
        write_json(&self.project_dir(project_id)?.join("checklist.json"), &items)?;
        Ok(items)
    }

    /// The prospect brief of a project (a Markdown file), if any.
    pub fn load_prospect(&self, project_id: &str) -> Option<(crate::settings::FileInfo, String)> {
        crate::settings::load_markdown(&self.project_dir(project_id).ok()?, "prospect")
    }

    pub fn save_prospect(&self, project_id: &str, file_name: &str, content: &str) -> Result<crate::settings::FileInfo> {
        self.get_project(project_id).map_err(|_| anyhow!("project not found"))?;
        crate::settings::save_markdown(&self.project_dir(project_id)?, "prospect", file_name, content)
    }

    pub fn delete_prospect(&self, project_id: &str) -> Result<()> {
        crate::settings::delete_markdown(&self.project_dir(project_id)?, "prospect")
    }

    pub fn get_recording(&self, project_id: &str, recording_id: &str) -> Result<RecordingDetail> {
        let dir = self.recording_dir(project_id, recording_id)?;
        Ok(RecordingDetail {
            meta: read_json(&dir.join("meta.json"))?,
            lines: read_transcript(&dir.join("transcript.jsonl")),
            suggestions: read_suggestions(&dir.join("suggestions.jsonl")),
            checklist: crate::checklist::load_state(&dir.join("checklist.json")),
            speakers: read_json(&dir.join("speakers.json")).unwrap_or_default(),
            recap: read_json(&dir.join("recap.json")).ok(),
            bookmarks: read_json(&dir.join("bookmarks.json")).unwrap_or_default(),
        })
    }

    /// The rep's notes about this prospect. Before the first save, the notes taken with
    /// each of its calls (0.1.40 to 0.1.42), oldest call first, a line each.
    pub fn prospect_notes(&self, project_id: &str) -> Result<String> {
        let path = self.project_dir(project_id)?.join("notes.json");
        if path.exists() {
            return Ok(read_json::<ProspectNotes>(&path)?.text);
        }
        let mut calls = self.all_recordings(project_id)?;
        calls.reverse();
        let mut lines = Vec::new();
        for m in calls {
            lines.extend(call_notes_text(&self.recording_dir(project_id, &m.id)?.join("notes.json")));
        }
        Ok(lines.join("\n"))
    }

    /// Save the rep's notes about this prospect, as written (an empty text is kept as empty).
    pub fn save_prospect_notes(&self, project_id: &str, text: &str) -> Result<()> {
        self.get_project(project_id).map_err(|_| anyhow!("prospect not found"))?;
        let text: String = text.chars().take(PROSPECT_NOTES_MAX).collect();
        write_json(&self.project_dir(project_id)?.join("notes.json"), &ProspectNotes { text, updated_at: now_ms() })
    }

    /// Add one note at the end of the prospect's notes, on its own line; the notes after it.
    pub fn add_prospect_note(&self, project_id: &str, note: &str) -> Result<String> {
        let note = note.trim();
        if note.is_empty() {
            bail!("the note is empty");
        }
        let text = append_note(&self.prospect_notes(project_id)?, note);
        if text.chars().count() > PROSPECT_NOTES_MAX {
            bail!("this prospect's notes are full: shorten them on its page");
        }
        self.save_prospect_notes(project_id, &text)?;
        Ok(text)
    }

    /// Change a bookmark's note (or delete it with `None`).
    pub fn edit_bookmark(&self, project_id: &str, recording_id: &str, id: u64, note: Option<String>) -> Result<Vec<Bookmark>> {
        let path = self.recording_dir(project_id, recording_id)?.join("bookmarks.json");
        update_bookmarks(&path, |b| match note {
            Some(n) => b.iter_mut().filter(|x| x.id == id).for_each(|x| x.note = n.trim().to_string()),
            None => b.retain(|x| x.id != id),
        })
    }

    /// What we know about the prospect, from its calls.
    pub fn profile_path(&self, project_id: &str) -> Result<PathBuf> {
        Ok(self.project_dir(project_id)?.join("profile.json"))
    }

    pub fn load_profile(&self, project_id: &str) -> Option<crate::profile::Profile> {
        read_json(&self.profile_path(project_id).ok()?).ok()
    }

    /// Every recap of the project's calls: (started_at, recording id, title, recap).
    pub fn recaps(&self, project_id: &str) -> Vec<(u64, String, String, crate::recap::Recap)> {
        self.list_recordings(project_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|m| {
                let r = read_json(&self.recap_path(project_id, &m.id).ok()?).ok()?;
                Some((m.started_at, m.id, m.title, r))
            })
            .collect()
    }

    /// Finished calls with something said but no recap yet.
    pub fn recordings_without_recap(&self, project_id: &str) -> Vec<RecordingMeta> {
        self.list_recordings(project_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.ended_at.is_some() && m.line_count >= 3)
            .filter(|m| self.recap_path(project_id, &m.id).map(|p| !p.exists()).unwrap_or(false))
            .collect()
    }

    /// Where a recording's recap is saved.
    pub fn recap_path(&self, project_id: &str, recording_id: &str) -> Result<PathBuf> {
        Ok(self.recording_dir(project_id, recording_id)?.join("recap.json"))
    }

    /// A recording's finished suggestions (empty if none or unreadable).
    pub fn suggestions(&self, project_id: &str, recording_id: &str) -> Vec<Suggestion> {
        self.recording_dir(project_id, recording_id).map(|d| read_suggestions(&d.join("suggestions.jsonl"))).unwrap_or_default()
    }

    /// Save the rep's rating of an answer (card 3.1): a new copy of the card,
    /// which replaces the earlier one when read. Returns the rated card.
    /// `None` takes a rating back (audit F.5).
    pub fn rate_suggestion(&self, project_id: &str, recording_id: &str, id: u64, feedback: Option<crate::copilot::Feedback>) -> Result<Suggestion> {
        let path = self.recording_dir(project_id, recording_id)?.join("suggestions.jsonl");
        let mut s = read_suggestions(&path).into_iter().find(|s| s.id == id).ok_or_else(|| anyhow!("answer not found"))?;
        s.feedback = feedback;
        crate::vault::append_lines(&path, &[serde_json::to_vec(&s)?])?;
        Ok(s)
    }

    /// Keep the check made after the call on one answer card.
    pub fn set_check(&self, project_id: &str, recording_id: &str, id: u64, check: crate::answer_check::Check) -> Result<Suggestion> {
        let path = self.recording_dir(project_id, recording_id)?.join("suggestions.jsonl");
        let mut s = read_suggestions(&path).into_iter().find(|s| s.id == id).ok_or_else(|| anyhow!("answer not found"))?;
        s.checked = Some(check);
        crate::vault::append_lines(&path, &[serde_json::to_vec(&s)?])?;
        Ok(s)
    }

    /// A recording's transcript lines.
    /// Follow a recording's transcript as it's written (see `TranscriptTail`).
    pub fn transcript_tail(&self, project_id: &str, recording_id: &str) -> Option<TranscriptTail> {
        let path = self.recording_dir(project_id, recording_id).ok()?.join("transcript.jsonl");
        Some(TranscriptTail { path, offset: 0, rest: Vec::new(), by_id: HashMap::new() })
    }

    /// The names given to a call's voices (empty when voices weren't separated).
    pub fn speaker_names(&self, project_id: &str, recording_id: &str) -> crate::speakers::SpeakerNames {
        self.recording_dir(project_id, recording_id).ok().and_then(|d| read_json(&d.join("speakers.json")).ok()).unwrap_or_default()
    }

    pub fn transcript(&self, project_id: &str, recording_id: &str) -> Vec<TranscriptLine> {
        self.recording_dir(project_id, recording_id).map(|d| read_transcript(&d.join("transcript.jsonl"))).unwrap_or_default()
    }

    /// Save corrected copies of saved lines (they replace the old ones on load).
    pub fn update_lines(&self, project_id: &str, recording_id: &str, lines: &[TranscriptLine]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let path = self.recording_dir(project_id, recording_id)?.join("transcript.jsonl");
        let out = lines.iter().map(serde_json::to_vec).collect::<Result<Vec<_>, _>>()?;
        crate::vault::append_lines(&path, &out)?;
        Ok(())
    }

    /// Calls the app never finished (it crashed, was force-quit, the Mac lost power): their
    /// transcript is saved line by line, but nothing after the call ran (pilot audit MAC-9).
    /// `except`: the recording under way now.
    pub fn interrupted(&self, except: Option<&str>) -> Vec<RecordingMeta> {
        self.list_projects()
            .into_iter()
            .flat_map(|p| self.all_recordings(&p.project.id).unwrap_or_default())
            .filter(|m| m.ended_at.is_none() && Some(m.id.as_str()) != except)
            .collect()
    }

    /// Finish an interrupted call: it ends where its last line ends (a minute after the start
    /// when nothing was said), with its lines counted.
    pub fn close_interrupted(&self, project_id: &str, recording_id: &str) -> Result<RecordingMeta> {
        let path = self.recording_dir(project_id, recording_id)?.join("meta.json");
        let mut m: RecordingMeta = read_json(&path)?;
        if m.ended_at.is_some() {
            return Ok(m);
        }
        let lines = self.transcript(project_id, recording_id);
        m.line_count = m.line_count.max(lines.len() as u64);
        m.ended_at = Some(m.started_at + lines.iter().map(|l| l.end_ms).max().unwrap_or(60_000));
        write_json(&path, &m)?;
        Ok(m)
    }

    pub fn rename_recording(&self, project_id: &str, recording_id: &str, title: &str) -> Result<RecordingMeta> {
        let path = self.recording_dir(project_id, recording_id)?.join("meta.json");
        let mut m: RecordingMeta = read_json(&path)?;
        m.title = clean_name(title)?;
        write_json(&path, &m)?;
        Ok(m)
    }

    /// The voiceprints saved with a recording (recordings since voiceprints exist).
    /// Delete the prospects' voiceprints that earlier versions saved with each call,
    /// keeping your team's. Runs once (a marker file remembers it). Returns how many
    /// calls' files changed.
    pub fn delete_prospect_voiceprints(&self) -> usize {
        let marker = self.root.join("prospect-voiceprints-deleted");
        if marker.exists() {
            return 0;
        }
        let mut changed = 0;
        for project in fs::read_dir(self.projects_dir()).into_iter().flatten().flatten() {
            for rec in fs::read_dir(project.path().join("recordings")).into_iter().flatten().flatten() {
                let path = rec.path().join("voiceprints.json");
                let Ok(prints) = read_json::<HashMap<u8, Vec<f32>>>(&path) else { continue };
                let names: crate::speakers::SpeakerNames = read_json(&rec.path().join("speakers.json")).unwrap_or_default();
                let team = crate::speakers::team_prints(&prints, &names);
                if team.len() == prints.len() {
                    continue;
                }
                let done = if team.is_empty() { fs::remove_file(&path).map_err(anyhow::Error::from) } else { write_json(&path, &team) };
                match done {
                    Ok(()) => changed += 1,
                    // Not marked done: tried again at the next launch.
                    Err(e) => {
                        log::warn!("prospect voiceprints not deleted in {}: {e:#}", rec.path().display());
                        return changed;
                    }
                }
            }
        }
        let _ = fs::write(&marker, b""); // vault: plain (an empty marker)
        changed
    }

    /// Remove what earlier versions saved about the AI's use with each call (the fields named
    /// below, in a call's `meta.json` and `recap.json` and in a prospect's `profile.json`).
    /// Runs once (a marker file remembers it, set only when every file could be rewritten);
    /// a file is rewritten only when it has the field. Returns how many files changed.
    pub fn remove_ai_cost_fields(&self) -> usize {
        let marker = self.root.join(AI_COST_REMOVED_MARKER);
        if marker.exists() {
            return 0;
        }
        let (mut changed, mut failed) = (0, 0);
        for project in fs::read_dir(self.projects_dir()).into_iter().flatten().flatten() {
            let mut files = vec![(project.path().join("profile.json"), "cost_usd")];
            for rec in fs::read_dir(project.path().join("recordings")).into_iter().flatten().flatten() {
                files.push((rec.path().join("meta.json"), "ai_cost"));
                files.push((rec.path().join("recap.json"), "cost_usd"));
            }
            for (path, field) in files {
                match remove_field(&path, field) {
                    Ok(true) => changed += 1,
                    Ok(false) => {}
                    Err(e) => {
                        log::warn!("old field not removed from {}: {e:#}", path.display());
                        failed += 1;
                    }
                }
            }
        }
        // Not marked done when a file couldn't be read or written (no data key yet): tried
        // again at the next launch.
        if failed == 0 {
            let _ = fs::write(&marker, b""); // vault: plain (an empty marker)
        }
        changed
    }

    pub fn voiceprints(&self, project_id: &str, recording_id: &str) -> HashMap<u8, Vec<f32>> {
        self.recording_dir(project_id, recording_id).ok().and_then(|d| read_json(&d.join("voiceprints.json")).ok()).unwrap_or_default()
    }

    /// Name a voice in a saved recording (or clear it with an empty name and no side).
    pub fn set_speaker(&self, project_id: &str, recording_id: &str, voice: u8, info: crate::speakers::SpeakerInfo) -> Result<crate::speakers::SpeakerNames> {
        let path = self.recording_dir(project_id, recording_id)?.join("speakers.json");
        let mut names: crate::speakers::SpeakerNames = read_json(&path).unwrap_or_default();
        let _ = set_name(&mut names, voice, info);
        write_json(&path, &names)?;
        Ok(names)
    }

    pub fn delete_recording(&self, project_id: &str, recording_id: &str) -> Result<()> {
        let dir = self.recording_dir(project_id, recording_id)?;
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// Start a new recording in a project; returns a writer for its lines.
    pub fn start_recording(&self, project_id: &str, mode: Mode, language: &str, title: Option<&str>) -> Result<RecordingWriter> {
        self.get_project(project_id).map_err(|_| anyhow!("project not found"))?;
        let started_at = now_ms();
        let meta = RecordingMeta {
            id: new_id(),
            project_id: project_id.to_string(),
            title: title.map(clean_name).transpose()?.unwrap_or_else(|| "Recording".into()),
            started_at,
            ended_at: None,
            mode,
            language: language.to_string(),
            line_count: 0,
            suggestion_count: 0,
            checklist: Default::default(),
            consent: None,
            away_ms: 0,
        };
        let dir = self.recording_dir(project_id, &meta.id)?;
        fs::create_dir_all(&dir)?;
        write_json(&dir.join("meta.json"), &meta)?;
        // vault: plain open; every line is sealed by `append` before it's written.
        let open = |name: &str| -> Result<(PathBuf, File)> { Ok((dir.join(name), OpenOptions::new().create(true).append(true).open(dir.join(name))?)) }; // vault: plain
        Ok(RecordingWriter {
            transcript: Mutex::new(open("transcript.jsonl")?),
            suggestions: Mutex::new(open("suggestions.jsonl")?),
            meta: Mutex::new(meta),
            dir,
        })
    }
}

/// Set or clear one voice's name (trimmed, short).
/// Returns the voices merged because they now share a name (from, to).
pub fn set_name(names: &mut crate::speakers::SpeakerNames, voice: u8, mut info: crate::speakers::SpeakerInfo) -> Vec<(u8, u8)> {
    info.name = info.name.trim().chars().take(60).collect();
    // A side set on a merged voice belongs to the person: apply it to the main voice.
    let main = crate::speakers::canonical(voice, names);
    if main != voice {
        if let Some(m) = names.get_mut(&main) {
            m.side = info.side;
        }
    }
    // Renaming a person renames all of their voices (so they stay one person).
    let merged: Vec<u8> = names.iter().filter(|(_, i)| i.same_as == Some(voice)).map(|(v, _)| *v).collect();
    for v in merged {
        if let Some(i) = names.get_mut(&v) {
            i.name = info.name.clone();
        }
    }
    if info.name.is_empty() && info.side.is_none() {
        names.remove(&voice);
    } else {
        names.insert(voice, info);
    }
    // Sides follow the main voice for everyone merged into it.
    let merges = crate::speakers::link_same_names(names);
    merges
}

/// Appends a live recording's lines and suggestions to disk.
pub struct RecordingWriter {
    dir: PathBuf,
    meta: Mutex<RecordingMeta>,
    transcript: Mutex<(PathBuf, File)>,
    suggestions: Mutex<(PathBuf, File)>,
}

/// One line, encrypted on its own (vault.rs), appended to the open file.
fn append<T: Serialize>(file: &Mutex<(PathBuf, File)>, value: &T) -> Result<()> {
    let json = serde_json::to_vec(value)?;
    let mut f = file.lock().map_err(|_| anyhow!("lock"))?;
    let line = crate::vault::seal_line(&f.0, &json)?;
    f.1.write_all(&line)?;
    Ok(())
}

impl RecordingWriter {
    /// Save the names given to voices during the call.
    pub fn save_speakers(&self, names: &crate::speakers::SpeakerNames) {
        if let Err(e) = write_json(&self.dir.join("speakers.json"), names) {
            log::error!("saving speaker names failed: {e:#}");
        }
    }

    /// Mark this moment of the call.
    pub fn add_bookmark(&self, at_ms: u64) -> Result<Bookmark> {
        let mark = Bookmark { id: now_ms(), at_ms, note: String::new() };
        update_bookmarks(&self.dir.join("bookmarks.json"), |b| b.push(mark.clone()))?;
        Ok(mark)
    }

    /// Save each voice's voiceprint (to check names given after the call).
    pub fn save_voiceprints(&self, prints: &HashMap<u8, Vec<f32>>) {
        if prints.is_empty() {
            return;
        }
        if let Err(e) = write_json(&self.dir.join("voiceprints.json"), prints) {
            log::error!("saving voiceprints failed: {e:#}");
        }
    }

    /// Where this recording's checklist state is saved.
    pub fn checklist_path(&self) -> PathBuf {
        self.dir.join("checklist.json")
    }

    pub fn meta(&self) -> RecordingMeta {
        self.meta.lock().unwrap().clone()
    }

    /// Final transcript lines only (drafts are not saved).
    pub fn add_line(&self, line: &TranscriptLine) {
        if line.partial {
            return;
        }
        match append(&self.transcript, line) {
            Ok(()) => self.meta.lock().unwrap().line_count += 1,
            Err(e) => log::error!("saving transcript line failed: {e:#}"),
        }
    }

    /// Save a corrected copy of a line already saved (it replaces the old one on load).
    pub fn update_line(&self, line: &TranscriptLine) {
        if let Err(e) = append(&self.transcript, line) {
            log::error!("saving a corrected transcript line failed: {e:#}");
        }
    }

    /// Finished suggestions only.
    pub fn add_suggestion(&self, s: &Suggestion) {
        if !s.done {
            return;
        }
        match append(&self.suggestions, s) {
            Ok(()) => self.meta.lock().unwrap().suggestion_count += 1,
            Err(e) => log::error!("saving suggestion failed: {e:#}"),
        }
    }

    /// The consent reminder was shown: saved at once, so the log survives a crash.
    pub fn set_consent(&self, log: crate::consent::Log) {
        let mut m = self.meta.lock().unwrap();
        m.consent = Some(log);
        if let Err(e) = write_json(&self.dir.join("meta.json"), &*m) {
            log::error!("saving the consent log failed: {e:#}");
        }
    }

    /// What the rep did with the reminder (the first action counts, except that a copy is kept over "done").
    pub fn consent_action(&self, action: &str) {
        let mut m = self.meta.lock().unwrap();
        let Some(c) = m.consent.as_mut() else { return };
        if c.action.is_none() || (action == "copied" && c.action.as_deref() != Some("copied")) {
            c.action = Some(action.to_string());
            c.acted_at = Some(now_ms());
        }
        if let Err(e) = write_json(&self.dir.join("meta.json"), &*m) {
            log::error!("saving the consent log failed: {e:#}");
        }
    }

    /// The Mac slept during the recording: that time isn't billed.
    pub fn add_away(&self, ms: u64) {
        let mut m = self.meta.lock().unwrap();
        m.away_ms += ms;
        let _ = write_json(&self.dir.join("meta.json"), &*m);
    }

    pub fn finish(&self, checklist: Option<crate::checklist::Summary>) -> Result<RecordingMeta> {
        let mut m = self.meta.lock().unwrap();
        m.ended_at = Some(now_ms());
        if let Some(c) = checklist {
            m.checklist = c;
        }
        write_json(&self.dir.join("meta.json"), &*m)?;
        Ok(m.clone())
    }
}

/// Hash every file's path, size and time changed under `dir` (a few levels deep).
pub fn fingerprint_dir(dir: &Path, h: &mut impl std::hash::Hasher, depth: u8) {
    use std::hash::Hash;
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Ok(meta) = e.metadata() else { continue };
        e.file_name().hash(h);
        if meta.is_dir() {
            if depth < 6 {
                fingerprint_dir(&e.path(), h, depth + 1);
            }
        } else {
            meta.len().hash(h);
            meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).hash(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_asleep_is_not_billed() {
        let mut m: RecordingMeta = serde_json::from_str(r#"{"id":"r","project_id":"p","title":"t","started_at":0,"ended_at":3600000,"mode":"call","language":"en"}"#).unwrap();
        assert_eq!(billable_minutes(&m), 60);
        m.away_ms = 50 * 60_000;
        assert_eq!(billable_minutes(&m), 10);
        m.away_ms = 2 * 3_600_000;
        assert_eq!(billable_minutes(&m), 0);
    }

    #[test]
    fn the_tail_reads_only_new_lines_and_applies_corrections() {
        let dir = std::env::temp_dir().join(format!("apartee-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("transcript.jsonl");
        let line = |id: u64, start: u64, text: &str| {
            let l = serde_json::json!({ "id": id, "speaker": "client", "text": text, "start_ms": start, "end_ms": start + 500, "latency_ms": 0, "partial": false });
            format!("{l}\n")
        };
        std::fs::write(&path, line(1, 0, "hello") + &line(2, 1000, "half")[..10]).unwrap();
        let mut tail = TranscriptTail { path: path.clone(), offset: 0, rest: Vec::new(), by_id: HashMap::new() };
        assert_eq!(tail.refresh().len(), 1, "a line still being written waits");
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(line(2, 1000, "half")[10..].as_bytes()).unwrap();
        f.write_all(line(1, 0, "hello, corrected").as_bytes()).unwrap();
        let lines = tail.refresh();
        assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["hello, corrected", "half"]);
        let texts = |l: &[crate::listen::TranscriptLine]| l.iter().map(|l| (l.id, l.text.clone())).collect::<Vec<_>>();
        assert_eq!(texts(&lines), texts(&read_transcript(&path)));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::audio::Speaker;

    fn store(name: &str) -> Store {
        let root = std::env::temp_dir().join(format!("apartee-store-{name}"));
        let _ = fs::remove_dir_all(&root);
        Store::new(root)
    }

    #[test]
    fn prospect_voiceprints_saved_with_calls_are_deleted_once() {
        use crate::speakers::{Side, SpeakerInfo};
        let s = store("voiceprints-purge");
        let rec = |id: &str| s.projects_dir().join("p1").join("recordings").join(id);
        let info = |side: Option<Side>, same_as: Option<u8>| SpeakerInfo { name: "x".into(), side, same_as, ..Default::default() };
        // r1: voice 0 is the team, 1 a prospect, 2 merged into the team voice.
        fs::create_dir_all(rec("r1")).unwrap();
        write_json(&rec("r1").join("voiceprints.json"), &HashMap::from([(0u8, vec![1.0f32]), (1, vec![2.0]), (2, vec![3.0])])).unwrap();
        write_json(&rec("r1").join("speakers.json"), &HashMap::from([(0u8, info(Some(Side::Team), None)), (1, info(Some(Side::Client), None)), (2, info(None, Some(0)))])).unwrap();
        // r2: prospects only, so the file goes.
        fs::create_dir_all(rec("r2")).unwrap();
        write_json(&rec("r2").join("voiceprints.json"), &HashMap::from([(0u8, vec![1.0f32])])).unwrap();
        assert_eq!(s.delete_prospect_voiceprints(), 2);
        let kept: HashMap<u8, Vec<f32>> = read_json(&rec("r1").join("voiceprints.json")).unwrap();
        assert_eq!(kept.keys().copied().collect::<std::collections::BTreeSet<_>>(), [0u8, 2].into());
        assert!(!rec("r2").join("voiceprints.json").exists());
        // Done once: a later call's file is left alone by this pass.
        write_json(&rec("r2").join("voiceprints.json"), &HashMap::from([(0u8, vec![1.0f32])])).unwrap();
        assert_eq!(s.delete_prospect_voiceprints(), 0);
        let _ = fs::remove_dir_all(&s.root);
    }

    #[test]
    fn old_ai_use_fields_are_removed_once_and_the_files_still_load() {
        let s = store("old-fields");
        let project = s.projects_dir().join("p1");
        let rec = project.join("recordings").join("r1");
        fs::create_dir_all(&rec).unwrap();
        // As earlier versions saved them: the meta plain (from before encryption), the others through the vault.
        let meta = r#"{"id":"r1","project_id":"p1","title":"Demo","started_at":1,"ended_at":2,"mode":"call","language":"en",
            "ai_cost":{"calls":3,"input_tokens":900,"cache_read_tokens":0,"cache_write_tokens":0,"output_tokens":40,"usd":0.0123,"calls_without_usage":0}}"#;
        fs::write(rec.join("meta.json"), meta).unwrap();
        let recap = serde_json::json!({ "generated_at": 5, "summary": "Acme wants SSO.", "needs": [], "next_steps": [], "risks": [], "follow_ups": [], "email_subject": "s", "email": "e", "model": "m", "cost_usd": 0.004 });
        write_json(&rec.join("recap.json"), &recap).unwrap();
        let profile = serde_json::json!({ "updated_at": 5, "overview": "Acme", "stakeholders": [], "tools": [], "pains": [], "needs": [], "decision": [],
            "competitors": [], "risks": [], "next_steps": [], "follow_ups": [], "history": [], "calls": 1, "cost_usd": 0.01 });
        write_json(&project.join("profile.json"), &profile).unwrap();
        // The old fields still load (serde ignores them) before the cleanup.
        assert!(read_json::<RecordingMeta>(&rec.join("meta.json")).is_ok());

        assert_eq!(s.remove_ai_cost_fields(), 3);
        for path in [rec.join("meta.json"), rec.join("recap.json"), project.join("profile.json")] {
            let text = String::from_utf8(crate::vault::read(&path).unwrap()).unwrap();
            assert!(!text.contains("cost") && !text.contains("usd") && !text.contains("tokens"), "{}: {text}", path.display());
        }
        let m: RecordingMeta = read_json(&rec.join("meta.json")).unwrap();
        assert_eq!((m.title.as_str(), m.ended_at), ("Demo", Some(2)));
        let r: crate::recap::Recap = read_json(&rec.join("recap.json")).unwrap();
        assert_eq!(r.summary, "Acme wants SSO.");
        let p: crate::profile::Profile = read_json(&project.join("profile.json")).unwrap();
        assert_eq!((p.overview.as_str(), p.calls), ("Acme", 1));
        assert!(s.root.join(AI_COST_REMOVED_MARKER).exists());

        // Once: the marker stops a second pass.
        write_json(&rec.join("recap.json"), &recap).unwrap();
        assert_eq!(s.remove_ai_cost_fields(), 0);
        let _ = fs::remove_dir_all(&s.root);
    }

    #[test]
    fn a_rating_replaces_the_saved_card_in_place() {
        let s = store("rate");
        let p = s.create_project("Acme").unwrap();
        let w = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        let card = |id: u64| Suggestion {
            id,
            question: format!("q{id}"),
            say: None,
            sensitive: false,
            bullets: vec!["a".into()],
            source: None,
            source_verified: false,
            not_in_kb: false,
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
        };
        w.add_suggestion(&card(1));
        w.add_suggestion(&card(2));
        let rec = w.meta().id;
        let fb = crate::copilot::Feedback { rating: "down".into(), reason: Some("too_long".into()), at: 1 };
        s.rate_suggestion(&p.id, &rec, 1, Some(fb.clone())).unwrap();
        let all = s.suggestions(&p.id, &rec);
        assert_eq!(all.iter().map(|x| x.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(all[0].feedback.as_ref(), Some(&fb));
        assert!(s.rate_suggestion(&p.id, &rec, 9, Some(fb)).is_err());
        // Taken back (audit F.5).
        s.rate_suggestion(&p.id, &rec, 1, None).unwrap();
        assert_eq!(s.suggestions(&p.id, &rec)[0].feedback, None);
    }

    #[test]
    fn do_not_record_is_saved_and_old_projects_default_to_off() {
        let s = store("do-not-record");
        let p = s.create_project("Acme").unwrap();
        assert!(!p.do_not_record);
        assert!(s.set_do_not_record(&p.id, true).unwrap().do_not_record);
        assert!(s.get_project(&p.id).unwrap().do_not_record);
        // A project.json written before the setting existed.
        let old: Project = serde_json::from_str(r#"{"id":"x","name":"Old","created_at":1}"#).unwrap();
        assert!(!old.do_not_record);
    }

    #[test]
    fn the_fingerprint_changes_when_a_recording_changes() {
        let s = store("fingerprint");
        let p = s.create_project("Acme").unwrap();
        let before = s.fingerprint();
        assert_eq!(before, s.fingerprint(), "stable when nothing changed");
        let w = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        let started = s.fingerprint();
        assert_ne!(before, started);
        w.finish(None).unwrap();
        assert_ne!(started, s.fingerprint(), "finishing rewrites meta.json");
    }

    #[test]
    fn consent_log_is_saved_at_once_and_a_copy_wins_over_done() {
        let s = store("consent-log");
        let p = s.create_project("Acme").unwrap();
        let w = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        w.set_consent(crate::consent::Log { shown_at: 5, version: "apartee-1".into(), action: None, acted_at: None });
        w.consent_action("copied");
        w.consent_action("done");
        // Written before the recording ends (a crash keeps it).
        let saved: RecordingMeta = read_json(&w.dir.join("meta.json")).unwrap();
        let c = saved.consent.unwrap();
        assert_eq!((c.version.as_str(), c.action.as_deref()), ("apartee-1", Some("copied")));
    }

    fn line(id: u64, partial: bool) -> TranscriptLine {
        TranscriptLine { id, speaker: Speaker::Client, text: format!("line {id}"), start_ms: id * 1000, end_ms: id * 1000 + 900, latency_ms: 0, partial, voice: None, voice_pending: false, voice_update: false, voice_fixed: false, voice_shares: Vec::new() }
    }

    #[test]
    fn a_corrected_line_replaces_the_saved_one() {
        let s = store("corrected");
        let p = s.create_project("Acme").unwrap();
        let r = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        r.add_line(&TranscriptLine { voice: Some(1), ..line(1, false) });
        r.add_line(&line(2, false));
        r.update_line(&TranscriptLine { voice: Some(2), voice_fixed: true, ..line(1, false) });
        let m = r.finish(None).unwrap();
        assert_eq!(m.line_count, 2, "a correction is not a new line");
        let lines = s.get_recording(&p.id, &m.id).unwrap().lines;
        assert_eq!(lines.iter().map(|l| l.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!((lines[0].voice, lines[0].voice_fixed), (Some(2), true));
    }

    #[test]
    fn project_with_two_recordings_round_trips() {
        let s = store("roundtrip");
        let p = s.create_project("  Acme Bank ").unwrap();
        assert_eq!(p.name, "Acme Bank");

        let r1 = s.start_recording(&p.id, Mode::Call, "en", Some("Discovery")).unwrap();
        r1.add_line(&line(1, false));
        r1.add_line(&line(2, true)); // drafts are not saved
        r1.add_line(&line(3, false));
        let m1 = r1.finish(None).unwrap();
        assert_eq!(m1.line_count, 2);
        assert!(m1.ended_at.is_some());

        std::thread::sleep(std::time::Duration::from_millis(3));
        let r2 = s.start_recording(&p.id, Mode::Listen, "fr", None).unwrap();
        r2.finish(None).unwrap();

        let recs = s.list_recordings(&p.id).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].mode, Mode::Listen, "newest first");
        let detail = s.get_recording(&p.id, &m1.id).unwrap();
        assert_eq!(detail.lines.len(), 2);
        assert_eq!(detail.meta.title, "Discovery");

        let projects = s.list_projects();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].recording_count, 2);

        assert!(s.get_checklist(&p.id).is_empty());
        let saved = s.save_checklist(&p.id, crate::checklist::starter()).unwrap();
        assert_eq!(s.get_checklist(&p.id), saved);

        assert!(s.load_prospect(&p.id).is_none());
        let info = s.save_prospect(&p.id, "acmebank.md", "# Acme Bank\n## Attendees\nJane, CTO\n").unwrap();
        assert_eq!(info.headings, vec!["Acme Bank", "Attendees"]);
        assert!(s.list_projects()[0].has_prospect);
        assert!(s.load_prospect(&p.id).unwrap().1.contains("Jane"));
        s.delete_prospect(&p.id).unwrap();
        assert!(s.load_prospect(&p.id).is_none());

        s.rename_project(&p.id, "BofA").unwrap();
        s.delete_recording(&p.id, &m1.id).unwrap();
        assert_eq!(s.list_recordings(&p.id).unwrap().len(), 1);
        s.delete_project(&p.id).unwrap();
        assert!(s.list_projects().is_empty());
    }

    #[test]
    fn rejects_path_tricks_and_empty_names() {
        let s = store("reject");
        assert!(s.get_project("../../etc").is_err());
        assert!(s.create_project("   ").is_err());
        assert!(s.start_recording("missing", Mode::Call, "en", None).is_err());
    }

    #[test]
    fn recordings_saved_before_encryption_read_alongside_new_lines() {
        let s = store("mixed-formats");
        let p = s.create_project("Acme").unwrap();
        let w = s.start_recording(&p.id, Mode::Call, "en", Some("Discovery")).unwrap();
        let m = w.finish(None).unwrap();
        let dir = s.recording_dir(&p.id, &m.id).unwrap();
        // As an earlier version wrote them: plaintext JSON and JSONL.
        fs::write(dir.join("meta.json"), serde_json::to_vec(&m).unwrap()).unwrap();
        let plain = |l: &TranscriptLine| format!("{}\n", serde_json::to_string(l).unwrap());
        fs::write(dir.join("transcript.jsonl"), plain(&line(1, false)) + &plain(&line(2, false))).unwrap();
        fs::write(dir.join("speakers.json"), b"{}").unwrap();
        // New writes are encrypted: a correction appended, the title changed.
        s.update_lines(&p.id, &m.id, &[TranscriptLine { text: "corrected".into(), ..line(2, false) }]).unwrap();
        s.rename_recording(&p.id, &m.id, "Discovery call").unwrap();
        assert!(fs::read(dir.join("meta.json")).unwrap().starts_with(crate::vault::MAGIC));
        let raw = fs::read_to_string(dir.join("transcript.jsonl")).unwrap();
        assert_eq!(raw.lines().filter(|l| l.starts_with("APTENC1:")).count(), 1);
        let d = s.get_recording(&p.id, &m.id).unwrap();
        assert_eq!(d.meta.title, "Discovery call");
        assert_eq!(d.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["line 1", "corrected"]);
        // The live tail reads both kinds too.
        let mut tail = s.transcript_tail(&p.id, &m.id).unwrap();
        assert_eq!(tail.refresh().iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["line 1", "corrected"]);
    }

    #[test]
    fn a_live_recording_is_encrypted_line_by_line() {
        let s = store("live-encrypted");
        let p = s.create_project("Acme").unwrap();
        let w = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        w.add_line(&TranscriptLine { text: "our budget is 40k".into(), ..line(1, false) });
        let id = w.meta().id;
        let dir = s.recording_dir(&p.id, &id).unwrap();
        let mut tail = s.transcript_tail(&p.id, &id).unwrap();
        assert_eq!(tail.refresh().len(), 1);
        w.add_line(&line(2, false));
        assert_eq!(tail.refresh().len(), 2, "the tail reads only what's new, decrypted");
        w.finish(None).unwrap();
        for f in ["transcript.jsonl", "meta.json", "project.json"] {
            let path = if f == "project.json" { dir.parent().unwrap().parent().unwrap().join(f) } else { dir.join(f) };
            assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains("budget") , "{f}");
        }
        assert!(!String::from_utf8_lossy(&fs::read(dir.join("meta.json")).unwrap()).contains("Recording"));
        assert_eq!(s.transcript(&p.id, &id)[0].text, "our budget is 40k");
    }

    /// The cost of encryption on a one-hour call (~1,500 lines): run with
    /// `cargo test --lib encryption_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn encryption_cost() {
        use std::time::Instant;
        const N: u64 = 1500;
        let text = "So the main thing for us is that the rollout has to be done before the end of the quarter, and security has to sign off on SSO first.";
        let mk = |i: u64| TranscriptLine { text: text.into(), voice: Some(1), ..line(i, false) };
        // Plaintext, as before: a JSON line appended to the open file.
        let s = store("cost");
        let p = s.create_project("Acme").unwrap();
        let path = s.root.join("plain.jsonl");
        let mut f = OpenOptions::new().create(true).append(true).open(&path).unwrap();
        let t = Instant::now();
        for i in 0..N {
            let mut l = serde_json::to_vec(&mk(i)).unwrap();
            l.push(b'\n');
            f.write_all(&l).unwrap();
        }
        let plain_append = t.elapsed();
        let t = Instant::now();
        let plain_lines = read_transcript(&path);
        let plain_load = t.elapsed();
        // Encrypted: the recording writer.
        let w = s.start_recording(&p.id, Mode::Call, "en", None).unwrap();
        let t = Instant::now();
        for i in 0..N {
            w.add_line(&mk(i));
        }
        let enc_append = t.elapsed();
        let id = w.finish(None).unwrap().id;
        let t = Instant::now();
        let enc_lines = s.transcript(&p.id, &id);
        let enc_load = t.elapsed();
        assert_eq!((plain_lines.len(), enc_lines.len()), (N as usize, N as usize));
        let size = |p: &Path| fs::metadata(p).unwrap().len();
        let enc_path = s.recording_dir(&p.id, &id).unwrap().join("transcript.jsonl");
        println!(
            "{N} lines: append {:.1} µs/line plain, {:.1} µs/line encrypted; load {:.1} ms plain, {:.1} ms encrypted; file {} KB plain, {} KB encrypted",
            plain_append.as_secs_f64() * 1e6 / N as f64,
            enc_append.as_secs_f64() * 1e6 / N as f64,
            plain_load.as_secs_f64() * 1e3,
            enc_load.as_secs_f64() * 1e3,
            size(&path) / 1024,
            size(&enc_path) / 1024,
        );
    }

    #[test]
    fn ids_are_unique_and_sortable() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    #[test]
    fn a_note_goes_on_its_own_line_and_notes_kept_with_calls_are_read_as_lines() {
        assert_eq!(append_note("", "Budget 40k"), "Budget 40k");
        assert_eq!(append_note("Budget 40k\n\n", "CFO hesitant"), "Budget 40k\nCFO hesitant");
        let dir = std::env::temp_dir().join(format!("apartee-notes-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, list) = (dir.join("a.json"), dir.join("b.json"));
        // 0.1.40: one text; 0.1.41 and 0.1.42: a list.
        write_json(&old, &serde_json::json!({ "text": " Budget 40k ", "updated_at": 5 })).unwrap();
        write_json(&list, &serde_json::json!({ "entries": [{ "id": 1, "at_ms": 0, "text": "CFO hesitant" }, { "id": 2, "at_ms": 9, "text": " " }] })).unwrap();
        assert_eq!(call_notes_text(&old), ["Budget 40k"]);
        assert_eq!(call_notes_text(&list), ["CFO hesitant"]);
        assert!(call_notes_text(&dir.join("none.json")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
