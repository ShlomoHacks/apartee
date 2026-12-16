import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";

export type Speaker = "me" | "client";
/** An app update (updates.rs, card 12.2). "waiting_for_call": downloaded, installs when the recording ends. */
export type UpdateStatus =
  | { state: "idle" | "checking" | "up_to_date" }
  | { state: "available"; version: string; notes: string }
  | { state: "downloading"; version: string; done: number; total: number | null }
  | { state: "waiting_for_call" | "installing"; version: string }
  | { state: "failed"; error: string };

/** Call languages: the same three as the interface. */
export type Language = "en" | "fr" | "es";

/** Call languages offered, with their names in their own language. */
export const CALL_LANGUAGES: { value: Language; label: string }[] = [
  { value: "en", label: "English" },
  { value: "fr", label: "Français" },
  { value: "es", label: "Español" },
];

/**
 * The saved call language for new calls. One the app no longer offers (German, Italian,
 * Portuguese) is English from now on, and saved as such.
 */
export function savedCallLanguage(): Language {
  const saved = prefs.get("language");
  if (saved === null) return "en";
  if (CALL_LANGUAGES.some((l) => l.value === saved)) return saved as Language;
  prefs.set("language", "en");
  return "en";
}
export type Mode = "call" | "listen";

export type ItemKind = "step" | "question";

/** What kind of device: its icon (src-tauri/src/audio/devices.rs). */
export type AudioDeviceKind = "airpods" | "headphones" | "bluetooth" | "built_in" | "phone" | "usb" | "display" | "virtual" | "other";

export interface AudioDevice {
  uid: string;
  name: string;
  kind: AudioDeviceKind;
  is_default: boolean;
}

export interface AudioDevices {
  inputs: AudioDevice[];
  outputs: AudioDevice[];
  /** The output is headphones: no echo, the rep's lines show at once. */
  headphones: boolean;
}

export interface NameWarning {
  /** "voice": another voice in this call has that name; "known": the voice saved under that name. */
  kind: "voice" | "known";
  other_voice: number | null;
}

export interface TeamVoice {
  name: string;
  updated_at: number;
}

export interface ChecklistItem {
  id: string;
  text: string;
  kind: ItemKind;
  required: boolean;
  /** "What counts as an answer" (build plan, card 4.3), optional. */
  answer?: string | null;
}

export interface ItemState extends ChecklistItem {
  done: boolean;
  by: "ai" | "manual" | null;
  at_ms: number | null;
  /** Started but not fully covered (card 4.3). */
  partly?: boolean;
}

export interface ChecklistSummary {
  total: number;
  done: number;
  required_missed: number;
}

export interface AudioHealth {
  speaker: Speaker;
  has_signal: boolean;
  silent_ms: number;
  device: string | null;
  /** Loudness since the last report, 0 to 1 (card 4.1). */
  level?: number;
  /** The Mac fell behind on this side recently and audio was skipped. */
  busy?: boolean;
}

export interface CopilotWindowPrefs {
  /** Card 4.5: visible in screen shares and recordings (off: hidden). */
  in_shares: boolean;
  /** The notes window closes once a note is saved with Return. */
  notes_close: boolean;
  /** Card 4.7: hide the copilot while Apartee's window is in front. */
  hide_behind_main: boolean;
  /** Card 4.6: "this" display, or the display with the "meeting". */
  show_on: "this" | "meeting";
  /** List 9: a floating panel, or docked in the notch. */
  placement: "floating" | "notch";
  /** The notch's size (a band's on a screen without one), in points. */
  notch: { has_notch: boolean; width: number; height: number };
}

/** Why a recording needs attention (cards 4.1, 4.2). */
export type AttentionReason = "no_call_audio" | "mic_silent";

/** Encryption at rest (vault.rs): files that couldn't be decrypted since launch. */
export interface VaultStatus {
  key_error: string | null;
  unreadable: number;
}

export interface RecordingMeta {
  id: string;
  project_id: string;
  title: string;
  started_at: number;
  ended_at: number | null;
  mode: Mode;
  /** The language it was recorded in, kept as is (older calls may be in one no longer offered). */
  language: string;
  line_count: number;
  suggestion_count: number;
  checklist: ChecklistSummary;
  /** The consent reminder: when it was shown, its wording's version, what the rep did (build plan, card 1.2). */
  consent?: ConsentLog | null;
}

export interface CallHours {
  used_minutes: number;
  hours: number;
  /** Used / included (1 = all used). */
  share: number;
  resets_at: string;
}

export interface ConsentLog {
  shown_at: number;
  version: string;
  /** "done", "copied" (the chat notice), "auto" (closed by the first answer), or null. */
  action: "done" | "copied" | "auto" | null;
  acted_at: number | null;
}

/** The reminder shown at the top of the copilot as a recording starts (card 1.1). */
export interface ConsentCard {
  line: string;
  notice: string;
  version: string;
  /** Answers wait until the rep presses Done or Copy notice. */
  required: boolean;
}

export type ConsentMode = "every_call" | "external_only" | "off";
/** Settings → Calls → Consent reminder (card 1.4). */
export interface ConsentSetting {
  mode: ConsentMode;
}

export interface Status {
  models_installed: boolean;
  missing_bytes: number;
  downloading: boolean;
  asr_ready: boolean;
  listening: boolean;
  copilot_active: boolean;
  recording: RecordingMeta | null;
  paused: boolean;
  mic_on: boolean;
  separating_speakers: boolean;
  /** A 1-on-1 call: voices aren't separated (they can be: separateSpeakersNow). */
  one_on_one: boolean;
}

export interface Project {
  id: string;
  name: string;
  created_at: number;
  /** "Don't record calls with this prospect" (card 1.5). */
  do_not_record?: boolean;
}

export interface ProjectSummary extends Project {
  has_prospect: boolean;
  recording_count: number;
  last_recording_at: number | null;
}

/** A Markdown knowledge file: the company file, or a project's prospect brief. */
export interface FileInfo {
  file_name: string;
  size_bytes: number;
  est_tokens: number;
  sections: number;
  headings: string[];
  too_large: boolean;
}

export interface KnowledgeFile extends FileInfo {
  id: string;
  added_at: number;
  /** Docs site it was imported from (null = added by hand). */
  source: string | null;
}

/** A docs site imported into knowledge. */
export interface DocSource {
  url: string;
  title: string;
  imported_at: number;
  pages: number;
  skipped_api_pages: number;
  files: number;
}

export interface Draft {
  answer: string;
  sources: [string, string][];
  site: string;
}

export interface KnowledgeSummary {
  files: KnowledgeFile[];
  sources: DocSource[];
  learned: number;
  est_tokens: number;
}

/** An answer written after a call, for a question the copilot couldn't answer. */
export interface LearnedAnswer {
  id: string;
  question: string;
  answer: string;
  created_at: number;
  project_id: string | null;
  recording_id: string | null;
}

export interface ProjectDetail {
  project: Project;
  prospect: FileInfo | null;
  profile: Profile | null;
  calls_without_recap: number;
}

/** What we know about a prospect, built from the recaps of its calls. */
export interface Profile {
  updated_at: number;
  overview: string;
  stakeholders: string[];
  tools: string[];
  pains: string[];
  needs: string[];
  decision: string[];
  competitors: string[];
  risks: string[];
  next_steps: string[];
  follow_ups: string[];
  history: { at: number; recording_id: string; summary: string }[];
  calls: number;
}

