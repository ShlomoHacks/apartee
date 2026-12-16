//! Speech recognition with NVIDIA Nemotron 3.5 ASR Streaming (transcribe.cpp,
//! Metal on Apple Silicon). Audio is fed continuously; words appear about
//! 0.35 s after they are spoken. `LineCutter` turns the word stream into lines
//! that are whole sentences (what the copilot answers and battlecards match),
//! with a live draft of the line in progress.

use std::path::Path;

use anyhow::{anyhow, Result};
use transcribe_cpp::{
    Model, ParakeetStreamOptions, RunOptions, Session, Stream, StreamExtension, StreamOptions, TimestampKind,
};

/// Lookahead in 80 ms encoder frames, from the model's menu {0, 3, 6, 13}:
/// 6 = 0.56 s chunks. NVIDIA's English figures: 8.27% (0.32 s), 7.99% (0.56 s),
/// 7.91% (1.12 s); on a real hour-long sales call: 13.0%, 12.6%, 12.3%. Finished
/// lines do not wait for it (a pause flushes the stream); only drafts do (~0.35 s).
const LOOKAHEAD_FRAMES: i32 = 6;

/// The model wants a region ("en-US"); the app stores plain codes ("en").
pub fn locale(language: &str) -> String {
    match language {
        "en" => "en-US".into(),
        "fr" => "fr-FR".into(),
        "es" => "es-ES".into(),
        other if other.contains('-') => other.into(),
        other => format!("{other}-{}", other.to_uppercase()),
    }
}

/// Load the model and warm it up, so the first call is not slowed down by GPU
/// shader compilation. A model serves one live stream at a time, so each side
/// of the call (Me, Client) has its own copy.
pub fn load(model_path: &Path) -> Result<Model> {
    let model = Model::load(model_path).map_err(|e| anyhow!("load speech model: {e}"))?;
    if !model.capabilities().map(|c| c.supports_streaming).unwrap_or(false) {
        return Err(anyhow!("{} cannot transcribe live", model.arch()));
    }
    {
        let mut session = model.session().map_err(|e| anyhow!("speech session: {e}"))?;
        let mut stream = begin(&mut session, "en")?;
        let _ = stream.feed(&vec![0.0f32; 16_000]);
        let _ = stream.finalize();
    }
    Ok(model)
}

/// Start a live transcription stream on `session`.
pub fn begin<'a>(session: &'a mut Session, language: &str) -> Result<Stream<'a>> {
    begin_with(session, language, LOOKAHEAD_FRAMES)
}

/// `begin` with another lookahead (0, 3, 6 or 13 frames), for comparisons.
pub fn begin_with<'a>(session: &'a mut Session, language: &str, lookahead_frames: i32) -> Result<Stream<'a>> {
    let run = RunOptions { language: Some(locale(language)), timestamps: TimestampKind::Token, ..Default::default() };
    let opts = StreamOptions {
        family: Some(StreamExtension::ParakeetStream(ParakeetStreamOptions { att_context_right: Some(lookahead_frames) })),
        ..Default::default()
    };
    session.stream(&run, &opts).map_err(|e| anyhow!("start transcription: {e}"))
}

/// One recognised piece of a word, timed in ms on the speaker's own clock.
#[derive(Debug, Clone, PartialEq)]
pub struct Tok {
    pub text: String,
    pub t0: u64,
    pub t1: u64,
}

/// Every token of the stream so far, shifted by `offset_ms` (when the stream began).
pub fn tokens(stream: &Stream<'_>, offset_ms: u64) -> Vec<Tok> {
    stream
        .snapshot()
        .tokens
        .into_iter()
        .map(|t| Tok { text: t.text, t0: offset_ms + t.t0_ms.max(0) as u64, t1: offset_ms + t.t1_ms.max(0) as u64 })
        .collect()
}

/// No new word for this long, with `QUIET_MS` of quiet audio, is a pause.
pub const PAUSE_MS: u64 = 650;
/// Quiet audio a pause needs too: the model can output a word late.
pub const QUIET_MS: u64 = 400;
/// A line that does not end a sentence closes after this much quiet audio.
pub const LONG_PAUSE_MS: u64 = 1_200;
/// Longer lines are split, at a sentence end when there is one.
pub const MAX_LINE_MS: u64 = 15_000;

/// A line cut from the word stream. `id` is shared by its drafts and the final line.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub id: u64,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub partial: bool,
}

