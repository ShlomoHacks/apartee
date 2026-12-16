import { useEffect, useState } from "react";
import { api, events, savedCallLanguage, subscribe, Draft, DocSource, FileText, KnowledgeSummary, LearnedAnswer, Suggestion, CallAnswer, Trial } from "./api";
import { SuggestionCard } from "./SuggestionCard";
import { formatRelative } from "./format";
import { openUrl } from "@tauri-apps/plugin-opener";
import { IconBook, IconFile, IconPlus, IconSpark, IconTrash, IconUpload } from "./icons";
import { DropZone, Group, RemoveButton, RowsLoading, TemplateHint, pickFile } from "./ui";
import { GlossarySection } from "./Glossary";
import { BATTLECARD_TEMPLATE, COMPANY_TEMPLATE } from "./templates";
import { t, tp } from "./i18n";

type Msg = { ok: boolean; text: string } | null;

/** Answers you wrote after calls: edit or remove them. */
function LearnedAnswers({ onChange }: { onChange: () => void }) {
  const [items, setItems] = useState<LearnedAnswer[] | null>(null);
  const load = () => api.listLearned().then(setItems).catch(() => setItems([]));
  useEffect(() => {
    load();
  }, []);
  if (!items) return null;
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{t("Learned answers")}</h2>
        {items.length > 0 && <span className="col-count">{items.length}</span>}
      </div>
      <div className="group-body">
        {items.length === 0 ? (
          <p className="empty-row">{t("None yet: they come from Questions.")}</p>
        ) : (
          items.map((l) => (
            <AnswerEditor
              key={l.id}
              question={l.question}
              initial={l.answer}
              editableQuestion
              onSave={async (question, answer) => {
                await api.putLearned({ id: l.id, question, answer });
                load();
              }}
              onDelete={async () => {
                await api.deleteLearned(l.id);
                load();
                onChange();
              }}
            />
          ))
        )}
      </div>
    </section>
  );
}

/** Drafts from the docs, by question, for this session: reopening a question doesn't ask again. */
const drafts = new Map<string, Draft>();