export interface RecentRecording extends RecordingMeta {
  project_name: string;
  open_questions: number;
}

export interface WeekStats {
  recordings: number;
  minutes: number;
  questions: number;
  answered: number;
}

export interface Overview {
  recent: RecentRecording[];
  week: WeekStats;
  open_questions: number;
  top_open: QuestionGroup[];
}

export type QuestionStatus = "open" | "answered" | "dismissed";

export interface Asked {
  project_id: string;
  project_name: string;
  recording_id: string;
  recording_title: string;
  at: number;
  question: string;
}

/** A question the copilot couldn't answer, merged across calls. */
export interface QuestionGroup {
  key: string;
  question: string;
  asked: Asked[];
  status: QuestionStatus;
  learned: LearnedAnswer | null;
  /** All questions only: how many times the copilot answered it from the knowledge. */
  answered?: number;
  /** All questions only: the copilot's latest answer from the knowledge, and its source. */
  answer?: string | null;
  source?: string | null;
}

export interface SearchHit {
  project_id: string;
  project_name: string;
  recording_id: string;
  recording_title: string;
  started_at: number;
  kind: "transcript" | "suggestion";
  at_ms: number;
  text: string;
}

/**
 * Whether the copilot will answer on the next call, the same everywhere (audit F.3): an AI
 * ready to use, and something to answer from (files or learned answers).
 */
export function copilotReady(s: Settings | null): boolean {
  if (!s) return false;
  const knows = s.knowledge.files.length > 0 || s.knowledge.learned > 0;
  return s.has_api_key && knows;
}

/** Which AI answers (settings.rs). */
export type AiKind = "local" | "anthropic" | "compatible";
export interface AiPrefs {
  kind: AiKind;
  /** A server on this Mac that speaks the OpenAI API (Ollama, LM Studio…). */
  local_url: string;
  /** Empty: the first model the local server lists. */
  local_model: string;
  anthropic_model: string;
  compatible_url: string;
  compatible_model: string;
}

export interface Settings {
  ai: AiPrefs;
  has_anthropic_key: boolean;
  has_compatible_key: boolean;
  /** The chosen AI is ready to use. */
  has_api_key: boolean;
  /** "On this Mac · llama3.2", "Anthropic · claude-haiku-5-5"…, or empty. */
  provider_label: string;
  knowledge: KnowledgeSummary;
  /** This app's version, for Settings → General. */
  app_version: string;
}

/** Report a problem: the text to paste, and where (the project's GitHub issues). */
export interface SupportReport {
  text: string;
  url: string;
}

export interface Suggestion {
  id: number;
  question: string;
  bullets: string[];
  source: string | null;
  source_verified: boolean;
  not_in_kb: boolean;
  done: boolean;
  latency_ms: number;
  /** Asked for with "help me now". */
  on_demand: boolean;
  /** What the company file does not confirm for the feature discussed. */
  check: string | null;
  /** The rep's 👍 / 👎 (build plan, card 3.1). */
  feedback?: Feedback | null;
  /** Shown only in this window (a quick prompt's local result): not saved, not rated. */
  local?: boolean;
  /** A code block copied from the knowledge, checked word for word (card 3.7). */
  code?: string | null;
  /** The AI wrote a snippet that isn't in the knowledge: it was removed. */
  code_removed?: boolean;
  /** A sentence or point stated a figure that is neither in the knowledge nor on the call: removed. */
  numbers_removed?: boolean;
  /** Cited mode: a sentence or point named no section of the knowledge and was left out. */
  unsourced_removed?: boolean;
  /** When the card first appeared, ms from the start of the recording. */
  shown_ms?: number | null;
  /** The rep knows this one: shown as a one-line chip. */
  quiet?: boolean;
  /** Known before, but the documented answer changed since: shown in full. */
  changed?: boolean;
  /** Worked out but not shown during the call (answers on request). */
  held?: boolean;
  /** The check made after the call: what your knowledge backs of this card. */
  checked?: {
    grade: "backed" | "partly" | "wrong" | "missed";
    /** The card's statements the knowledge doesn't back. */
    not_backed?: string[];
    /** For wrong or missed: what the knowledge says instead, and under which heading. */
    says?: string;
    section?: string;
  };
  /** Built from a saved answer you wrote. */
  approved?: {
    /** The saved answer word for word, when short: shown in place of the AI's wording. */
    text?: string;
    at: number;
  };
  /** What to say now, one or two spoken sentences (shown first in the Spoken style). */
  say?: string | null;
  /** Prices, security, the roadmap or legal terms: a "not confirmed" line always shows. */
  sensitive?: boolean;
}

/** Apartee as an MCP server in Claude Desktop (card 16.2). */
export interface ClaudeStatus {
  /** Claude Desktop is installed on this Mac. */
  installed: boolean;
  /** Apartee is in Claude Desktop's configuration. */
  connected: boolean;
  /** To add it to Claude Code instead. */
  claude_code_command: string;
}

/** A question the rep knows (shown as a chip), or one to offer. */
export interface KnownQuestion {
  id: string;
  question: string;
  /** "I know this" (true), or learned from calls. */
  known: boolean;
  calls: number;
}

/** What appears by itself during a call (what the rep asks for always shows). */
export type CopilotShows = { answers: boolean; battlecards: boolean; exact: boolean };
export type CopilotShowsKey = "answers" | "battlecards" | "exact";

export interface MasteryView {
  /** "Quiet answers for what I know". */
  auto: boolean;
  quiet: KnownQuestion[];
  proposals: KnownQuestion[];
}

/** A transcript line an answer used: a link to that moment (list 5). */
export interface LineRef {
  project_id: string;
  recording_id: string;
  project_name: string;
  recording_title: string;
  started_at: number;
  at_ms: number;
  text: string;
}

/** A dry-run question (src-tauri/src/dryrun.rs): a team answer's question, or a knowledge heading to ask about. */
export type DryQuestion = { text: string; kind: "saved" | "heading" };
export type DryRun = { questions: DryQuestion[]; knowledge: boolean; ai: boolean };

export interface AskAnswer {
  question: string;
  /** Something to say to the client, when the answer is for them. */
  say?: string | null;
  bullets: string[];
  source: string | null;
  source_verified: boolean;
  not_in_kb: boolean;
  check: string | null;
  refs: LineRef[];
  /** The saved answer it is, or came from: shown in its own words. */
  approved?: Suggestion["approved"];
}

/** A calendar event from the Mac's Calendar app (build plan, card 6.3). */
export interface CalendarEvent {
  id: string;
  title: string;
  start_ms: number;
  end_ms: number;
  calendar_id: string;
  attendees: { name: string | null; email: string | null; me: boolean }[];
  link: string | null;
  link_kind: "zoom" | "meet" | "teams" | "webex" | "goto" | "skype" | "ringcentral" | "chime" | "around" | null;
}

/** A meeting on the main screen's "Coming up", with the prospect it's for when known. */
export interface UpcomingCall {
  event: CalendarEvent;
  project_id: string | null;
  project_name: string | null;
  /** From Google Calendar signed in on this Mac, else the Mac's Calendar app. */
  google: boolean;
}

/** A call seen on this Mac (card 6.1). */
export interface DetectedCall {
  app: string;
  kind: string;
  since_ms: number;
  event: CalendarEvent | null;
  /** Someone outside the company is invited (null: no event to tell). */
  external: boolean | null;
  project_id: string | null;
}