/// Turns a growing token list into lines. Pure logic: tested without a model.
pub struct LineCutter {
    open: Vec<Tok>,
    open_id: Option<u64>,
    /// Tokens of the current stream already taken.
    taken: usize,
    last_draft: String,
    /// End of the most recent word, ms.
    pub last_word_ms: Option<u64>,
    /// The line's last word when the stream was last flushed at a pause
    /// without ending a sentence: no second flush until new words arrive.
    flushed_at: Option<u64>,
    next_id: Box<dyn FnMut() -> u64 + Send>,
}

impl LineCutter {
    pub fn new(next_id: impl FnMut() -> u64 + Send + 'static) -> Self {
        Self {
            open: Vec::new(),
            open_id: None,
            taken: 0,
            last_draft: String::new(),
            last_word_ms: None,
            flushed_at: None,
            next_id: Box::new(next_id),
        }
    }

    /// A new stream started: its token list starts empty.
    pub fn stream_restarted(&mut self) {
        self.taken = 0;
    }

    /// New tokens (the stream's full list) and/or the audio clock moved on.
    /// Returns lines finished by a gap or by length, then a draft of the line
    /// in progress if it changed. A pause is reported by `pause_due`: the caller
    /// flushes the stream first, since the model writes a sentence's final
    /// punctuation only once it knows nothing follows.
    pub fn update(&mut self, all: Option<&[Tok]>, _now_ms: u64) -> Vec<Piece> {
        let mut out = Vec::new();
        if let Some(all) = all {
            if all.len() > self.taken {
                for t in &all[self.taken..] {
                    let word = is_word(t);
                    // Punctuation belongs to the line before; with none open, drop it.
                    if self.open.is_empty() && !word {
                        continue;
                    }
                    // A gap starts a new line, but only at the start of a word (the
                    // rest of a word, "arden" after "g", stays with its beginning),
                    // and a line waiting for the rest of its sentence takes a longer gap.
                    let gap = if self.flushed_at.is_some() { LONG_PAUSE_MS } else { PAUSE_MS };
                    if word && starts_word(t) && self.last_word_end().map(|end| t.t0 >= end + gap).unwrap_or(false) {
                        out.extend(self.close());
                    }
                    if word {
                        self.last_word_ms = Some(t.t1);
                    }
                    self.open.push(t.clone());
                }
            }
            self.taken = all.len();
        }
        while self.span() > MAX_LINE_MS {
            let cut = self.split_point();
            let rest = self.open.split_off(cut);
            out.extend(self.close());
            self.open = rest;
        }
        if !self.open.is_empty() {
            let text = clean(&join(&self.open));
            if !text.is_empty() && text != self.last_draft {
                self.last_draft = text.clone();
                let id = self.id();
                let end_ms = self.last_word_end().unwrap_or(self.open[0].t1);
                out.push(Piece { id, text, start_ms: self.open[0].t0, end_ms, partial: true });
            }
        }
        out
    }

    /// The speaker paused long enough after the line in progress to end it.
    pub fn pause_due(&self, now_ms: u64) -> bool {
        self.last_word_end().map(|end| now_ms >= end + PAUSE_MS).unwrap_or(false)
    }

    /// Start of the line in progress, ms: tells whether a later update kept it open.
    pub fn line_start(&self) -> Option<u64> {
        self.open.first().map(|t| t.t0)
    }

    /// End the line in progress (a pause, the pause button, mic off, end of call).
    pub fn flush(&mut self) -> Option<Piece> {
        self.close()
    }

    /// A pause in the line in progress: flush the stream now, so the model
    /// writes the punctuation it holds back until it knows nothing follows.
    pub fn flush_due(&self, now_ms: u64, quiet_ms: u64) -> bool {
        self.pause_due(now_ms) && quiet_ms >= QUIET_MS && self.last_word_end() != self.flushed_at
    }

    /// The stream was flushed at a pause (`before`: `line_start()` before it).
    /// A finished sentence closes the line; a sentence the speaker only paused
    /// in stays open for the rest of it.
    pub fn after_pause_flush(&mut self, before: Option<u64>, quiet_ms: u64) -> Option<Piece> {
        if self.open.is_empty() || self.line_start() != before {
            return None; // already closed; words after the pause carry on
        }
        if self.ends_sentence() || quiet_ms >= LONG_PAUSE_MS {
            return self.flush();
        }
        self.flushed_at = self.last_word_end();
        None
    }