export function AnswerEditor({
  question,
  initial,
  editableQuestion,
  onSave,
  onDelete,
  saveLabel = t("Save"),
  hideQuestion,
  extra,
  canDraft,
  autoDraft,
  start,
}: {
  question: string;
  initial: string;
  editableQuestion?: boolean;
  onSave: (question: string, answer: string) => Promise<void>;
  onDelete?: () => Promise<void>;
  saveLabel?: string;
  /** The question is shown by the caller. */
  hideQuestion?: boolean;
  /** More buttons next to Save. */
  extra?: React.ReactNode;
  /** A docs site is imported: offer "Draft from docs". */
  canDraft?: boolean;
  /** With nothing written yet, draft from the docs by itself once the question has been open a moment. */
  autoDraft?: boolean;
  /** Text to start from that isn't saved yet (e.g. the copilot's answer, to keep or edit). */
  start?: string;
}) {
  const [q, setQ] = useState(question);
  const [a, setA] = useState(start ?? initial);
  const [state, setState] = useState<"idle" | "saving" | "saved" | string>("idle");
  const [drafting, setDrafting] = useState(false);
  const [draft, setDraft] = useState<Draft | null>(null);
  const applyDraft = (d: Draft) => {
    // Answers are saved and shown as plain text: drop markdown emphasis. The note "drafted from
    // the docs" compares with this plain text, so it shows until the answer is edited.
    const plain = d.answer.replace(/\*\*(.+?)\*\*/g, "$1").replace(/__(.+?)__/g, "$1");
    setDraft({ ...d, answer: plain });
    setA(plain);
  };
  const askDocs = async () => {
    setDrafting(true);
    setState("idle");
    try {
      const d = await api.draftAnswer(q.trim());
      if (!d) return;
      drafts.set(q.trim(), d);
      applyDraft(d);
    } catch (e) {
      setState(String(e));
    } finally {
      setDrafting(false);
    }
  };
  // Questions inbox: a draft is waiting when the question opens (one AI call per question, kept for
  // the session). Not while only passing through the list: after the question stays open a moment.
  useEffect(() => {
    if (!autoDraft || !canDraft || initial.trim()) return;
    const kept = drafts.get(question.trim());
    if (kept) return applyDraft(kept);
    const timer = window.setTimeout(askDocs, 700);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const dirty = q.trim() !== question || a.trim() !== initial.trim();
  const canSave = !!a.trim() && !!q.trim() && dirty && state !== "saving";
  const save = async () => {
    setState("saving");
    try {
      await onSave(q.trim(), a.trim());
      setState("saved");
    } catch (e) {
      setState(String(e));
    }
  };
  return (
    <div className="answer-editor">
      {editableQuestion ? (
        <input className="field" aria-label={t("Question")} value={q} onChange={(e) => setQ(e.target.value)} />
      ) : hideQuestion ? null : (
        <div className="row-label">{question}</div>
      )}
      <textarea
        className="field"
        rows={3}
        aria-label={t("Answer to: {question}", { question })}
        placeholder={t("Your answer")}
        value={a}
        onChange={(e) => {
          setA(e.target.value);
          setState("idle");
        }}
        onKeyDown={(e) => {
          // ⌘↩ saves, like sending a message.
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && canSave) {
            e.preventDefault();
            save();
          }
        }}
      />
      {draft && a.trim() === draft.answer.trim() && (
        <p className="hint-text draft-note">
          {t("Drafted from the docs")}{" "}
          {draft.sources.slice(0, 3).map(([title, u], i) => (
            <span key={u}>
              {i > 0 && " · "}
              <a
                href={u}
                onClick={(e) => {
                  e.preventDefault();
                  openUrl(u).catch(() => {});
                }}
              >
                {title}
              </a>
            </span>
          ))}
        </p>
      )}
      <div className="inline">
        <button
          className="btn primary"
          disabled={!canSave}
          onClick={save}
          title={t("Save (⌘↩)")}
        >
          {state === "saving" ? t("Saving…") : saveLabel}
        </button>
        {canDraft && (
          <button className="btn" onClick={askDocs} disabled={drafting}>
            <IconSpark width={14} height={14} /> {drafting ? t("Asking the docs… (about 20 s)") : t("Draft from docs")}
          </button>
        )}
        {onDelete && (
          <RemoveButton
            name={q.trim() || t("this answer")}
            title={t("Remove this answer?")}
            body={t("The copilot stops using it from your next call.")}
            onRemove={onDelete}
          />
        )}
        {extra}
        {state === "saved" && !dirty && <span className="ok-text">{t("Saved")}</span>}
        {state !== "idle" && state !== "saving" && state !== "saved" && <span className="error-text">{state}</span>}
      </div>
    </div>
  );
}

/** "Do you support SSO?" and "do you support sso" are the same question. */
export const sameQuestion = (a: string, b: string) => {
  const n = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
  return n(a) === n(b);
};

/** A question to open in the Questions inbox: its words, and the recording it came from. */
export type QuestionFocus = { question: string; recordingId?: string };

/**
 * Recording and recap: the questions the copilot couldn't answer, as a short list. Each opens in
 * the Questions inbox, where it's answered once for every call (with what you said on this call
 * filled in there). Answering here too would be the same job in two places.
 */
export function UnansweredQuestions({
  suggestions,
  recordingId,
  callAnswers,
  onOpenQuestion,
}: {
  suggestions: Suggestion[];
  recordingId: string;
  callAnswers?: CallAnswer[];
  onOpenQuestion?: (f: QuestionFocus) => void;
}) {
  const [learned, setLearned] = useState<LearnedAnswer[]>([]);
  useEffect(() => {
    api.listLearned().then(setLearned).catch(() => {});
  }, []);
  // One entry per question (the copilot can be asked the same thing twice).
  const seen = new Set<string>();
  const questions = suggestions
    .filter((s) => s.not_in_kb && s.question.trim())
    .map((s) => s.question.trim())
    .filter((q) => {
      const k = q.toLowerCase();
      if (seen.has(k)) return false;
      seen.add(k);
      return true;
    });
  if (questions.length === 0) return null;
  // The recap lists them in the same order; matched by the question, else by position.
  const said = (q: string, i: number) => (callAnswers?.find((c) => sameQuestion(c.question, q)) ?? callAnswers?.[i])?.answer ?? null;
  return (
    <section className="panel unanswered">
      <h2 className="group-title">{t("Not in your knowledge ({n})", { n: questions.length })}</h2>
      <div className="unanswered-links">
        {questions.map((q, i) => {
          const existing = learned.find((l) => sameQuestion(l.question, q));
          const onCall = said(q, i);
          return (
            <button key={q} className="row clickable unanswered-link" onClick={() => onOpenQuestion?.({ question: q, recordingId })}>
              <span className="row-text">
                <span className="row-label">{q}</span>
                <span className="row-desc">
                  {existing
                    ? t("Answered: “{answer}”", { answer: existing.answer })
                    : onCall
                      ? t("You said: “{answer}”", { answer: onCall })
                      : null}
                </span>
              </span>
              <span className="link-btn">{existing ? t("Edit") : t("Answer")} →</span>
            </button>
          );
        })}
      </div>
    </section>
  );
}

/** The Knowledge page: files, docs sites, battlecards and learned answers, all on this Mac. */
export function KnowledgeView() {
  const [summary, setSummary] = useState<KnowledgeSummary | null>(null);
  /** Settings didn't load: said, with a retry, not a blank page (audit F.7). */
  const [loadError, setLoadError] = useState<string | null>(null);
  const load = () =>
    api
      .getSettings()
      .then((s) => {
        setLoadError(null);
        setSummary(s.knowledge);
      })
      .catch((e) => setLoadError(String(e)));
  useEffect(() => {
    load();
  }, []);
  return (
    <div className="page">
      <header className="page-head">
        <h1 className="title">{t("Knowledge")}</h1>
      </header>
      {loadError && (
        <div className="banner" role="alert">
          <span>{t("Your knowledge couldn't be loaded ({error}).", { error: loadError })}</span>
          <button className="btn" onClick={load}>
            {t("Try again")}
          </button>
        </div>
      )}
      {!summary ? (
        !loadError && (
          <section className="group">
            <div className="group-body">
              <RowsLoading />
            </div>
          </section>
        )
      ) : (
        <>
          {summary.files.length > 0 && <TestQuestion />}
          <FilesSection summary={summary} onChange={load} />
          <DocsSites summary={summary} onChange={load} />
          <BattlecardsSection files={summary.files.filter((f) => !f.source)} />
          <LearnedAnswers onChange={load} />
          <GlossarySection />
        </>
      )}
    </div>
  );
}

const FILE_FORMATS = ["PDF", "Word", "Markdown", "TXT", "HTML"];
const FILE_ACCEPT = ".md,.markdown,.txt,.pdf,.docx,.html,.htm";

/** "Drop files or choose…": the button opens the picker of the drop zone around it. */
function DropPrompt({ primary }: { primary?: boolean }) {
  return (
    <div className="knowledge-add">
      <button className={primary ? "btn primary" : "btn"} onClick={pickFile}>
        <IconUpload width={16} height={16} /> {t("Drop files or choose…")}
      </button>
      <span className="fmt-tags">
        {FILE_FORMATS.map((f) => (
          <span key={f} className="fmt-tag">
            {f}
          </span>
        ))}
      </span>
    </div>
  );
}

/** Add files: one drop zone, converted to Markdown on the Mac (the welcome uses it too). */
export function AddKnowledgeFiles({ onAdded }: { onAdded?: () => void }) {
  const [msg, setMsg] = useState<Msg>(null);
  const [added, setAdded] = useState<string[]>([]);
  const add = async (name: string, base64: string) => {
    try {
      await api.addKnowledgeDocument(name, base64);
      setAdded((a) => [...a, name]);
      setMsg(null);
      onAdded?.();
    } catch (e) {
      setMsg({ ok: false, text: `${name}: ${e}` });
    }
  };
  return (
    <DropZone label={t("Add knowledge files")} onFile={add} multiple binary accept={FILE_ACCEPT}>
      <DropPrompt primary={added.length === 0} />
      {added.length > 0 && <p className="ok-text">{added.join(", ")}</p>}
      {msg && <p className="error-text">{msg.text}</p>}
    </DropZone>
  );
}

/** The knowledge files, each with what Apartee read and a remove button. */
function FilesSection({ summary, onChange }: { summary: KnowledgeSummary; onChange: () => void }) {
  const [msg, setMsg] = useState<Msg>(null);
  // Files imported from a docs site show under it.
  const files = summary.files.filter((f) => !f.source);
  const add = async (name: string, base64: string) => {
    try {
      await api.addKnowledgeDocument(name, base64);
      setMsg(null);
      onChange();
    } catch (e) {
      setMsg({ ok: false, text: `${name}: ${e}` });
    }
  };
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{t("Your files")}</h2>
        {files.length > 0 && <span className="col-count">{files.length}</span>}
      </div>
      <DropZone label={t("Add knowledge files")} onFile={add} multiple binary accept={FILE_ACCEPT} className={files.length ? "filled" : ""}>
        {files.length > 0 ? (
          <div className="group-body knowledge-files">
            {files.map((f) => (
              <FileCard
                key={f.id}
                id={f.id}
                name={f.file_name}
                sections={f.sections}
                onRemove={async () => {
                  await api.removeKnowledgeFile(f.id);
                  onChange();
                }}
              />
            ))}
            <DropPrompt />
            <StarterPacks onAdded={onChange} />
          </div>
        ) : (
          <div className="drop-empty">
            <DropPrompt primary />
            <TemplateHint summary={t("See an example")} template={COMPANY_TEMPLATE} />
            <StarterPacks onAdded={onChange} />
          </div>
        )}
      </DropZone>
      {msg && <p className={msg.ok ? "ok-text" : "error-text"}>{msg.text}</p>}
    </section>
  );
}

