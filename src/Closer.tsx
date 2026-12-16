import { useEffect, useRef, useState } from "react";
import { api, type CloserItem, type CloserView } from "./api";
import { IconAlert, IconCheck, IconCopy, IconFile, IconSpark } from "./icons";
import { t, tp } from "./i18n";

/** What the Mac refused, in the app's language. */
function errorText(e: unknown): string {
  const s = String(e);
  if (s === "closer:empty") return t("Tick at least one answer.");
  if (s === "closer:too_many") return t("30 answers at most. Untick some.");
  if (s === "closer:too_long") return t("An answer is over 2,000 characters. Shorten it.");
  return s;
}

/**
 * The recap's "Answers for the prospect": the call's questions that deserve a written answer,
 * each with a draft to check, copied as one text or put in the follow-up email.
 * Only ticked questions with an answer are copied.
 */
export function AnswersForClient({
  projectId,
  recordingId,
  recapAt,
  linkInEmail,
  onAddToEmail,
}: {
  projectId: string;
  recordingId: string;
  /** When the recap was written: a rewrite can bring what was said on the call. */
  recapAt: number;
  linkInEmail: (text: string) => boolean;
  onAddToEmail: (text: string) => void;
}) {
  const [view, setView] = useState<CloserView | null>(null);
  const [busy, setBusy] = useState<"copy" | "email" | null>(null);
  const [drafting, setDrafting] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [lastText, setLastText] = useState<string | null>(null);

  // What the rep writes and ticks is saved a moment after the last change, and on leaving.
  const pending = useRef<{ items: CloserItem[]; intro: string } | null>(null);
  const timer = useRef<number | undefined>(undefined);
  /** The last save failed: said under the answers, until a later save works. */
  const [saveError, setSaveError] = useState<string | null>(null);
  const flush = () => {
    window.clearTimeout(timer.current);
    const p = pending.current;
    pending.current = null;
    return p
      ? api
          .closerSave(projectId, recordingId, p.items, p.intro)
          .then(() => setSaveError(null))
          .catch((e) => setSaveError(String(e)))
      : Promise.resolve();
  };
  const change = (next: CloserView) => {
    setView(next);
    setNote(null);
    pending.current = { items: next.items, intro: next.intro };
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(flush, 600);
  };

  useEffect(() => {
    let live = true;
    flush()
      .then(() => api.closerGet(projectId, recordingId))
      .then((v) => live && setView(v))
      .catch(() => {});
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, recordingId, recapAt]);
  useEffect(
    () => () => {
      flush();
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [projectId, recordingId],
  );

  if (!view || view.items.length === 0) return null;

  const setItem = (id: string, patch: Partial<CloserItem>) => change({ ...view, items: view.items.map((i) => (i.id === id ? { ...i, ...patch } : i)) });
  const ticked = view.items.filter((i) => i.include && i.answer.trim()).length;

  const draft = async (item: CloserItem) => {
    setDrafting((d) => [...d, item.id]);
    setError(null);
    try {
      const d = await api.closerDraft(projectId, recordingId, item.question);
      // The latest list: other answers may have been typed meanwhile.
      setView((now) => {
        if (!now) return now;
        const items = now.items.map((i) =>
          i.id === item.id && !i.answer.trim()
            ? { ...i, answer: d.answer, source: d.source, origin: d.not_in_knowledge ? i.origin : ("knowledge" as const), not_in_knowledge: d.not_in_knowledge, check: d.check, edited: false }
            : i,
        );
        pending.current = { items, intro: now.intro };
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(flush, 600);
        return { ...now, items };
      });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setDrafting((d) => d.filter((x) => x !== item.id));
    }
  };

  /** The ticked answers as one text: to the clipboard, or into the follow-up email. */
  const finish = async (where: "copy" | "email") => {
    setBusy(where);
    setError(null);
    setNote(null);
    // Copying saves what's on screen itself.
    window.clearTimeout(timer.current);
    pending.current = null;
    try {
      const v = await api.closerCopy(projectId, recordingId, view.items, view.intro);
      setView(v);
      const text = v.text ?? "";
      if (where === "copy") await api.copyText(text);
      else onAddToEmail(text);
      setLastText(text);
      const done = where === "copy" ? t("Copied.") : t("In the email.");
      setNote(v.learned > 0 ? `${done} ${tp(v.learned, "{n} answer saved.", "{n} answers saved.")}` : done);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="panel recap-card closer" aria-labelledby="closer-title">
      <header className="recap-head">
        <h2 className="group-title" id="closer-title">
          {t("Answers for the prospect")}
        </h2>
        {/* How many are ticked, as a number. */}
        <span className="inline hint-text">
          <span className="count-tag" aria-label={t("{n} of {total}", { n: ticked, total: view.items.length })}>
            {ticked}/{view.items.length}
          </span>
        </span>
      </header>

      <div className="closer-items">
        {view.items.map((i) => {
          const has = i.answer.trim().length > 0;
          const isDrafting = drafting.includes(i.id);
          return (
            <div key={i.id} className="closer-item">
              <label className="closer-q tick">
                <input type="checkbox" aria-label={t("Include")} checked={i.include && has} disabled={!has} onChange={(e) => setItem(i.id, { include: e.target.checked })} />
                <span className="row-label">{i.question}</span>
              </label>
              <textarea
                className="field closer-answer"
                aria-label={t("Answer to “{question}”", { question: i.question })}
                placeholder={t("Answer")}
                value={i.answer}
                rows={3}
                onChange={(e) => setItem(i.id, { answer: e.target.value, edited: true })}
              />
              <div className="closer-meta hint-text">
                {has && !i.edited && i.origin === "saved" && <span>{t("Your saved answer")}</span>}
                {has && !i.edited && i.origin === "call" && <span>{t("From the call")}</span>}
                {has && i.source && (
                  <span className="label-icon">
                    <IconFile width={12} height={12} /> {i.source}
                  </span>
                )}
                {has && i.check && (
                  <span className="closer-check">
                    <IconAlert width={12} height={12} /> {t("Not confirmed: {check}", { check: i.check })}
                  </span>
                )}
                {has && i.answer.trim().length > 2000 && <span className="error-text">{t("An answer is over 2,000 characters. Shorten it.")}</span>}
                {!has && i.not_in_knowledge && <span className="closer-none">{t("Not in your knowledge")}</span>}
                {!has && (
                  <button className="btn small-btn" onClick={() => draft(i)} disabled={isDrafting}>
                    <IconSpark width={14} height={14} /> {isDrafting ? t("Drafting…") : t("Draft")}
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>

      <input
        className="field closer-intro"
        aria-label={t("Opening line (optional)")}
        placeholder={t("Opening line (optional)")}
        value={view.intro}
        maxLength={600}
        onChange={(e) => change({ ...view, intro: e.target.value })}
      />

      <div className="closer-publish">
        <div className="inline">
          <button className="btn primary" onClick={() => finish("email")} disabled={busy !== null || ticked === 0}>
            {lastText && linkInEmail(lastText) ? (
              <>
                <IconCheck width={14} height={14} /> {t("In the email")}
              </>
            ) : (
              t("Add to email")
            )}
          </button>
          <button className="btn" onClick={() => finish("copy")} disabled={busy !== null || ticked === 0}>
            <IconCopy width={14} height={14} /> {t("Copy")}
          </button>
        </div>
      </div>
      {saveError && (
        <p className="error-text" role="alert">
          {t("Not saved: {error}", { error: saveError })}
        </p>
      )}
      {note && (
        <p className="ok-text" role="status">
          {note}
        </p>
      )}
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