    /// The silence goes on: a line waiting for the rest of its sentence closes.
    pub fn long_pause(&mut self, quiet_ms: u64) -> Option<Piece> {
        let waiting = !self.open.is_empty() && self.flushed_at.is_some() && self.flushed_at == self.last_word_end();
        if waiting && quiet_ms >= LONG_PAUSE_MS {
            self.flush()
        } else {
            None
        }
    }

    fn ends_sentence(&self) -> bool {
        clean(&join(&self.open)).ends_with(['.', '?', '!'])
    }

    pub fn last_word_end(&self) -> Option<u64> {
        self.open.iter().rev().find(|t| is_word(t)).map(|t| t.t1)
    }

    fn span(&self) -> u64 {
        match (self.open.first(), self.last_word_end()) {
            (Some(a), Some(end)) => end.saturating_sub(a.t0),
            _ => 0,
        }
    }

    fn id(&mut self) -> u64 {
        if self.open_id.is_none() {
            self.open_id = Some((self.next_id)());
        }
        self.open_id.unwrap()
    }

    /// Where to split an over-long line: after the last sentence end, else at
    /// the last word start. Always leaves at least one token on each side.
    fn split_point(&self) -> usize {
        let word_start = |i: usize| self.open[i].text.starts_with(' ');
        let n = self.open.len();
        let sentence = (1..n).rev().find(|&i| {
            word_start(i) && self.open[..i].iter().rev().find(|t| !t.text.trim().is_empty()).map(|t| t.text.trim_end().ends_with(['.', '?', '!'])).unwrap_or(false)
        });
        sentence.or_else(|| (1..n).rev().find(|&i| word_start(i))).unwrap_or(n.saturating_sub(1).max(1))
    }

    fn close(&mut self) -> Option<Piece> {
        if self.open.is_empty() {
            return None;
        }
        let id = self.id();
        let end_ms = self.last_word_end().unwrap_or(self.open[0].t1);
        let toks = std::mem::take(&mut self.open);
        self.open_id = None;
        self.flushed_at = None;
        self.last_draft.clear();
        let text = clean(&join(&toks));
        Some(Piece { id, text, start_ms: toks[0].t0, end_ms, partial: false })
    }
}

/// A token that begins a new word (the model marks word starts with a space).
fn starts_word(t: &Tok) -> bool {
    t.text.starts_with(char::is_whitespace)
}

/// A token that carries letters or digits (not just spacing or punctuation).
fn is_word(t: &Tok) -> bool {
    t.text.chars().any(|c| c.is_alphanumeric())
}

fn join(toks: &[Tok]) -> String {
    toks.iter().map(|t| t.text.as_str()).collect::<String>()
}

const FILLERS: [&str; 11] = ["um", "umm", "uh", "uhh", "uhm", "hmm", "hm", "mm", "mmm", "mhm", "erm"];