export type CalendarAccess = "not_determined" | "granted" | "denied" | "restricted" | "write_only";
export interface CallPrefs {
  when: "ask" | "auto" | "nothing";
  which: "all" | "external";
  calendar: CalendarAccess;
  calendars: { id: string; title: string; account: string }[];
  /** The calendars that count; null: all. */
  chosen: string[] | null;
  /** Google Calendar signed in on this Mac (card 14.1). */
  google: GoogleCalendar;
  /** Prospects created from upcoming meetings with other companies. */
  auto_prospects: boolean;
  /** What the call card's ✕ remembered: apps and meetings never asked about, prospects that always start ([id, name]). */
  ignored_apps?: string[];
  ignored_meetings?: { id: string; title: string }[];
  always_start?: [string, string][];
}

export interface GoogleCalendar {
  /** This build can sign in with Google. */
  available: boolean;
  email: string | null;
  /** Google refused the saved sign-in: connect again. */
  needs_reconnect: boolean;
  synced_at: number | null;
  error: string | null;
}

/** Someone from the prospect on a call (card 6.7). */
export interface AttendeePerson {
  name: string;
  email: string | null;
  role: string | null;
  known: boolean;
  asked: string[];
}
export interface AttendeeBrief {
  company: string;
  people: AttendeePerson[];
  new_count: number;
}

/** The "Start Apartee?" card (card 6.6). */
export interface CallCardView {
  key: string;
  source: "detected" | "calendar";
  app: string | null;
  event: CalendarEvent | null;
  project_id: string | null;
  suggested_name: string | null;
  do_not_record: boolean;
  brief: AttendeeBrief | null;
  /** Why starting failed (audit A.13); the card stays open to try again. */
  error?: string | null;
  /** Folded into the menu bar after a minute untouched. */
  folded?: boolean;
  /** "Which calls" is "All": the ✕ menu offers "Never for internal meetings". */
  asks_internal?: boolean;
}

export type PermissionState = "granted" | "denied" | "not_determined" | "unknown";
export interface Permissions {
  microphone: PermissionState;
  system_audio: PermissionState;
}

/** A coaching nudge during a call (card 8.1). */
export type Nudge =
  | { kind: "talk_ratio"; pct: number }
  | { kind: "monologue"; minutes: number }
  | { kind: "required_open"; minutes_left: number; items: string[] }
  | { kind: "dont_know" }
  | { kind: "next_step"; minutes_left: number };

/** What a menu at the top of the screen asks the main window to do. */
export type MenuAction = {
  action: "settings" | "knowledge" | "questions" | "project" | "prepare" | "new_prospect" | "search" | "welcome" | "project_changed" | "projects_changed";
  id?: string;
  section?: "account" | "copilot" | "privacy";
};

export type QuickLane = "ask_next" | "answer_again" | "concern" | "competitive" | "next_steps" | "how_going";

export type QuickResult =
  | { kind: "help" }
  | { kind: "battlecards"; count: number }
  | { kind: "checklist"; items: string[] }
  | {
      kind: "facts";
      minutes: number;
      me_share: number | null;
      client_questions: number;
      not_in_knowledge: number;
      checklist_done: number;
      checklist_total: number;
      required_left: number;
    }
  | { kind: "answer"; answer: AskAnswer }
  /** Nothing to go on for this lane (`quiet`: the client said nothing lately). */
  | { kind: "nothing"; reason: "quiet" | "not_in_knowledge" };

export type FeedbackReason = "wrong" | "not_in_docs" | "too_long" | "in_docs" | "needed";
export interface Feedback {
  rating: "up" | "down";
  reason: FeedbackReason | null;
  at: number;
}

/** Where an answer came from (card 3.2). */
/** A test of one question against the knowledge (no call). */
export interface Trial {
  /** The card a call would show; null when the copilot would stay silent. */
  card: Suggestion | null;
  /** The sections read for it, file first ("Faq › Is there a free trial?"); empty when all is read. */
  sent: string[];
  /** The knowledge is small enough to be read whole for every question. */
  whole: boolean;
  ms: number;
}

/** A knowledge file as Apartee read it. */
export interface FileText {
  name: string;
  /** The text, up to 60,000 characters. */
  text: string;
  /** Its full length, in characters. */
  chars: number;
  sections: number;
  /** PDF pages that gave no text (pictures of pages), up to the last page that did. */
  empty_pages: number[];
}

export interface SourcePassage {
  file_name: string;
  heading: string;
  text: string;
  /** A docs-site page, with the heading's anchor. */
  url: string | null;
  /** A PDF page. */
  page: number | null;
  /** "Open" can show the docs page or the original file. */
  can_open: boolean;
  /** A saved answer, not a file. */
  saved?: "own";
  /** When the file was last updated on this Mac, or the saved answer written (ms). */
  at?: number;
}

export interface CopilotStatus {
  ok: boolean;
  message: string;
}

export interface TranscriptLine {
  id: number;
  speaker: Speaker;
  text: string;
  start_ms: number;
  end_ms: number;
  latency_ms: number;
  /** Live draft of a sentence still being spoken; replaced later (same id). */
  partial: boolean;
  /** Voice on the call audio (1, 2, 3…) when speakers are separated. */
  voice?: number | null;
  /** Shown before its speaker is known; an update follows. */
  voice_pending?: boolean;
  /** The speaker was changed from what was said (context check), not from the audio. */
  voice_fixed?: boolean;
}

export type Side = "team" | "client";

export interface SpeakerInfo {
  name: string;
  side: Side | null;
  /** Same person as this voice (both were given the same name). */
  same_as?: number | null;
  /** Named automatically from a self-introduction. */
  from_intro?: boolean;
  recognised?: boolean;
}

/** Names given to the voices of a call, by voice number. */
export type SpeakerNames = Record<number, SpeakerInfo>;

/** The voice a voice stands for (voices with the same name are one person). */
export function canonicalVoice(voice: number, names?: SpeakerNames): number {
  let v = voice;
  for (let i = 0; i < 8; i++) {
    const next = names?.[v]?.same_as;
    if (!next || next === v) break;
    v = next;
  }
  return v;
}

export interface RecordingDetail {
  meta: RecordingMeta;
  lines: TranscriptLine[];
  suggestions: Suggestion[];
  checklist: ItemState[];
  speakers: SpeakerNames;
  recap: Recap | null;
  bookmarks: Bookmark[];
}

/** A moment marked during a call. */
export interface Bookmark {
  id: number;
  at_ms: number;
  note: string;
}

export type ShortcutKind = "help" | "bookmark" | "copilot";

export interface FollowUp {
  key: string;
  /** "owed": you promised it or still owe an answer; "next_step": agreed next step. */
  kind: "owed" | "next_step";
  text: string;
  project_id: string;
  project_name: string;
  recording_id: string;
  recording_title: string;
  call_at: number;
  done_at: number | null;
  overdue: boolean;
}

export interface Topic {
  label: string;
  variants: string[];
  calls: number;
  prospects: string[];
  last_at: number;
  answered: number;
  times: number;
  project_id: string;
  recording_id: string;
}

export interface Trends {
  days: number;
  calls: number;
  by_meaning: boolean;
  questions: Topic[];
  concerns: Topic[];
  competitors: Topic[];
}

export interface CallBrief {
  project_name: string;
  calls: number;
  last_call: { recording_id: string; title: string; at: number } | null;
  overview: string;
  stakeholders: string[];
  pains: string[];
  needs: string[];
  decision: string[];
  risks: string[];
  owed: FollowUp[];
  next_steps: FollowUp[];
  open_questions: string[];
  checklist_left: string[];
  competitors: string[];
  battlecards: Battlecard[];
}

