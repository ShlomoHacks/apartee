import { useEffect, useState } from "react";
import { api, events, subscribe, RecordingDetail } from "./api";
import { formatClock, formatDateTime, formatDuration } from "./format";
import { IconCopy, IconShield } from "./icons";
import { ChecklistResult } from "./Checklist";
import { SuggestionCard } from "./SuggestionCard";
import { Transcript, speakerLabel } from "./Transcript";
import { SpeakersPanel, voicesIn } from "./Speakers";
import { UnansweredQuestions, type QuestionFocus } from "./Knowledge";
import { RecapPanel } from "./Recap";
import { BookmarksPanel } from "./Bookmarks";
import { ExportMenu, markedLineId, transcriptHtml, transcriptMarkdown } from "./exporting";
import { Breadcrumbs, Confirm, EditableText, Meta, MoreMenu, Segmented, useCopied } from "./ui";
import { t, tp, languageName } from "./i18n";
import { AskBox } from "./Ask";

type Tab = "recap" | "send" | "transcript" | "suggestions" | "checklist";

/** A saved recording: transcript and the copilot's suggestions. */
export function RecordingView({
  projectId,
  recordingId,
  projectName,
  onBack,
  onHome,
  atMs,
  recapPending,
  onOpenQuestion,
}: {
  projectId: string;
  recordingId: string;
  /** Open the transcript at this moment (from search). */
  atMs?: number;
  /** Just stopped with the copilot on: the recap is being written. */
  recapPending?: boolean;
  projectName: string;
  onBack: () => void;
  onHome: () => void;
  /** A question not in the knowledge: answer it in the Questions inbox. */
  onOpenQuestion: (f: QuestionFocus) => void;
}) {
  const [detail, setDetail] = useState<RecordingDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Search opens the transcript; otherwise the recap comes first.
  const [tab, setTab] = useState<Tab>(atMs !== undefined ? "transcript" : "recap");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [copied, markCopied] = useCopied();
  /** Deleting failed: said on the page (the dialog closes either way). */
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  // The follow-up email as the rep edited it, kept here so it survives a look at the
  // Transcript or Answers tab (the recap panel is only drawn on the Recap and Send tabs).
  const [emailDraft, setEmailDraft] = useState<string | null>(null);
  const [attendees, setAttendees] = useState<string[]>([]);
  const [focusVoice, setFocusVoice] = useState<number | null>(null);
  const [jumpMs, setJumpMs] = useState<number | undefined>(atMs);

  useEffect(() => {
    setError(null);
    api.getRecording(projectId, recordingId).then(setDetail).catch((e) => setError(String(e)));
    api.attendeeSuggestions(projectId).then(setAttendees).catch(() => {});
  }, [projectId, recordingId, reload]);
  // The check after the call writes its verdicts on the cards: show them when they arrive.
  useEffect(() => subscribe([events.onAnswersChecked((id) => id === recordingId && setReload((n) => n + 1))]), [recordingId]);

  // Said with a retry and the way back, like a prospect that couldn't be opened.
  if (error)
    return (
      <div className="page">
        <Breadcrumbs items={[{ label: t("Home"), onClick: onHome }, { label: projectName, onClick: onBack }]} />
        <div className="banner" role="alert">
          <span>{t("This call couldn't be opened ({error}).", { error })}</span>
          <button className="btn" onClick={() => setReload((n) => n + 1)}>
            {t("Try again")}
          </button>
          <button className="btn quiet" onClick={onBack}>
            {t("Back")}
          </button>
        </div>
      </div>
    );
  // Not a blank page while it loads (audit F.4).
  if (!detail)
    return (
      <div className="page" aria-busy="true">
        <p className="hint-text" role="status">
          {t("Loading…")}
        </p>
      </div>
    );
  const m = detail.meta;
  const names = detail.speakers ?? {};
  const voices = voicesIn(detail.lines);
  const unanswered = new Set(detail.suggestions.filter((s) => s.not_in_kb).map((s) => s.question.trim().toLowerCase())).size;

  const copyTranscript = async () => {
    const text = detail.lines.map((l) => t("[{time}] {who}: {text}", { time: formatClock(l.start_ms), who: speakerLabel(l.speaker, m.mode, l.voice, names), text: l.text })).join("\n");
    try {
      await navigator.clipboard.writeText(`${m.title}\n\n${text}`);
      markCopied();
    } catch {
      /* clipboard unavailable */
    }
  };

  return (
    <div className="page">
      <Breadcrumbs items={[{ label: t("Home"), onClick: onHome }, { label: projectName, onClick: onBack }, { label: m.title }]} />
      <header className="page-head">
        <div>
          <EditableText
            className="title"
            label={t("call name")}
            value={m.title}
            onSave={async (title) => {
              const meta = await api.renameRecording(projectId, recordingId, title);
              setDetail({ ...detail, meta });
            }}
          />
          {/* Facts about the call, as text: nothing here is a button (Option A). */}
          <p className="meta-line">
            <Meta
              parts={[
                formatDateTime(m.started_at),
                m.ended_at ? formatDuration(m.ended_at - m.started_at) : t("Interrupted"),
                m.mode === "call" ? t("Call") : t("Listen only"),
                languageName(m.language),
              ]}
            />
          </p>
          {/* The disclosure log, as a tag: when the reminder was shown, what was done, which wording. */}
          {m.consent && (
            <p className="meta-line">
              <span
                className="mini-tag"
                title={[
                  formatClock(Math.max(0, m.consent.shown_at - m.started_at)),
                  m.consent.action === "copied"
                    ? t("copied to the chat")
                    : m.consent.action === "done"
                      ? t("marked done")
                      : m.consent.action === "auto"
                        ? t("closed by the first answer")
                        : t("no action"),
                  // "Apartee's wording", not the internal "apartee-1" (audit F.4).
                  m.consent.version.startsWith("apartee-")
                    ? t("standard wording")
                    : t("custom wording"),
                ].join(" · ")}
              >
                <IconShield width={12} height={12} /> {t("Recording notice")}
              </span>
            </p>
          )}
        </div>
        <div className="inline">
          <button className="btn" onClick={copyTranscript} disabled={detail.lines.length === 0}>
            <IconCopy width={16} height={16} /> {copied ? t("Copied") : t("Copy transcript")}
          </button>
          <MoreMenu label={t("More actions")} items={[{ label: t("Delete call"), danger: true, onSelect: () => setConfirmDelete(true) }]} />
        </div>
      </header>
      {deleteError && (
        <div className="banner" role="alert">
          {t("Not deleted: {error}", { error: deleteError })}
        </div>
      )}

      {/* Ask about this call (build plan, card 5.4): answers link to the line in the transcript. */}
      <AskBox
        scope="recording"
        projectId={projectId}
        recordingId={recordingId}
        placeholder={t("Ask about this call")}
        onOpenLine={(r) => {
          setTab("transcript");
          setJumpMs(r.at_ms);
        }}
      />

      <Segmented
        label={t("View")}
        value={tab}
        onChange={setTab}
        options={[
          { value: "recap", label: t("Recap") },
          // What goes out after the call: the email, the answers page, HubSpot.
          { value: "send", label: t("Send") },
          { value: "transcript", label: t("Transcript ({n})", { n: detail.lines.length }) },
          // How many had no answer is said by the banner below, not here.
          { value: "suggestions", label: t("Answers ({n})", { n: detail.suggestions.length }) },
          ...(detail.checklist.length
            ? [
                {
                  value: "checklist" as Tab,
                  label: t("Checklist ({done}/{total})", { done: detail.checklist.filter((i) => i.done).length, total: detail.checklist.length }),
                },
              ]
            : []),
        ]}
      />

      {/* On the recap only: it is about the call's questions, not about sending or reading the transcript. */}
      {unanswered > 0 && tab === "recap" && (
        <div className="banner action soft">
          <span>
            {tp(unanswered, "{n} question had no answer", "{n} questions had no answer")}
          </span>
          <button className="btn" onClick={() => setTab("suggestions")}>
            {t("Add answers")}
          </button>
        </div>
      )}

      {tab === "recap" || tab === "send" ? (
        // One panel for both tabs, so the recap and the email being edited stay as they are between them.
        <RecapPanel
          view={tab}
          projectId={projectId}
          recordingId={recordingId}
          initial={detail.recap}
          pending={!!recapPending}
          detail={detail}
          projectName={projectName}
          onOpenQuestion={onOpenQuestion}
          emailDraft={emailDraft}
          onEmailDraft={setEmailDraft}
          onChange={(recap) => setDetail((d) => (d ? { ...d, recap } : d))}
        />
      ) : tab === "checklist" ? (
        <ChecklistResult items={detail.checklist} />
      ) : tab === "transcript" ? (
        <div className={voices.length || detail.bookmarks.length ? "recording-with-speakers" : undefined}>
          <section className="panel transcript-panel">
            {detail.lines.length > 0 && (
              <ExportMenu
                fileName={t("{title} - transcript", { title: m.title })}
                kind={t("Transcript")}
                markdown={() => transcriptMarkdown(projectName, detail)}
                html={() => transcriptHtml(projectName, detail)}
              />
            )}
            {/* How to correct a word, said once (audit F.4): nothing else on screen shows it. */}
            {detail.lines.length > 0 && <p className="hint-text transcript-hint">{t("Select a misheard word to correct it.")}</p>}
            <Transcript
              lines={detail.lines}
              mode={m.mode}
              names={names}
              onPickVoice={setFocusVoice}
              onCorrect={async (lineId, heard, term) => {
                const changed = await api.correctTranscript(projectId, recordingId, lineId, heard, term);
                setDetail((d) => (d ? { ...d, lines: d.lines.map((l) => changed.find((c) => c.id === l.id) ?? l) } : d));
              }}
              focusMs={jumpMs}
              marks={detail.bookmarks.map((b) => markedLineId(detail, b)).filter((id): id is number => id !== null)}
              empty={<p>{t("Nothing transcribed.")}</p>}
            />
          </section>
          <div className="side-stack">
          <BookmarksPanel
            detail={detail}
            projectId={projectId}
            recordingId={recordingId}
            onJump={setJumpMs}
            onChange={(bookmarks) => setDetail((d) => (d ? { ...d, bookmarks } : d))}
          />
          <SpeakersPanel
            voices={voices}
            names={names}
            attendees={attendees}
            focus={focusVoice}
            onFocused={() => setFocusVoice(null)}
            check={(v, name) => api.checkSpeakerName(projectId, recordingId, v, name)}
            onSave={async (v, info) => {
              const speakers = await api.setSavedSpeaker(projectId, recordingId, v, info.name, info.side);
              setDetail((d) => (d ? { ...d, speakers } : d));
            }}
          />
          </div>
        </div>
      ) : (
        <section className="suggestion-list">
          <UnansweredQuestions suggestions={detail.suggestions} recordingId={recordingId} callAnswers={detail.recap?.call_answers} onOpenQuestion={onOpenQuestion} />
          <CheckSummary cards={detail.suggestions} />
          {detail.suggestions.length === 0 ? (
            <p className="empty-row panel">{t("No answers.")}</p>
          ) : (
            detail.suggestions.map((s) => <SuggestionCard key={s.id} s={s} compact projectId={projectId} recordingId={recordingId} />)
          )}
        </section>
      )}

      {confirmDelete && (
        <Confirm
          title={t("Delete this call?")}
          body={t("Its transcript and answers are removed from your Mac. This can't be undone.")}
          confirmLabel={t("Delete call")}
          onCancel={() => setConfirmDelete(false)}
          onConfirm={async () => {
            setConfirmDelete(false);
            setDeleteError(null);
            try {
              await api.deleteRecording(projectId, recordingId);
              onBack();
            } catch (e) {
              setDeleteError(String(e));
            }
          }}
        />
      )}
    </div>
  );
}

/** What the check after the call found, in one line: how many answers your docs back, how many to look at. */
function CheckSummary({ cards }: { cards: RecordingDetail["suggestions"] }) {
  const checked = cards.filter((s) => s.checked);
  if (!checked.length) return null;
  const look = checked.filter((s) => s.checked!.grade === "wrong" || s.checked!.grade === "missed").length;
  return (
    <p className={`check-summary${look ? " warn" : ""}`}>
      {look
        ? tp(look, "Checked against your docs: {n} answer to look at", "Checked against your docs: {n} answers to look at")
        : tp(checked.length, "Checked against your docs: {n} answer, not contradicted", "Checked against your docs: {n} answers, none contradicted")}
    </p>
  );
}
