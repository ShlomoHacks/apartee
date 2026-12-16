import { TrendsView } from "./Trends";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, QuestionGroup, QuestionStatus } from "./api";
import { formatDate, formatRelative } from "./format";
import { IconInbox, IconSearch } from "./icons";
import { AnswerEditor, sameQuestion, type QuestionFocus } from "./Knowledge";
import { RowsLoading, Segmented } from "./ui";
import { t } from "./i18n";

// "dismissed" has no tab of its own: a quiet button in the toolbar shows it, when there is any.
type Tab = QuestionStatus | "all";

/**
 * Every question the copilot couldn't answer, across all calls, as an inbox: the list on the
 * left, the selected question on the right with its answer ready to check (what you said on
 * the call, or a draft from your docs). ↑↓ move, ⌘↩ saves, and the next question comes up.
 */
export function QuestionsView({
  onOpenRecording,
  onChanged,
  focus,
}: {
  onOpenRecording: (projectId: string, recordingId: string) => void;
  /** The open count changed (for the sidebar badge). */
  onChanged: () => void;
  /** Opened from a recording, the recap or Home: this question is selected. */
  focus?: QuestionFocus;
}) {
  const [groups, setGroups] = useState<QuestionGroup[] | null>(null);
  // Every question prospects asked, answered from the knowledge or not (the "All" tab).
  const [all, setAll] = useState<QuestionGroup[] | null>(null);
  // The lists: to answer, answered, and every question (dismissed ones are in "All", with Reopen).
  const [tab, setTabState] = useState<Tab>("open");
  // Trends is another view of the page, opened from the toolbar, with its own way back.
  const [trends, setTrends] = useState(false);
  const [filter, setFilter] = useState("");
  const [canDraft, setCanDraft] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  // Where the selection was: when its question leaves the list (answered, dismissed), the
  // question now at that place is selected, so answering goes down the list.
  const lastIndex = useRef(0);
  const list = useRef<HTMLDivElement>(null);
  /** Moves the selection; false when there's no list to move in (Trends, empty), so the page scrolls as usual. */
  const move = useRef<(step: number) => boolean>(() => false);
  /** The questions didn't load: said with a retry, not shown as an empty inbox. */
  const [loadError, setLoadError] = useState(false);
  const load = () => {
    api
      .listQuestions()
      .then((g) => {
        setGroups(g);
        setLoadError(false);
      })
      .catch(() => {
        setGroups((now) => now ?? []);
        setLoadError(true);
      });
    api
      .allQuestions()
      .then(setAll)
      .catch(() => setAll([]));
  };
  useEffect(() => {
    load();
    api
      .getSettings()
      .then((s) => setCanDraft(s.knowledge.sources.length > 0))
      .catch(() => {});
  }, []);
  // ↑↓ (or j k) move through the list, unless typing.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null;
      if (el && (el.closest("input, textarea, select, [contenteditable=true]") || e.metaKey || e.ctrlKey || e.altKey)) return;
      const step = e.key === "ArrowDown" || e.key === "j" ? 1 : e.key === "ArrowUp" || e.key === "k" ? -1 : 0;
      if (step && move.current(step)) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  // A link from a recording or Home: that question, in whichever list it's in.
  const focused = useRef(false);
  useEffect(() => {
    if (!groups || !focus || focused.current) return;
    focused.current = true;
    const g =
      groups.find((g) => g.asked.some((a) => (!focus.recordingId || a.recording_id === focus.recordingId) && sameQuestion(a.question, focus.question))) ??
      groups.find((g) => sameQuestion(g.question, focus.question) || g.asked.some((a) => sameQuestion(a.question, focus.question)));
    if (g) {
      setTabState(g.status);
      setSelected(g.key);
    }
  }, [groups, focus]);

  const counts = useMemo(() => {
    const c: Record<QuestionStatus, number> = { open: 0, answered: 0, dismissed: 0 };
    for (const g of groups ?? []) c[g.status]++;
    return c;
  }, [groups]);

  // Not a blank page while it loads.
  if (!groups)
    return (
      <div className="page wide questions-page" aria-busy="true">
        <header className="page-head">
          <h1 className="title">{t("Questions")}</h1>
        </header>
        <div className="group-body">
          <RowsLoading />
        </div>
      </div>
    );
  const setTab = (v: Tab) => {
    setTabState(v);
    setSelected(null);
    lastIndex.current = 0;
  };
  const view = trends ? "trends" : "inbox";
  const f = filter.trim().toLowerCase();
  const matches = (g: QuestionGroup) => !f || g.question.toLowerCase().includes(f) || g.asked.some((a) => a.project_name.toLowerCase().includes(f));
  const shown = tab === "all" ? (all ?? []).filter(matches) : groups.filter((g) => g.status === tab && matches(g));
  let index = shown.findIndex((g) => g.key === selected);
  if (index < 0) index = Math.min(lastIndex.current, shown.length - 1);
  const current = index >= 0 ? shown[index] : null;
  lastIndex.current = Math.max(0, index);
  move.current = (step) => {
    if (view !== "inbox" || !shown.length) return false;
    const i = Math.max(0, Math.min(shown.length - 1, index + step));
    setSelected(shown[i].key);
    list.current?.querySelectorAll<HTMLElement>("[role=option]")[i]?.scrollIntoView({ block: "nearest" });
    return true;
  };
  const changed = () => {
    load();
    onChanged();
    // Answered or dismissed: it leaves the list, and the next one is selected.
    setSelected(null);
  };

  return (
    <div className="page wide questions-page">
      <header className="page-head">
        <h1 className="title">{t("Questions")}</h1>
      </header>

      {view === "inbox" && (
        <div className="toolbar">
          <Segmented
            label={t("Questions")}
            value={tab}
            onChange={setTab}
            options={[
              { value: "open", label: t("To answer ({n})", { n: counts.open }) },
              { value: "answered", label: t("Answered ({n})", { n: counts.answered }) },
              { value: "all", label: t("All ({n})", { n: all?.length ?? 0 }) },
            ]}
          />
          <div className="inline">
            <label className="search-field">
              <IconSearch width={16} height={16} />
              <input className="field" placeholder={t("Filter by words or prospect")} aria-label={t("Filter by words or prospect")} value={filter} onChange={(e) => setFilter(e.target.value)} />
            </label>
            {(counts.dismissed > 0 || tab === "dismissed") && (
              <button className={`btn quiet${tab === "dismissed" ? " pressed" : ""}`} aria-pressed={tab === "dismissed"} onClick={() => setTab(tab === "dismissed" ? "open" : "dismissed")}>
                {t("Dismissed ({n})", { n: counts.dismissed })}
              </button>
            )}
            <button className="btn" onClick={() => setTrends(true)}>
              {t("Trends")}
            </button>
          </div>
        </div>
      )}

      {loadError && (
        <div className="banner action" role="alert">
          <span>{t("Your questions couldn't be loaded.")}</span>
          <button className="btn" onClick={load}>
            {t("Try again")}
          </button>
        </div>
      )}
      {view === "trends" ? (
        <TrendsView onOpenRecording={onOpenRecording} onBack={() => setTrends(false)} />
      ) : shown.length === 0 && loadError ? null : shown.length === 0 ? (
        <div className="panel empty-state">
          <IconInbox width={28} height={28} />
          <div className="row-label">
            {f
              ? t("No question matches.")
              : tab === "open"
                ? t("Nothing waiting.")
                : tab === "answered"
                  ? t("No answered questions yet.")
                  : tab === "dismissed"
                    ? t("Nothing dismissed.")
                    : t("No questions yet.")}
          </div>
        </div>
      ) : (
        <div className="inbox">
          <div className="inbox-list" ref={list} role="listbox" aria-label={t("Questions")}>
            {shown.map((g) => (
              <button
                key={g.key}
                role="option"
                aria-selected={g.key === current?.key}
                className={`inbox-row${g.key === current?.key ? " selected" : ""}`}
                onClick={() => setSelected(g.key)}
              >
                <span className={`inbox-count${g.asked.length > 1 ? " hot" : ""}`} title={t("Times asked")}>
                  {g.asked.length}×
                </span>
                <span className="inbox-row-text">
                  <span className="inbox-row-q clamp-2">{g.question}</span>
                  <span className="inbox-row-meta">{whoWhen(g)}</span>
                  {tab === "all" && <AnswerState g={g} />}
                </span>
              </button>
            ))}
          </div>
          {current && <QuestionDetail key={`${tab}-${current.key}`} g={current} canDraft={canDraft} onOpenRecording={onOpenRecording} onChanged={changed} />}
        </div>
      )}
      {view === "inbox" && shown.length > 1 && (
        <p className="hint-text inbox-keys" aria-label={t("↑↓ to move · ⌘↩ to save")}>
          <kbd>↑</kbd>
          <kbd>↓</kbd>
          <span className="inbox-keys-save">
            <kbd>⌘</kbd>
            <kbd>↩</kbd> {t("Save")}
          </span>
        </p>
      )}
    </div>
  );
}