/** Docs sites imported as knowledge, with refresh. */
function DocsSites({ summary, onChange }: { summary: KnowledgeSummary; onChange: () => void }) {
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [msg, setMsg] = useState<Msg>(null);
  useEffect(() => subscribe([events.onDocsImportProgress(setProgress)]), []);
  const sources = summary.sources;

  const run = async (site: string) => {
    setBusy(site);
    setMsg(null);
    setProgress(null);
    try {
      const s = await api.importDocsSite(site);
      setMsg({
        ok: true,
        text:
          t("{title}: {pages} pages in {files} files.", { title: s.title, pages: s.pages, files: s.files }) +
          (s.skipped_api_pages ? ` ${t("{n} API reference pages skipped.", { n: s.skipped_api_pages })}` : ""),
      });
      setUrl("");
      onChange();
    } catch (e) {
      setMsg({ ok: false, text: String(e) });
    } finally {
      setBusy(null);
      setProgress(null);
    }
  };

  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{t("Websites and docs")}</h2>
        {sources.length > 0 && <span className="col-count">{sources.length}</span>}
      </div>
      <div className="group-body">
        {sources.map((s: DocSource) => {
          const filesOf = summary.files.filter((f) => f.source === s.url);
          return (
            <div key={s.url} className="file-card">
              <div className="file-icon" aria-hidden="true">
                <IconBook />
              </div>
              <div className="file-text">
                <div className="row-label">
                  {s.title} <span className="muted">· {s.url.replace("https://", "")}</span>
                </div>
                <div className="row-desc">
                  {t("{pages} pages · {files} files · updated {when}", { pages: s.pages, files: filesOf.length, when: formatRelative(s.imported_at) })}
                </div>
                {busy === s.url && <ImportProgress progress={progress} />}
              </div>
              <div className="inline">
                <button className="btn" onClick={() => run(s.url)} disabled={!!busy}>
                  {busy === s.url ? t("Refreshing…") : t("Refresh")}
                </button>
                <RemoveButton
                  name={s.title}
                  icon={<IconTrash />}
                  disabled={!!busy}
                  title={t("Remove {name}?", { name: s.title })}
                  body={t("The copilot stops using it from your next call.")}
                  onRemove={async () => {
                    await api.removeDocsSite(s.url);
                    onChange();
                  }}
                />
              </div>
            </div>
          );
        })}
        <form
          className="docs-import"
          onSubmit={(e) => {
            e.preventDefault();
            if (url.trim()) run(url.trim());
          }}
        >
          <input
            className="field"
            placeholder={t("Docs site or page, e.g. docs.example.com")}
            aria-label={t("Docs site address")}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            disabled={!!busy}
          />
          <button className="btn primary" type="submit" disabled={!url.trim() || !!busy}>
            {busy && !sources.some((s) => s.url === busy) ? t("Importing…") : t("Import")}
          </button>
        </form>
        {busy && !sources.some((s) => s.url === busy) && (
          <div className="docs-progress">
            <ImportProgress progress={progress} />
          </div>
        )}
        {msg && <p className={msg.ok ? "ok-text" : "error-text"}>{msg.text}</p>}
      </div>
    </section>
  );
}