/// Tidy spacing and drop hesitations ("um", "uh"), which the model writes out.
pub fn clean(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut dropped_first = false;
    for w in text.split_whitespace() {
        let core: String = w.chars().filter(|c| c.is_alphabetic()).collect::<String>().to_lowercase();
        if FILLERS.contains(&core.as_str()) {
            if words.is_empty() {
                dropped_first = true;
            }
            // Keep a sentence end the filler carried ("… right, um." -> "… right.")
            if let Some(end) = w.chars().last().filter(|c| matches!(c, '.' | '?' | '!')) {
                if let Some(prev) = words.last_mut() {
                    let trimmed = prev.trim_end_matches([',', ';']).to_string();
                    if !trimmed.ends_with(['.', '?', '!']) {
                        *prev = format!("{trimmed}{end}");
                    }
                }
            }
            continue;
        }
        words.push(w.to_string());
    }
    let _ = dropped_first;
    // A line reads as a sentence: it starts with a capital.
    let s = words.join(" ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(text: &str, t0: u64) -> Tok {
        Tok { text: text.into(), t0, t1: t0 + 80 }
    }

    fn cutter() -> LineCutter {
        let mut n = 0;
        LineCutter::new(move || {
            n += 1;
            n
        })
    }

    #[test]
    fn locales() {
        assert_eq!(locale("en"), "en-US");
        assert_eq!(locale("fr"), "fr-FR");
        assert_eq!(locale("es"), "es-ES");
        assert_eq!(locale("en-GB"), "en-GB");
    }

    #[test]
    fn hesitations_are_dropped() {
        assert_eq!(clean("Um, so we  looked at it"), "So we looked at it");
        assert_eq!(clean("that is right, uh."), "That is right.");
        assert_eq!(clean("we uh need the umbrella"), "We need the umbrella");
        assert_eq!(clean("Hmm?"), "");
    }

    #[test]
    fn drafts_then_a_pause_ends_the_line() {
        let mut c = cutter();
        let toks = vec![tok(" H", 0), tok("ello", 80), tok(" there", 200)];
        let out = c.update(Some(&toks[..2]), 300);
        assert_eq!(out, vec![Piece { id: 1, text: "Hello".into(), start_ms: 0, end_ms: 160, partial: true }]);
        assert!(!c.flush_due(280 + PAUSE_MS, QUIET_MS - 1), "the audio is not quiet yet");
        let out = c.update(Some(&toks), 400);
        assert_eq!(out.len(), 1);
        assert!(out[0].partial && out[0].text == "Hello there" && out[0].id == 1);
        // Same text again: no new draft.
        assert!(c.update(Some(&toks), 500).is_empty());
        assert!(!c.pause_due(280 + PAUSE_MS - 1));
        assert!(c.pause_due(280 + PAUSE_MS));
        // The flushed stream adds the late question mark, timed after the pause.
        let flushed = [toks.clone(), vec![tok("?", 1500)]].concat();
        assert!(c.update(Some(&flushed), 1500).iter().all(|p| p.partial));
        // The final line keeps the draft's id, and ends with its last word.
        assert_eq!(c.flush(), Some(Piece { id: 1, text: "Hello there?".into(), start_ms: 0, end_ms: 280, partial: false }));
        assert_eq!(c.line_start(), None);
        // The next line gets a new id.
        c.stream_restarted();
        assert_eq!(c.update(Some(&[tok(" Next", 2000)]), 2100)[0].id, 2);
    }

    #[test]
    fn a_pause_inside_a_sentence_keeps_the_line_open() {
        let mut c = cutter();
        let first = vec![tok(" How", 0), tok(" do", 200), tok(" you", 400)];
        c.update(Some(&first), 500);
        assert!(c.flush_due(480 + PAUSE_MS, QUIET_MS));
        // The flush adds no sentence end: the speaker is mid-question.
        let before = c.line_start();
        assert_eq!(c.after_pause_flush(before, QUIET_MS), None);
        assert!(!c.flush_due(480 + PAUSE_MS + 100, QUIET_MS + 100), "no second flush for the same words");
        // The question goes on in a new stream and ends with "?" at the next pause.
        c.stream_restarted();
        let rest = vec![tok(" store", 1500), tok(" secrets", 1700), tok("?", 1900)];
        c.update(Some(&rest), 2000);
        let before = c.line_start();
        let line = c.after_pause_flush(before, QUIET_MS).unwrap();
        assert_eq!(line.text, "How do you store secrets?");
        assert_eq!((line.id, line.start_ms, line.end_ms), (1, 0, 1780));
    }

    #[test]
    fn an_unfinished_sentence_closes_after_a_long_silence() {
        let mut c = cutter();
        c.update(Some(&[tok(" So", 0), tok(" basically", 200)]), 300);
        let before = c.line_start();
        assert_eq!(c.after_pause_flush(before, QUIET_MS), None);
        assert_eq!(c.long_pause(LONG_PAUSE_MS - 1), None);
        assert_eq!(c.long_pause(LONG_PAUSE_MS).unwrap().text, "So basically");
    }

    #[test]
    fn words_after_a_gap_start_a_new_line() {
        let mut c = cutter();
        let out = c.update(Some(&[tok(" one", 0), tok(" two", 2000)]), 2100);
        assert_eq!(out[0], Piece { id: 1, text: "One".into(), start_ms: 0, end_ms: 80, partial: false });
        assert_eq!(c.line_start(), Some(2000));
    }

    #[test]
    fn a_late_word_piece_stays_with_its_word() {
        let mut c = cutter();
        // "absolute g" ... "arden." with a gap inside the word.
        let toks = [tok(" absolute", 0), tok(" g", 400), tok("arden", 1300), tok(".", 1400)];
        let out = c.update(Some(&toks), 1500);
        assert!(out.iter().all(|p| p.partial), "no line closed inside the word: {out:?}");
        assert_eq!(c.flush().unwrap().text, "Absolute garden.");
    }

    #[test]
    fn restarted_stream_counts_tokens_from_zero() {
        let mut c = cutter();
        c.update(Some(&[tok(" one", 0)]), 100);
        c.flush();
        c.stream_restarted();
        let out = c.update(Some(&[tok(" two", 3000)]), 3100);
        assert_eq!(out[0].text, "Two");
    }

    #[test]
    fn stray_punctuation_never_opens_a_line() {
        let mut c = cutter();
        assert!(c.update(Some(&[tok("?", 0), tok(" ", 10)]), 100).is_empty());
        assert_eq!(c.line_start(), None);
    }

    #[test]
    fn long_lines_split_at_a_sentence_end() {
        let mut c = cutter();
        let mut toks = Vec::new();
        let mut t = 0;
        for i in 0..30 {
            toks.push(tok(if i == 9 { " end." } else { " word" }, t));
            t += 600; // 18 s of speech with no pause
        }
        let out = c.update(Some(&toks), t);
        let finals: Vec<_> = out.iter().filter(|p| !p.partial).collect();
        assert_eq!(finals.len(), 1);
        assert!(finals[0].text.ends_with("end."), "{}", finals[0].text);
        assert_eq!(finals[0].text.split_whitespace().count(), 10);
    }

    #[test]
    fn leading_blank_tokens_are_skipped() {
        let mut c = cutter();
        let out = c.update(Some(&[tok(" ", 0), tok(" Yes", 500)]), 600);
        assert_eq!(out[0].start_ms, 500);
    }
}