/** A battlecard shown because a competitor or objection was said. */
export interface Battlecard {
  title: string;
  body: string;
  file: string;
  matched: string;
  at_ms: number;
}

/** After-call recap and follow-up email. */
/** Personal AI instructions (card 10.2). */
export interface AnswerStyle {
  length: "normal" | "short";
  tone: "plain" | "friendly";
  note: string;
  /** How answers show: the sentence to say first, or the earlier bullet card. */
  view: "spoken" | "bullets";
  /** How the rep talks, learned from their own calls or edited; empty: none. */
  voice: string;
  voice_learned: boolean;
}

/** One coaching nudge's rule (card 8.2). */
export type NudgeKind = "talk_ratio" | "monologue" | "required_open" | "dont_know" | "next_step";
export type NudgeRules = Record<NudgeKind, { on: boolean; threshold: number }>;
export interface NudgeSettings {
  rules: NudgeRules;
  personal: boolean;
}

/** Measured on a call, for the recap's coaching section (card 8.3). */
export interface CallStats {
  talk_ratio: number | null;
  longest_monologue_ms: number | null;
  client_questions: number;
  answered: number;
  checklist_total: number;
  checklist_done: number;
  required_total: number;
  required_done: number;
}

export interface Recap {
  generated_at: number;
  /** Two things to try next time (card 8.3); missing from older recaps. */
  coaching?: string[];
  summary: string;
  needs: string[];
  next_steps: string[];
  risks: string[];
  follow_ups: string[];
  pains: string[];
  stakeholders: string[];
  tools: string[];
  competitors: string[];
  timeline: string[];
  email_subject: string;
  email: string;
  model: string;
  /** For each question the knowledge didn't answer: what the salesperson said on the call (null: not answered). Missing from older recaps. */
  call_answers?: CallAnswer[];
}

export interface CallAnswer {
  question: string;
  answer: string | null;
}

/** One question of the recap's "Answers for the prospect" (closer.rs). */
export interface CloserItem {
  id: string;
  question: string;
  answer: string;
  /** The knowledge section the answer came from; empty otherwise. */
  source: string;
  include: boolean;
  /** Where the draft came from: nothing ("rep"), a saved answer, what was said on the call, a knowledge file. */
  origin: "rep" | "saved" | "call" | "knowledge";
  /** The copilot marked it "not in your knowledge" during the call. */
  open: boolean;
  /** The rep changed the answer's text. */
  edited: boolean;
  /** A draft was asked for and the knowledge doesn't have it. */
  not_in_knowledge: boolean;
  /** What the knowledge doesn't confirm about a drafted answer (never published). */
  check?: string | null;
}
export interface CloserView {
  items: CloserItem[];
  intro: string;
  /** Answers saved for the next calls by the last copy. */
  learned: number;
  /** The text the last copy made, for the clipboard. */
  text?: string;
}
export interface CloserDraft {
  answer: string;
  source: string;
  not_in_knowledge: boolean;
  check: string | null;
}

export interface DownloadProgress {
  downloaded: number;
  total: number;
}

export interface Started {
  recording: RecordingMeta;
  copilot_active: boolean;
  checklist: ItemState[];
}


export type GlossaryTerm = { text: string; heard_as: string[] };
/** `terms`: the user's own. `found`: found by Apartee, some switched off here. */
export type GlossaryView = { terms: GlossaryTerm[]; found: { text: string; off: boolean }[] };