function ImportProgress({ progress }: { progress: { done: number; total: number } | null }) {
  const pct = progress && progress.total ? Math.round((progress.done / progress.total) * 100) : 0;
  return (
    <div className="import-progress">
      <div className="progress" aria-hidden="true">
        <div style={{ width: `${pct}%` }} />
      </div>
      <span className="hint-text">{progress ? t("{done} / {total} pages", { done: progress.done, total: progress.total }) : t("Reading the page list…")}</span>
    </div>
  );
}

/** File names that hold battlecards: the same hints as the Mac's battlecards.rs. */
const BATTLECARD_HINTS = ["battlecard", "battle-card", "battle card", "competitor", "objection", "concurren"];

/** Which files hold battlecards, how many cards each, and what a battlecards file looks like. */
function BattlecardsSection({ files }: { files: { id: string; file_name: string; sections: number }[] }) {
  const cards = files.filter((f) => BATTLECARD_HINTS.some((h) => f.file_name.toLowerCase().includes(h)));
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{t("Battlecards")}</h2>
        {cards.length > 0 && <span className="col-count">{cards.reduce((n, f) => n + f.sections, 0)}</span>}
      </div>
      <div className="group-body">
        {cards.map((f) => (
          <div key={f.id} className="row compact">
            <div className="row-text">
              <div className="row-label">{f.file_name}</div>
              <div className="row-desc">{tp(f.sections, "{n} card", "{n} cards")}</div>
            </div>
          </div>
        ))}
        <div className="row-extra battlecards-help">
          {/* The one rule nobody can guess: the file's name makes it a battlecards file. */}
          {cards.length === 0 && <p className="row-desc">{t("Name a file “battlecards”, “competitor” or “objection”: each heading is a card.")}</p>}
          <TemplateHint summary={t("See an example")} template={BATTLECARD_TEMPLATE} />
        </div>
      </div>
    </section>
  );
}