/** Where a question stands, in the All tab: your answer, the knowledge's, dismissed, or none yet. */
function AnswerState({ g }: { g: QuestionGroup }) {
  const [kind, text] = g.learned
    ? ["yours", t("Your answer")]
    : g.status === "dismissed"
      ? ["dismissed", t("Dismissed")]
      : (g.answered ?? 0) > 0
        ? ["knowledge", t("Answered from your knowledge")]
        : ["none", t("Not answered yet")];
  return <span className={`inbox-state ${kind}`}>{text}</span>;
}

/** Who asked and when, without the count (the row's badge shows it). */
function whoWhen(g: QuestionGroup) {
  const prospects = [...new Set(g.asked.map((a) => a.project_name))];
  const who = prospects.length <= 2 ? prospects.join(", ") : `${prospects.slice(0, 2).join(", ")} +${prospects.length - 2}`;
  return `${who} · ${formatRelative(g.asked[0].at)}`;
}

export function askedSummary(g: QuestionGroup) {
  const prospects = [...new Set(g.asked.map((a) => a.project_name))];
  const who = prospects.length <= 2 ? prospects.join(", ") : `${prospects.slice(0, 2).join(", ")} +${prospects.length - 2}`;
  const when = formatRelative(g.asked[0].at);
  return g.asked.length > 1 ? t("Asked {n}× · {who} · {when}", { n: g.asked.length, who, when }) : t("Asked by {who} · {when}", { who, when });
}