export const api = {
  getStatus: () => invoke<Status>("get_status"),
  downloadModels: () => invoke<void>("download_models"),
  listMicrophones: () => invoke<string[]>("list_microphones"),
  audioDevices: () => invoke<AudioDevices>("audio_devices"),
  /** Switch the Mac's microphone (input) or output; returns the devices after the switch. */
  setAudioDevice: (uid: string, input: boolean) => invoke<AudioDevices>("set_audio_device", { uid, input }),
  startListening: (args: {
    projectId: string;
    mode: Mode;
    mic: string | null;
    language: Language;
    title: string;
    /** This recording's checklist; null = none. */
    checklist: ChecklistItem[] | null;
    /** You and one other person: no speaker separation. Left out: from the calendar invitation. */
    oneOnOne?: boolean | null;
  }) => {
    return invoke<Started>("start_listening", args);
  },
  stopListening: () => invoke<RecordingMeta | null>("stop_listening"),
  /** Whether this Mac separates voices, and whether the meeting on now is 1-on-1 (null: no meeting). */
  oneOnOneDefault: () => invoke<{ available: boolean; calendar: boolean | null }>("one_on_one_default"),
  /** Someone else joined a 1-on-1 call: separate voices from now on. */
  separateSpeakersNow: () => invoke<boolean>("separate_speakers_now"),

  getSettings: () => invoke<Settings>("get_settings"),
  /** Save the AI choice; a key given is saved in the Keychain first. */
  saveAiSettings: (prefs: AiPrefs, key: string | null) => invoke<Settings>("save_ai_settings", { prefs, key }),
  clearAiKey: (kind: AiKind) => invoke<Settings>("clear_ai_key", { kind }),
  /** The models a server offers (a key typed but not saved yet can be given). */
  listAiModels: (prefs: AiPrefs, key: string | null) => invoke<string[]>("list_ai_models", { prefs, key }),
  /** One tiny request with this choice; resolves to its label. */
  testAi: (prefs: AiPrefs, key: string | null) => invoke<string>("test_ai", { prefs, key }),
  addKnowledgeFile: (fileName: string, content: string) => invoke<KnowledgeFile>("add_knowledge_file", { fileName, content }),
  /** A PDF, Word, text or HTML file (base64), converted to Markdown on the Mac. */
  addKnowledgeDocument: (fileName: string, dataBase64: string) => invoke<KnowledgeFile>("add_knowledge_document", { fileName, dataBase64 }),
  removeKnowledgeFile: (id: string) => invoke<void>("remove_knowledge_file", { id }),
  importDocsSite: (url: string) => invoke<DocSource>("import_docs_site", { url }),
  removeDocsSite: (url: string) => invoke<void>("remove_docs_site", { url }),
  /** What the copilot would show on a call if a prospect asked this, and what it read for it. */
  tryQuestion: (question: string, language: string) => invoke<Trial>("try_question", { question, language }),
  /** A knowledge file as Apartee read it. */
  knowledgeFileText: (id: string) => invoke<FileText>("knowledge_file_text", { id }),
  listLearned: () => invoke<LearnedAnswer[]>("list_learned"),
  putLearned: (a: { id?: string; question: string; answer: string; projectId?: string; recordingId?: string }) =>
    invoke<LearnedAnswer>("put_learned", {
      id: a.id ?? null,
      question: a.question,
      answer: a.answer,
      projectId: a.projectId ?? null,
      recordingId: a.recordingId ?? null,
    }),
  deleteLearned: (id: string) => invoke<void>("delete_learned", { id }),
  draftAnswer: (question: string) => invoke<Draft>("draft_answer", { question }),
  getOverview: () => invoke<Overview>("get_overview"),
  generateRecap: (projectId: string, recordingId: string) => invoke<Recap>("generate_recap", { projectId, recordingId }),
  /** The recap's "Answers for the prospect": the call's questions with their drafts, and the published page. */
  closerGet: (projectId: string, recordingId: string) => invoke<CloserView>("closer_get", { projectId, recordingId }),
  closerSave: (projectId: string, recordingId: string, items: CloserItem[], intro: string) => invoke<void>("closer_save", { projectId, recordingId, items, intro }),
  /** A draft from the knowledge only; `not_in_knowledge` when it doesn't have the answer. */
  closerDraft: (projectId: string, recordingId: string, question: string) => invoke<CloserDraft>("closer_draft", { projectId, recordingId, question }),
  /** The ticked answers as one text to paste in an email (`text`); saves the rep's answers for the next calls. */
  closerCopy: (projectId: string, recordingId: string, items: CloserItem[], intro: string) => invoke<CloserView>("closer_copy", { projectId, recordingId, items, intro }),
  buildProfile: (projectId: string, includeMissing: boolean) => invoke<Profile>("build_profile", { projectId, includeMissing }),
  listQuestions: () => invoke<QuestionGroup[]>("list_questions"),
  /** Questions → All: every question prospects asked, answered from the knowledge or not (newest first). */
  allQuestions: () => invoke<QuestionGroup[]>("all_questions"),
  setQuestionDismissed: (key: string, dismissed: boolean) => invoke<void>("set_question_dismissed", { key, dismissed }),
  searchCalls: (query: string) => invoke<SearchHit[]>("search_calls", { query }),
  showCopilot: () => invoke<void>("show_copilot"),
  setCopilotCollapsed: (collapsed: boolean) => invoke<void>("set_copilot_collapsed", { collapsed }),
  copilotCollapsed: () => invoke<boolean>("copilot_collapsed"),
  fitCopilot: (width: number, height: number) => invoke<void>("fit_copilot", { width, height }),
  hideCopilot: () => invoke<void>("hide_copilot"),
  /** Native clipboard: works from the copilot panel, which never takes keyboard focus. */
  copyText: (text: string) => invoke<void>("copy_text", { text }),
  /** 👍 / 👎 on an answer (card 3.1); without ids, a card of the recording in progress. */
  rateAnswer: (suggestionId: number, rating: "up" | "down" | "none", reason: FeedbackReason | null, projectId?: string, recordingId?: string) =>
    invoke<Suggestion>("rate_answer", { suggestionId, rating, reason, projectId: projectId ?? null, recordingId: recordingId ?? null }),
  sourcePassage: (source: string) => invoke<SourcePassage | null>("source_passage", { source }),
  /** Opens the docs page or the original file in the background (the meeting keeps the focus). */
  openSource: (source: string) => invoke<void>("open_source", { source }),

  listProjects: () => invoke<ProjectSummary[]>("list_projects"),
  createProject: (name: string) => invoke<Project>("create_project", { name }),
  renameProject: (id: string, name: string) => invoke<Project>("rename_project", { id, name }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),
  getProject: (id: string) => invoke<ProjectDetail>("get_project", { id }),
  saveProspectFile: (projectId: string, fileName: string, content: string) =>
    invoke<FileInfo>("save_prospect_file", { projectId, fileName, content }),
  removeProspectFile: (projectId: string) => invoke<void>("remove_prospect_file", { projectId }),
  listRecordings: (projectId: string) => invoke<RecordingMeta[]>("list_recordings", { projectId }),
  getRecording: (projectId: string, recordingId: string) =>
    invoke<RecordingDetail>("get_recording", { projectId, recordingId }),
  renameRecording: (projectId: string, recordingId: string, title: string) =>
    invoke<RecordingMeta>("rename_recording", { projectId, recordingId, title }),
  deleteRecording: (projectId: string, recordingId: string) =>
    invoke<void>("delete_recording", { projectId, recordingId }),

  setPaused: (paused: boolean) => invoke<void>("set_paused", { paused }),
  helpNow: () => invoke<void>("help_now"),
  /** "Continue" in "Are you still there?". */
  keepRecording: () => invoke<void>("keep_recording"),
  /** When the open "Are you still there?" stops the recording (ms), or null. */
  inactivityEndsAt: () => invoke<number | null>("inactivity_ends_at"),
  setNowShowing: (topic: string) => invoke<void>("set_now_showing", { topic }),
  joinCall: (mic: string | null) => invoke<void>("join_call", { mic }),
  leaveCall: () => invoke<void>("leave_call"),
  turnOffChecklist: () => invoke<void>("turn_off_checklist"),
  setSpeaker: (voice: number, name: string, side: Side | null) =>
    invoke<SpeakerNames>("set_speaker", { voice, name, side }),
  liveSpeakers: () => invoke<SpeakerNames>("live_speakers"),
  setSavedSpeaker: (projectId: string, recordingId: string, voice: number, name: string, side: Side | null) =>
    invoke<SpeakerNames>("set_saved_speaker", { projectId, recordingId, voice, name, side }),
  attendeeSuggestions: (projectId: string) => invoke<string[]>("attendee_suggestions", { projectId }),
  /** Would naming this voice merge two clearly different people? (live call when ids are null) */
  checkSpeakerName: (projectId: string | null, recordingId: string | null, voice: number, name: string) =>
    invoke<NameWarning | null>("check_speaker_name", { projectId, recordingId, voice, name }),
  teamVoices: () => invoke<TeamVoice[]>("team_voices"),
  deleteTeamVoice: (name: string) => invoke<void>("delete_team_voice", { name }),
  /** Records the default microphone for 12 s. */
  enrolTeamVoice: (name: string) => invoke<void>("enrol_team_voice", { name }),
  enrolTeamVoiceFile: (name: string, fileName: string, dataBase64: string) =>
    invoke<void>("enrol_team_voice_file", { name, fileName, dataBase64 }),
  getChecklist: (projectId: string) => invoke<ChecklistItem[]>("get_checklist", { projectId }),
  saveChecklist: (projectId: string, items: ChecklistItem[]) =>
    invoke<ChecklistItem[]>("save_checklist", { projectId, items }),
  starterChecklist: () => invoke<ChecklistItem[]>("starter_checklist"),
  liveChecklist: () => invoke<ItemState[]>("live_checklist"),
  toggleChecklistItem: (id: string, done: boolean) => invoke<void>("toggle_checklist_item", { id, done }),
  openPrivacySettings: (kind: "microphone" | "audio" | "calendars") => invoke<void>("open_privacy_settings", { kind }),
  deleteAllData: (removeModels: boolean) => invoke<void>("delete_all_data", { removeModels }),
  /**
   * Settings, in its own window (⌘,), on a section when given, pointing at a row: the row's
   * English label, e.g. openSettings("copilot", "Show Apartee in screen shares").
   */
  openSettings: (section?: string, row?: string) => invoke<void>("open_settings", { section: section ?? null, row: row ?? null }),
  /** From the Settings window: the main window restarts the welcome tour, and Settings closes. */
  restartWelcome: () => invoke<void>("restart_welcome"),
  consentCard: () => invoke<ConsentCard | null>("consent_card"),
  /** The company profile drafted from the website (card 7.5). */
  companyProfileDraft: (url: string) => invoke<string>("company_profile_draft", { url }),
  saveCompanyProfile: (markdown: string) => invoke<"saved">("save_company_profile", { markdown }),
  /** The onboarding's voice check: "mic-level" events ({ test, level }: 0 to 1, -1 when it stops). Returns the device and the test's number. */
  micTestStart: (mic: string | null) => invoke<{ device: string; test: number }>("mic_test_start", { mic }),
  micTestStop: () => invoke<void>("mic_test_stop"),
  /** "Report a problem": the text to paste in a GitHub issue (`logs`: the scrubbed lines the person was shown, or null). */
  supportReport: (message: string, logs: string | null) => invoke<SupportReport>("support_report", { message, logs }),
  supportLogsPreview: () => invoke<string | null>("support_logs_preview"),
  /** Card 10.3: a checklist written from the knowledge for a kind of call. */
  draftChecklist: (kind: "demo" | "discovery" | "technical", projectId: string | null) => invoke<ChecklistItem[]>("draft_checklist", { kind, projectId }),
  /** Card 10.4: a ready-made knowledge file to edit. */
  addStarterPack: (pack: "objections" | "email") => invoke<"saved">("add_starter_pack", { pack }),
  /** Card 10.2: how answers are worded. */
  answerStyle: () => invoke<AnswerStyle>("answer_style"),
  setAnswerStyle: (value: AnswerStyle) => invoke<AnswerStyle>("set_answer_style", { value }),
  /** Learn the rep's voice from what they said on recent calls (one AI call). */
  /** "Learn from my calls": the new style, and how many calls the voice came from. */
  learnVoice: () => invoke<{ style: AnswerStyle; calls: number }>("learn_voice"),
  /** Coaching nudges' rules (card 8.2). `kind: null` puts back the team's or Apartee's. */
  nudgeSettings: () => invoke<NudgeSettings>("nudge_settings"),
  setNudgeRule: (kind: NudgeKind | null, on: boolean, threshold: number) => invoke<NudgeSettings>("set_nudge_rule", { kind, on, threshold }),
  callStats: (projectId: string, recordingId: string) => invoke<CallStats>("call_stats", { projectId, recordingId }),
  /** Open at login (card 7.7). */
  loginItemStatus: () => invoke<"on" | "off" | "needs_approval" | "unavailable">("login_item_status"),
  setLoginItem: (on: boolean) => invoke<"on" | "off" | "needs_approval" | "unavailable">("set_login_item", { on }),
  detectedCall: () => invoke<DetectedCall | null>("detected_call"),
  callCard: () => invoke<CallCardView | null>("call_card"),
  callCardStart: (projectId: string | null, newName: string | null) => invoke<void>("call_card_start", { projectId, newName }),
  callCardDismiss: () => invoke<void>("call_card_dismiss"),
  /** Untouched for a minute: the card folds into the menu bar ("Record this call?"). */
  callCardFold: () => invoke<void>("call_card_fold"),
  /** ✕ menu: never offer this meeting, this app, or internal meetings again. */
  callCardNever: (what: "meeting" | "app" | "internal") => invoke<void>("call_card_never", { what }),
  /** ✕ menu: always start for this prospect (remembered), before starting this call. */
  callCardAlways: (projectId: string) => invoke<void>("call_card_always", { projectId }),
  /** A start from the card or "Start automatically" failed: the card says why (audit A.13). */
  startFailed: (message: string) => invoke<void>("start_failed", { message }),
  attendeeBrief: (projectId: string) => invoke<AttendeeBrief | null>("attendee_brief", { projectId }),
  fitPopup: (label: string, height: number) => invoke<void>("fit_popup", { label, height }),
  closePopup: (label: string) => invoke<void>("close_popup", { label }),
  permissionStatus: () => invoke<Permissions>("permission_status"),
  requestPermission: (kind: "microphone" | "system_audio") => invoke<Permissions>("request_permission", { kind }),
  callPrefs: () => invoke<CallPrefs>("call_prefs"),
  setCallPref: (
    key: "when" | "which" | "calendars" | "auto_prospects" | "forget_app" | "forget_meeting" | "forget_always",
    value: string | string[] | boolean | null,
  ) => invoke<CallPrefs>("set_call_pref", { key, value }),
  calendarRequestAccess: () => invoke<boolean>("calendar_request_access"),
  /** A development run started from another app ("Visual Studio Code"): macOS asks that app for calendar access. */
  calendarLaunchedFrom: () => invoke<string | null>("calendar_launched_from"),
  googleCalendarConnect: () => invoke<CallPrefs>("google_calendar_connect"),
  googleCalendarCancel: () => invoke<void>("google_calendar_cancel"),
  googleCalendarDisconnect: () => invoke<CallPrefs>("google_calendar_disconnect"),
  googleCalendarRefresh: () => invoke<CallPrefs>("google_calendar_refresh"),
  /** Apartee in Claude Desktop (MCP, card 16.2). */
  claudeStatus: () => invoke<ClaudeStatus>("claude_status"),
  connectClaude: (on: boolean) => invoke<ClaudeStatus>("connect_claude", { on }),
  /** What the copilot shows by itself during a call: answers, battlecards; and saved answers in full ("exact"). */
  copilotShows: () => invoke<CopilotShows>("copilot_shows"),
  setCopilotShows: (key: CopilotShowsKey, on: boolean) => invoke<CopilotShows>("set_copilot_shows", { key, on }),
  /** Strict answers: every line points at the knowledge, or is left out (web app audit 1.9). */
  strictAnswers: () => invoke<boolean>("strict_answers"),
  setStrictAnswers: (on: boolean) => invoke<boolean>("set_strict_answers", { on }),
  onCopilotShows: (cb: (s: CopilotShows) => void): Promise<UnlistenFn> => listen<CopilotShows>("copilot-shows", (e) => cb(e.payload)),
  /** Answers the rep already knows (mastery). */
  masteryView: () => invoke<MasteryView>("mastery_view"),
  /** "I know this": false for questions that always show (prices, security, legal…). */
  markKnown: (question: string, answer: string) => invoke<boolean>("mark_known", { question, answer }),
  setMastery: (action: "show_again" | "accept" | "decline" | "auto", id?: string, on?: boolean) => invoke<MasteryView>("set_mastery", { action, id: id ?? null, on: on ?? null }),
  onMasteryProposals: (cb: (n: number) => void): Promise<UnlistenFn> => listen<number>("mastery-proposals", (e) => cb(e.payload)),
  /** Today's and tomorrow's meetings, matched to prospects; `refresh` reads Google Calendar again first. */
  upcomingCalls: (refresh: boolean) => invoke<UpcomingCall[]>("upcoming_calls", { refresh }),
  calendarEvents: () => invoke<CalendarEvent[]>("calendar_events"),
  /** A grounded question (list 5): about the call in progress, one saved call, or every call. */
  ask: (question: string, scope: "live" | "recording" | "all", projectId?: string, recordingId?: string) =>
    invoke<AskAnswer>("ask", { question, scope, projectId: projectId ?? null, recordingId: recordingId ?? null }),
  /** The onboarding's dry run (item 4): questions answered from the knowledge, rated apart from calls. */
  dryRunQuestions: () => invoke<DryRun>("dry_run_questions"),
  dryRunAnswer: (question: string) => invoke<AskAnswer>("dry_run_answer", { question }),
  dryRunRate: (rating: "up" | "down" | "none") => (rating === "none" ? Promise.resolve() : invoke<void>("dry_run_rate", { rating })),
  quickPrompt: (lane: QuickLane) => invoke<QuickResult>("quick_prompt", { lane }),
  /** The floating copilot's window settings (cards 4.5–4.7). */
  copilotWindowPrefs: () => invoke<CopilotWindowPrefs>("copilot_window_prefs"),
  setCopilotWindowPref: (key: "in_shares" | "hide_behind_main" | "show_on" | "placement" | "notes_close", value: boolean | string) =>
    invoke<CopilotWindowPrefs>("set_copilot_window_pref", { key, value }),
  attentionReason: () => invoke<AttentionReason | null>("attention_reason"),
  /** Encryption at rest: saved files that can't be read (the Keychain key). */
  vaultStatus: () => invoke<VaultStatus>("vault_status"),
  consentAction: (action: "done" | "copied" | "auto") => invoke<void>("consent_action", { action }),
  consentSetting: () => invoke<ConsentSetting>("consent_setting"),
  setConsentSetting: (mode: ConsentMode) => invoke<ConsentSetting>("set_consent_setting", { mode }),
  setDoNotRecord: (projectId: string, on: boolean) => invoke<Project>("set_do_not_record", { projectId, on }),
  /** The prospect open in the main window, for the menus at the top of the screen. */
  setMenuContext: (projectId: string | null) => invoke<void>("set_menu_context", { projectId }),
  /** In-app updates (card 12.2): where an update stands, check now, and "Install and restart". */
  updateStatus: () => invoke<UpdateStatus>("update_status"),
  checkForUpdate: () => invoke<UpdateStatus>("check_for_update"),
  installUpdate: () => invoke<void>("install_update"),
  onUpdateStatus: (cb: (s: UpdateStatus) => void): Promise<UnlistenFn> => listen<UpdateStatus>("update-status", (e) => cb(e.payload)),
  getHelpShortcut: () => invoke<HelpShortcut>("get_help_shortcut"),
  getShortcut: (which: ShortcutKind) => invoke<HelpShortcut>("get_shortcut", { which }),
  setShortcut: (which: ShortcutKind, accelerator: string) => invoke<string>("set_shortcut", { which, accelerator }),
  addBookmark: () => invoke<Bookmark>("add_bookmark"),
  /** The notes of the prospect whose call is being recorded (null: no call). */
  callNotes: () => invoke<{ prospect: string; text: string } | null>("call_notes"),
  /** Add a note, on its own line, to that prospect's notes; returns the notes. */
  addCallNote: (text: string) => invoke<string>("add_call_note", { text }),
  /** A prospect's notes, and saving them as edited on its page. */
  prospectNotes: (projectId: string) => invoke<string>("prospect_notes", { projectId }),
  saveProspectNotes: (projectId: string, text: string) => invoke<void>("save_prospect_notes", { projectId, text }),
  /** The notes window (the copilot's pencil). */
  openNotesWindow: () => invoke<void>("open_notes_window"),
  /** Change a bookmark's note, or delete it with null. */
  editBookmark: (projectId: string, recordingId: string, id: number, note: string | null) =>
    invoke<Bookmark[]>("edit_bookmark", { projectId, recordingId, id, note }),
  /** The company's words, fixed in transcripts and given to the copilot. */
  getGlossary: () => invoke<GlossaryView>("get_glossary"),
  saveGlossary: (terms: GlossaryTerm[]) => invoke<GlossaryTerm[]>("save_glossary", { terms }),
  /** Stop correcting a term Apartee found by itself (on this Mac), or correct it again. */
  setFoundTerm: (term: string, on: boolean) => invoke<GlossaryView>("set_found_term", { term, on }),
  /** Will this correction be remembered for the next calls (a name, an abbreviation) or only fix this line? */
  correctionIsLearned: (heard: string, term: string) => invoke<boolean>("correction_is_learned", { heard, term }),
  /** "heard" should have been "term": fixed in this recording and remembered. Returns the lines changed. */
  correctTranscript: (projectId: string, recordingId: string, lineId: number, heard: string, term: string) =>
    invoke<TranscriptLine[]>("correct_transcript", { projectId, recordingId, lineId, heard, term }),
  listFollowups: (projectId: string | null = null) => invoke<FollowUp[]>("list_followups", { projectId }),
  setFollowupDone: (key: string, done: boolean) => invoke<void>("set_followup_done", { key, done }),
  /** days = 0: all calls. */
  getTrends: (days: number) => invoke<Trends>("get_trends", { days }),
  prepareCall: (projectId: string) => invoke<CallBrief>("prepare_call", { projectId }),
  /** Saves to Downloads; returns the file's path. */
  exportDocument: (fileName: string, markdown: string, format: "md" | "docx") =>
    invoke<string>("export_document", { fileName, markdown, format }),
  printPage: () => invoke<void>("print_page"),
  /** Resolves to the new label; rejects if the shortcut is invalid or taken. */
  setHelpShortcut: (accelerator: string) => invoke<string>("set_help_shortcut", { accelerator }),
};