/**
 * Test a question (answer accuracy audit, step 2): what the copilot would show on a call
 * if a prospect asked this, with the sections of the knowledge it read for it. The same
 * search, request and checks as on a call.
 */
function TestQuestion() {
  const [question, setQuestion] = useState("");
  const [busy, setBusy] = useState(false);
  const [trial, setTrial] = useState<Trial | null>(null);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    const q = question.trim();
    if (!q || busy) return;
    setBusy(true);
    setError(null);
    try {
      setTrial(await api.tryQuestion(q, savedCallLanguage()));
    } catch (e) {
      setTrial(null);
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Group title={t("Test a question")}>
      <form
        className="knowledge-add"
        onSubmit={(e) => {
          e.preventDefault();
          run();
        }}
      >
        <input
          className="field grow"
          value={question}
          onChange={(e) => setQuestion(e.target.value)}
          placeholder={t("What a prospect would ask")}
          aria-label={t("Test a question")}
          maxLength={300}
        />
        <button className="btn primary" type="submit" disabled={busy || !question.trim()}>
          {busy ? t("Answering…") : t("Test")}
        </button>
      </form>
      {error && <div className="row-extra error-text">{t(error)}</div>}
      {trial && !busy && (
        <div className="trial">
          {trial.card ? <SuggestionCard s={trial.card} compact /> : <p className="hint-text">{t("No card on a call: Apartee doesn't hear a question to answer here.")}</p>}
          {trial.sent.length > 0 && (
            <details className="template">
              <summary>{tp(trial.sent.length, "{n} section read", "{n} sections read")}</summary>
              <ul className="trial-sent">
                {trial.sent.map((title) => (
                  <li key={title}>{title}</li>
                ))}
              </ul>
            </details>
          )}
          {trial.whole && <p className="hint-text">{t("All your knowledge was read.")}</p>}
        </div>
      )}
    </Group>
  );
}