/**
 * The selected question: its answer first (filled in with what you said on the call when the
 * recap has it, else drafted from your docs), then where it came up.
 */
function QuestionDetail({
  g,
  canDraft,
  onOpenRecording,
  onChanged,
}: {
  g: QuestionGroup;
  canDraft: boolean;
  onOpenRecording: (projectId: string, recordingId: string) => void;
  onChanged: () => void;
}) {
  const latest = g.asked[0];
  const wordings = [...new Set(g.asked.map((a) => a.question))].filter((w) => w !== g.question);
  // What the rep said on the latest call, from its recap (undefined while looking).
  const [said, setSaid] = useState<string | null | undefined>(g.learned || g.answer || g.status !== "open" ? null : undefined);
  // Answered from the knowledge: the copilot's answer shows; writing your own replaces it on next calls.
  const fromKnowledge = !g.learned && !!g.answer && g.status !== "dismissed";
  const [writing, setWriting] = useState(false);
  /** Dismiss or Reopen failed: said here, the question stays where it was. */
  const [actionError, setActionError] = useState<string | null>(null);
  const setDismissed = async (dismissed: boolean) => {
    setActionError(null);
    try {
      await api.setQuestionDismissed(g.key, dismissed);
      onChanged();
    } catch (e) {
      setActionError(t("Not saved: {error}", { error: String(e) }));
    }
  };
  useEffect(() => {
    if (said !== undefined) return;
    api
      .getRecording(latest.project_id, latest.recording_id)
      .then((d) => setSaid(d.recap?.call_answers?.find((c) => sameQuestion(c.question, latest.question) || sameQuestion(c.question, g.question))?.answer ?? null))
      .catch(() => setSaid(null));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <section className="inbox-detail" aria-labelledby="inbox-question">
      <header className="inbox-detail-head">
        <h2 id="inbox-question" className="question-text">
          {g.question}
        </h2>
        <p className="row-desc">
          {g.asked.length > 1 && <span className="inbox-count hot">{g.asked.length}× </span>}
          {whoWhen(g)}
        </p>
      </header>

      {said && <p className="hint-text call-answer">{t("On the call you said: “{answer}”", { answer: said })}</p>}

      {g.status === "dismissed" ? (
        <div className="inline">
          <button className="btn" onClick={() => setDismissed(false)}>
            {t("Reopen")}
          </button>
        </div>
      ) : fromKnowledge && !writing ? (
        <div className="knowledge-answer">
          <h3 className="row-label">{t("The copilot's answer")}</h3>
          <p className="pre-line">{g.answer}</p>
          <p className="hint-text">
            {[
              g.source && t("From {source}", { source: g.source }),
              t("answered {a} of {n} times", { a: g.answered ?? 0, n: g.asked.length }),
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
          <div className="inline">
            <button className="btn" onClick={() => setWriting(true)}>
              {t("Write your own answer")}
            </button>
          </div>
        </div>
      ) : said === undefined ? (
        <RowsLoading />
      ) : (
        <AnswerEditor
          question={g.learned?.question ?? g.question}
          initial={g.learned?.answer ?? said ?? ""}
          start={writing && !g.learned ? g.answer ?? undefined : undefined}
          saveLabel={g.learned ? t("Update answer") : t("Save answer")}
          hideQuestion
          canDraft={canDraft}
          autoDraft={g.status === "open" && !writing}
          onSave={async (question, answer) => {
            await api.putLearned({ id: g.learned?.id, question, answer, projectId: latest.project_id, recordingId: latest.recording_id });
            onChanged();
          }}
          extra={
            writing ? (
              <button className="btn quiet" onClick={() => setWriting(false)}>
                {t("Cancel")}
              </button>
            ) : g.status === "open" ? (
              <>
                <button
                  className="btn quiet"
                  title={t("Not a product question (small talk, a question for the prospect…)")}
                  onClick={() => setDismissed(true)}
                >
                  {t("Dismiss")}
                </button>
              </>
            ) : null
          }
        />
      )}

      {actionError && (
        <p className="error-text" role="alert">
          {actionError}
        </p>
      )}

      <div className="inbox-where">
        <h3 className="row-label">{t("Where it came up")}</h3>
        <ul>
          {g.asked.map((a, i) => (
            <li key={`${a.recording_id}-${i}`}>
              <button className="link-btn" onClick={() => onOpenRecording(a.project_id, a.recording_id)}>
                {a.project_name} · {a.recording_title}
              </button>
              <span className="hint-text"> · {formatDate(a.at)}</span>
              {a.question !== g.question && <div className="hint-text">{t('"{q}"', { q: a.question })}</div>}
            </li>
          ))}
        </ul>
        {wordings.length > 0 && <p className="hint-text">{t("Also asked as: {list}", { list: wordings.map((w) => t('"{q}"', { q: w })).join(", ") })}</p>}
      </div>
    </section>
  );
}