/// Word error rate check for call languages (build plan, card 10.5).
///   APARTEE_ASR_MODEL=<model .gguf> APARTEE_WER_DIR=<dir with <name>.wav (16 kHz mono f32) and <name>.txt>
///   cargo test --release --lib asr::wer::call_languages -- --ignored --nocapture
#[cfg(test)]
mod wer {
    use super::*;

    /// Words, lower-case, without punctuation.
    fn words(s: &str) -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
            .map(|w| w.trim_matches(|c| c == '\'' || c == '’').to_string())
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// Edit distance between word lists, over the reference length.
    pub fn wer(reference: &str, heard: &str) -> f64 {
        let (r, h) = (words(reference), words(heard));
        let mut prev: Vec<usize> = (0..=h.len()).collect();
        for i in 1..=r.len() {
            let mut cur = vec![i; h.len() + 1];
            for j in 1..=h.len() {
                cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(r[i - 1] != h[j - 1]));
            }
            prev = cur;
        }
        prev[h.len()] as f64 / r.len().max(1) as f64
    }

    fn read_wav_f32(path: &std::path::Path) -> Vec<f32> {
        let b = std::fs::read(path).unwrap();
        let mut i = 12;
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
            if id == b"data" {
                return b[i + 8..(i + 8 + len).min(b.len())].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
            }
            i += 8 + len + (len & 1);
        }
        panic!("no data chunk in {}", path.display());
    }

    #[test]
    fn wer_maths() {
        assert_eq!(wer("the cat sat", "the cat sat"), 0.0);
        assert!((wer("the cat sat down", "the bat sat") - 0.5).abs() < 1e-9);
    }

    #[test]
    #[ignore]
    fn call_languages() {
        let model = std::env::var("APARTEE_ASR_MODEL").expect("APARTEE_ASR_MODEL");
        let dir = std::path::PathBuf::from(std::env::var("APARTEE_WER_DIR").expect("APARTEE_WER_DIR"));
        transcribe_cpp::init_backends_default().ok();
        let model = load(std::path::Path::new(&model)).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        names.sort();
        for wav in names {
            let name = wav.file_stem().unwrap().to_string_lossy().to_string();
            let lang = name.split('_').next().unwrap().to_string();
            let reference = std::fs::read_to_string(wav.with_extension("txt")).unwrap();
            let audio = read_wav_f32(&wav);
            let mut session = model.session().unwrap();
            let mut stream = begin(&mut session, &lang).unwrap();
            for chunk in audio.chunks(8_000) {
                stream.feed(chunk).unwrap();
            }
            stream.feed(&vec![0.0f32; 16_000]).unwrap();
            let _ = stream.finalize();
            let heard: String = tokens(&stream, 0).iter().map(|t| t.text.as_str()).collect();
            println!("WER {name}: {:.1}%  ({} s)\n  heard: {}", 100.0 * wer(&reference, &heard), audio.len() / 16_000, heard.trim());
        }
    }
}