/** One knowledge file, and on a click what Apartee read in it. */
function FileCard({ id, name, sections, onRemove }: { id: string; name: string; sections: number; onRemove: () => Promise<void> }) {
  const [open, setOpen] = useState(false);
  const [read, setRead] = useState<FileText | null | undefined>(undefined);
  const toggle = async () => {
    setOpen((o) => !o);
    if (read === undefined) setRead(await api.knowledgeFileText(id).catch(() => null));
  };
  return (
    <div className="file-card">
      <div className="file-icon" aria-hidden="true">
        <IconFile />
      </div>
      <div className="file-text">
        <div className="row-label">{name}</div>
        <div className="row-desc">
          {tp(sections, "{n} section", "{n} sections")}
          {" · "}
          <button className="link-btn" onClick={toggle} aria-expanded={open}>
            {open ? t("Hide") : t("What Apartee read")}
          </button>
        </div>
        {open && read === null && <p className="hint-text">{t("This file can't be shown.")}</p>}
        {open && read && (
          <>
            {read.empty_pages.length > 0 && (
              <p className="error-text">{t("No text on page {list}: pictures of pages can't be read.", { list: read.empty_pages.join(", ") })}</p>
            )}
            <pre className="file-read" tabIndex={0}>
              {read.text}
              {read.chars > read.text.length ? "\n…" : ""}
            </pre>
          </>
        )}
      </div>
      <RemoveButton name={name} icon={<IconTrash />} title={t("Remove {name}?", { name })} body={t("The copilot stops using it from your next call.")} onRemove={onRemove} />
    </div>
  );
}

/** Starter packs (build plan, card 10.4): ready-made files to edit. */
export function StarterPacks({ onAdded }: { onAdded?: () => void }) {
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const add = async (pack: "objections" | "email") => {
    setBusy(pack);
    setMsg(null);
    try {
      const r = await api.addStarterPack(pack);
      setMsg({ ok: true, text: r && t("Added") });
      onAdded?.();
    } catch (e) {
      setMsg({ ok: false, text: String(e) });
    } finally {
      setBusy(null);
    }
  };
  return (
    <div className="knowledge-add starter-packs">
      <span className="hint-text">{t("Starter packs:")}</span>
      <button className="btn" disabled={busy !== null} onClick={() => add("objections")}>
        <IconPlus width={14} height={14} /> {t("Objection battlecards")}
      </button>
      <button className="btn" disabled={busy !== null} onClick={() => add("email")}>
        <IconPlus width={14} height={14} /> {t("Follow-up email structure")}
      </button>
      {msg && <p className={msg.ok ? "ok-text" : "error-text"}>{msg.text}</p>}
    </div>
  );
}