export interface HelpShortcut {
  accelerator: string;
  label: string;
  default_accelerator: string;
}

export const events = {
  /** The AI choice changed (Settings → AI, or the local server's model was found). */
  onAiChanged: (cb: () => void): Promise<UnlistenFn> => listen("ai-changed", () => cb()),
  onDocsImportProgress: (cb: (p: { done: number; total: number }) => void): Promise<UnlistenFn> =>
    listen<{ done: number; total: number }>("docs-import-progress", (e) => cb(e.payload)),
  /** The consent reminder appeared (a recording started) or was closed (null). */
  onConsent: (cb: (card: ConsentCard | null) => void): Promise<UnlistenFn> => listen<ConsentCard | null>("consent", (e) => cb(e.payload)),
  onTranscript: (cb: (line: TranscriptLine) => void): Promise<UnlistenFn> =>
    listen<TranscriptLine>("transcript", (e) => cb(e.payload)),
  onDownloadProgress: (cb: (p: DownloadProgress) => void): Promise<UnlistenFn> =>
    listen<DownloadProgress>("download-progress", (e) => cb(e.payload)),
  /** The engine's download failed (audit F.9). */
  onDownloadError: (cb: (message: string) => void): Promise<UnlistenFn> => listen<string>("download-error", (e) => cb(e.payload)),
  onAsrReady: (cb: () => void): Promise<UnlistenFn> => listen("asr-ready", () => cb()),
  /** Some saved files can't be decrypted, or the Keychain didn't give the key. */
  onVaultProblem: (cb: (s: VaultStatus) => void): Promise<UnlistenFn> => listen<VaultStatus>("vault-problem", (e) => cb(e.payload)),
  onAsrError: (cb: (msg: string) => void): Promise<UnlistenFn> =>
    listen<string>("asr-error", (e) => cb(e.payload)),
  /** ⌃⇧← / ⌃⇧→ during a recording: an earlier or later answer (card 3.4). */
  onAnswerNav: (cb: (dir: "older" | "newer") => void): Promise<UnlistenFn> => listen<"older" | "newer">("answer-nav", (e) => cb(e.payload)),
  onListening: (cb: (on: boolean) => void): Promise<UnlistenFn> =>
    listen<boolean>("listening", (e) => cb(e.payload)),
  onSuggestion: (cb: (s: Suggestion) => void): Promise<UnlistenFn> =>
    listen<Suggestion>("suggestion", (e) => cb(e.payload)),
  onCopilotStatus: (cb: (s: CopilotStatus) => void): Promise<UnlistenFn> =>
    listen<CopilotStatus>("copilot-status", (e) => cb(e.payload)),
  onChecklist: (cb: (items: ItemState[]) => void): Promise<UnlistenFn> =>
    listen<ItemState[]>("checklist", (e) => cb(e.payload)),
  /** "Are you still there?" asked (its deadline, ms) or answered (null). */
  onInactivity: (cb: (endsAt: number | null) => void): Promise<UnlistenFn> =>
    listen<number | null>("inactivity", (e) => cb(e.payload)),
  /** Nobody answered "Are you still there?": the recording is being stopped. */
  onInactivityEnded: (cb: () => void): Promise<UnlistenFn> => listen("inactivity-ended", () => cb()),
  onPaused: (cb: (paused: boolean) => void): Promise<UnlistenFn> =>
    listen<boolean>("paused", (e) => cb(e.payload)),
  onCopilotInShares: (cb: (on: boolean) => void): Promise<UnlistenFn> => listen<boolean>("copilot-in-shares", (e) => cb(e.payload)),
  onCopilotPlacement: (cb: (p: "floating" | "notch") => void): Promise<UnlistenFn> => listen<"floating" | "notch">("copilot-placement", (e) => cb(e.payload)),
  /** ⌃⇧A during a call: focus the copilot's ask box (card 5.2). */
  onAskFocus: (cb: () => void): Promise<UnlistenFn> => listen("copilot-ask-focus", () => cb()),
  /** ⌃⇧N, the notes button or Call → Take notes: open the copilot's notes. */
  onNotesFocus: (cb: () => void): Promise<UnlistenFn> => listen("copilot-notes-focus", () => cb()),
  /** A note was added from the notes window: the prospect's notes now. */
  onProspectNotes: (cb: (e: { project_id: string; text: string }) => void): Promise<UnlistenFn> => listen<{ project_id: string; text: string }>("prospect-notes", (e) => cb(e.payload)),
  onAttention: (cb: (r: AttentionReason | null) => void): Promise<UnlistenFn> => listen<AttentionReason | null>("attention", (e) => cb(e.payload)),
  onAudioHealth: (cb: (h: AudioHealth) => void): Promise<UnlistenFn> =>
    listen<AudioHealth>("audio-health", (e) => cb(e.payload)),
  onRecordingStopped: (cb: (m: RecordingMeta) => void): Promise<UnlistenFn> =>
    listen<RecordingMeta>("recording-stopped", (e) => cb(e.payload)),
  onTrayStart: (cb: () => void): Promise<UnlistenFn> => listen("tray-start", () => cb()),
  /** A choice in the menus at the top of the screen (app_menu.rs). */
  onMenu: (cb: (m: MenuAction) => void): Promise<UnlistenFn> => listen<MenuAction>("menu", (e) => cb(e.payload)),
  /** The Settings window is asked for a section while it's open. */
  onSettingsSection: (cb: (asked: { section: string; row: string | null }) => void): Promise<UnlistenFn> =>
    listen<{ section: string; row: string | null }>("settings-section", (e) => cb(e.payload)),
  /** Call → Quick prompts in the menu: run it in the copilot. */
  onMenuQuickPrompt: (cb: (lane: QuickLane) => void): Promise<UnlistenFn> => listen<QuickLane>("menu-quick-prompt", (e) => cb(e.payload)),
  /** A call was detected and "Start automatically" is on (card 6.2): the prospect, if known. */
  onAutoStart: (cb: (projectId: string | null) => void): Promise<UnlistenFn> => listen<string | null>("auto-start", (e) => cb(e.payload)),
  onCallDetected: (cb: (c: DetectedCall) => void): Promise<UnlistenFn> => listen<DetectedCall>("call-detected", (e) => cb(e.payload)),
  onCallEnded: (cb: () => void): Promise<UnlistenFn> => listen("call-ended", () => cb()),
  /** Call settings changed in the background. */
  onCallPrefsChanged: (cb: () => void): Promise<UnlistenFn> => listen("call-prefs-changed", () => cb()),
  onNudge: (cb: (n: Nudge) => void): Promise<UnlistenFn> => listen<Nudge>("nudge", (e) => cb(e.payload)),
  onCallCard: (cb: (c: CallCardView) => void): Promise<UnlistenFn> => listen<CallCardView>("call-card", (e) => cb(e.payload)),
  /** `side`: where the helper sits relative to System Settings ("right", "left" or "unknown"). */
  onPermissionHelper: (cb: (side: "right" | "left" | "unknown") => void): Promise<UnlistenFn> =>
    listen<"right" | "left" | "unknown">("permission-helper", (e) => cb(e.payload)),
  onHelpRequested: (cb: () => void): Promise<UnlistenFn> => listen("help-requested", () => cb()),
  onSpeakers: (cb: (names: SpeakerNames) => void): Promise<UnlistenFn> =>
    listen<SpeakerNames>("speakers", (e) => cb(e.payload)),
  onMic: (cb: (on: boolean) => void): Promise<UnlistenFn> => listen<boolean>("mic", (e) => cb(e.payload)),
  onSpeakerModelProgress: (cb: (p: DownloadProgress) => void): Promise<UnlistenFn> =>
    listen<DownloadProgress>("speaker-model-progress", (e) => cb(e.payload)),
  onSpeakerModelReady: (cb: () => void): Promise<UnlistenFn> => listen("speaker-model-ready", () => cb()),
  onSemanticModelProgress: (cb: (p: DownloadProgress) => void): Promise<UnlistenFn> =>
    listen<DownloadProgress>("semantic-model-progress", (e) => cb(e.payload)),
  onSemanticIndexProgress: (cb: (p: { done: number; total: number }) => void): Promise<UnlistenFn> =>
    listen<{ done: number; total: number }>("semantic-index-progress", (e) => cb(e.payload)),
  onSemanticReady: (cb: () => void): Promise<UnlistenFn> => listen("semantic-ready", () => cb()),
  onBattlecard: (cb: (c: Battlecard) => void): Promise<UnlistenFn> => listen<Battlecard>("battlecard", (e) => cb(e.payload)),
  onProfileReady: (cb: (projectId: string) => void): Promise<UnlistenFn> => listen<string>("profile-ready", (e) => cb(e.payload)),
  onProfileProgress: (cb: (p: { done: number; total: number }) => void): Promise<UnlistenFn> =>
    listen<{ done: number; total: number }>("profile-progress", (e) => cb(e.payload)),
  onRecapReady: (cb: (recordingId: string) => void): Promise<UnlistenFn> => listen<string>("recap-ready", (e) => cb(e.payload)),
  /** A call's answer cards were checked against the knowledge (a minute or two after it ends). */
  onAnswersChecked: (cb: (recordingId: string) => void): Promise<UnlistenFn> => listen<string>("answers-checked", (e) => cb(e.payload)),
  onBookmarkAdded: (cb: (b: Bookmark) => void): Promise<UnlistenFn> => listen<Bookmark>("bookmark-added", (e) => cb(e.payload)),
  onCopilotCollapsed: (cb: (collapsed: boolean) => void): Promise<UnlistenFn> =>
    listen<boolean>("copilot-collapsed", (e) => cb(e.payload)),
  onShortcutChanged: (cb: (label: string) => void): Promise<UnlistenFn> =>
    listen<string>("shortcut-changed", (e) => cb(e.payload)),
};

/** localStorage can be unavailable; never let it break the app. */
export const prefs = {
  get(key: string): string | null {
    try {
      return localStorage.getItem(`apartee.${key}`);
    } catch {
      return null;
    }
  },
  set(key: string, value: string) {
    try {
      localStorage.setItem(`apartee.${key}`, value);
    } catch {
      /* ignore */
    }
  },
};

/** Subscribe to several events and return one cleanup function. */
export function subscribe(subs: Promise<UnlistenFn>[]): () => void {
  return () => subs.forEach((s) => s.then((f) => f()));
}
