import { useState, type ReactNode } from "react";
import { api, type FeedbackReason, type SourcePassage, type Suggestion } from "./api";
import { useAnswerView } from "./answerView";
import { IconAlert, IconBack, IconChevron, IconCopy, IconFile, IconThumbDown, IconThumbUp, IconX } from "./icons";
import { t } from "./i18n";
import { formatDate } from "./format";
import { useCopied } from "./ui";

/**
 * The answer card, shared by the copilot window, the live view and a saved
 * recording. One visual rule (build plan, card 3.3): a red outline whenever
 * the knowledge doesn't back what's shown ("Not in your knowledge", or "Not
 * confirmed in your file"). Thumbs up / down (card 3.1) and a clickable source that
 * shows the passage and opens the page (card 3.2).
 *
 * The Spoken style (the default) puts the sentence to say first, large, and
 * folds the facts, the source and an ordinary "not confirmed" into Details: the
 * red line stays only on prices, security, the roadmap and legal terms. The
 * Bullets style is the earlier card (Settings → Answers → Answer style).
 */
export function SuggestionCard({
  s,
  onDismiss,
  compact,
  dismissText,
  projectId,
  recordingId,
  nav,
  glance,
  rate,
}: {
  s: Suggestion;
  onDismiss?: () => void;
  compact?: boolean;
  /** Show the dismiss action as a labelled button (e.g. "Done") instead of an ✕. */
  dismissText?: string;
  /** A saved recording's card (ratings go to it); none: the recording in progress. */
  projectId?: string;
  recordingId?: string;
  /** "‹ 2 of 4 ›" between answers (card 3.4): 1 is the newest. */
  nav?: { position: number; total: number; older: () => void; newer: () => void };
  /** The floating copilot, read at a glance: no rating and no "I know this", only Copy and Done. */
  glance?: boolean;
  /** A made-up card (Settings' preview). Nothing depends on it any more. */
  sample?: boolean;
  /** Ratings go here instead of to a recording (the onboarding's dry run): a local card can be rated then. */
  rate?: RateFn;
}) {
  // A quick prompt that found nothing: one short line, not an answer.
  const note = !!(s as NoteSuggestion).note;
  const [copied, markCopied] = useCopied();
  const spoken = useAnswerView() === "spoken";
  // A short saved answer shows word for word, in both styles: the expert's words, not the AI's.
  const exact = s.approved?.text?.trim() || null;
  const say = exact ?? (spoken ? s.say?.trim() || null : null);
  const copy = async () => {
    try {
      const lines = say ? [say, ...(s.code ? ["", s.code] : [])] : [s.question, ...s.bullets.map((b) => `- ${b}`), ...(s.code ? ["", s.code] : [])];
      if (s.check && !say) lines.push(t("(Not confirmed: {check})", { check: s.check }));
      const text = lines.join("\n");
      await api.copyText(text).catch(() => navigator.clipboard.writeText(text));
      markCopied();
    } catch {
      /* clipboard unavailable */
    }
  };
  // Spoken: the red outline only where a wrong answer costs most; the rest is said in the SAY line.
  const loudCheck = !!s.check && (!spoken || !!s.sensitive);
  const flagged = spoken ? loudCheck : s.not_in_kb || !!s.check;
  // A question the rep knows: one line until they open it (mastery).
  const [opened, setOpened] = useState(false);
  const [knownMsg, setKnownMsg] = useState<string | null>(null);
  // Not in the floating copilot (read at a glance): on the saved call and in the main window.
  const canKnow = !glance && s.done && !s.local && !s.not_in_kb && !s.on_demand && !s.check && !s.quiet;
  const iKnow = async () => {
    const ok = await api.markKnown(s.question, s.bullets.join(" ")).catch(() => false);
    if (ok && onDismiss) onDismiss();
    else if (ok) setKnownMsg(t("Saved"));
    else setKnownMsg(t("Prices, security, roadmap and legal answers always show."));
  };
  // ‹ › between answers, on every card, "Not in your knowledge" ones too (audit F.5).
  const navEl = nav && nav.total > 1 && (
              <span className="answer-nav" role="group" aria-label={t("Answers")}>
                <button className="btn quiet icon-sm" onClick={nav.older} disabled={nav.position >= nav.total} aria-label={t("Earlier answer")} title={t("Earlier answer (⌃⇧←)")}>
                  <IconBack width={14} height={14} />
                </button>
                <span className="tabular">
                  {nav.position}/{nav.total}
                </span>
                <button className="btn quiet icon-sm" onClick={nav.newer} disabled={nav.position <= 1} aria-label={t("Later answer")} title={t("Later answer (⌃⇧→)")}>
                  <IconChevron width={14} height={14} />
                </button>
              </span>
  );
  if (s.quiet && !compact && !opened)
    return (
      <article className="suggestion quiet-card">
        <div className="question-row">
          <span className="quiet-tag">{t("You know this")}</span>
          <p className="question clamp-1">{s.question}</p>
          {navEl}
        </div>
        <footer className="suggestion-foot">
          <span className="spacer" />
          <button className="btn" onClick={() => setOpened(true)}>
            {t("Show")}
          </button>
          {onDismiss && (
            <button className="btn quiet icon-sm" onClick={onDismiss} aria-label={t("Close")}>
              <IconX width={14} height={14} />
            </button>
          )}
        </footer>
      </article>
    );
  return (
    // Not a live region: it would be read again at every streamed word. A finished answer is
    // announced once, below (audit F.5).
    <article className={`suggestion${s.not_in_kb && !spoken ? " missing" : ""}${flagged ? " flagged" : ""}${compact ? " compact" : ""}`}>
      <span className="sr-only" aria-live="polite">
        {s.done ? (say ? [s.question, say].join(". ") : s.not_in_kb ? t("Not in your knowledge: {question}", { question: s.question }) : [s.question, ...s.bullets].join(". ")) : ""}
      </span>
      {note ? (
        <>
          <div className="question-row">
            <p className="question">{s.question}</p>
            {navEl}
          </div>
          <p className="card-note">{s.bullets[0]}</p>
        </>
      ) : spoken || exact ? (
        <SpokenBody s={s} say={say} loudCheck={loudCheck} compact={compact} navEl={navEl} exact={!!exact} />
      ) : (
        <>
          {s.not_in_kb ? (
            <>
              <div className="question-row">
                <p className="question">{s.question}</p>
                {navEl}
              </div>
              <p className="not-in-kb">{t("Offer to follow up")}</p>
              <p className="kb-tag">{t("Not in your knowledge")}</p>
            </>
          ) : (
            <>
              {s.held && !compact && <p className="kb-tag">{t("Not shown during the call")}</p>}
              {s.changed && !compact && (
                <p className="check-warning" role="note">
                  <IconAlert width={14} height={14} /> {t("Changed since you learned it")}
                </p>
              )}
              <div className="question-row">
                <p className="question">{s.question}</p>
                {navEl}
              </div>
              <TrustMark s={s} />
              <ul className="bullets">
                {s.bullets.map((b, i) => (
                  <li key={i}>{b}</li>
                ))}
              </ul>
              {s.code && <CodeBlock code={s.code} />}
              {s.code_removed && <p className="hint-text code-removed">{t("Snippet left out: not in your docs.")}</p>}
              {s.numbers_removed && <p className="hint-text code-removed">{t("A figure was left out: not in your docs.")}</p>}
      {s.unsourced_removed && <p className="hint-text code-removed">{t("A point was left out: no source in your docs.")}</p>}
            </>
          )}
          {s.check && (
            <p className="check-warning" role="note">
              <IconAlert width={14} height={14} /> {t("Not confirmed: {check}", { check: s.check })}
            </p>
          )}
          {s.source && <SourceLine source={s.source} verified={s.source_verified} />}
        </>
      )}
      <CheckNote s={s} />
      <footer className="suggestion-foot">
        {!s.done && <span className="hint-text">{t("writing…")}</span>}
        {s.done && (!s.local || rate) && !glance && <Rating s={s} projectId={projectId} recordingId={recordingId} rate={rate} />}
        <span className="spacer" />
        {canKnow && (
          <button className="btn quiet" onClick={iKnow} title={t("Show it as one line from now on")}>
            {t("I know this")}
          </button>
        )}
        {(!s.not_in_kb || !!say) && (
          <button className="btn" onClick={copy}>
            <IconCopy width={14} height={14} /> {copied ? t("Copied") : t("Copy")}
          </button>
        )}
        {onDismiss &&
          (dismissText ? (
            <button className="btn done" onClick={onDismiss}>
              {dismissText}
            </button>
          ) : (
            <button className="btn quiet icon-sm" onClick={onDismiss} aria-label={t("Close")}>
              <IconX width={14} height={14} />
            </button>
          ))}
      </footer>
      {knownMsg && <p className="hint-text">{knownMsg}</p>}
    </article>
  );
}

/**
 * The Spoken style's body: the sentence to say, large; the facts, an ordinary
 * "not confirmed" and the source folded into Details. Without a SAY line (an
 * older card) the bullets show as before, with the check said quietly.
 */
function SpokenBody({
  s,
  say,
  loudCheck,
  compact,
  navEl,
  exact,
}: {
  s: Suggestion;
  say: string | null;
  loudCheck: boolean;
  compact?: boolean;
  navEl: ReactNode;
  /** `say` is a saved answer word for word: the AI's own points aren't shown beside it. */
  exact?: boolean;
}) {
  const bullets = exact ? [] : s.bullets;
  const question = (
    <div className="question-row">
      <p className="question">{s.question}</p>
      {navEl}
    </div>
  );
  const warning = loudCheck && s.check && (
    <p className="check-warning" role="note">
      <IconAlert width={14} height={14} /> {t("Not confirmed: {check}", { check: s.check })}
    </p>
  );
  const quietCheck = !loudCheck && s.check && <p className="hint-text quiet-check">{t("Not confirmed: {check}", { check: s.check })}</p>;
  const source = s.source && <SourceLine source={s.source} verified={s.source_verified} />;
  if (s.not_in_kb)
    return (
      <>
        {question}
        {say ? <p className="say">{say}</p> : <p className="not-in-kb">{t("Offer to follow up")}</p>}
        <p className="kb-tag">{t("Not in your knowledge")}</p>
      </>
    );
  return (
    <>
      {s.held && !compact && <p className="kb-tag">{t("Not shown during the call")}</p>}
      {s.changed && !compact && (
        <p className="check-warning" role="note">
          <IconAlert width={14} height={14} /> {t("Changed since you learned it")}
        </p>
      )}
      {question}
      <TrustMark s={s} />
      {say ? (
        <p className="say">{say}</p>
      ) : (
        <ul className="bullets">
          {s.bullets.map((b, i) => (
            <li key={i}>{b}</li>
          ))}
        </ul>
      )}
      {s.code && <CodeBlock code={s.code} />}
      {s.code_removed && <p className="hint-text code-removed">{t("Snippet left out: not in your docs.")}</p>}
      {s.numbers_removed && <p className="hint-text code-removed">{t("A figure was left out: not in your docs.")}</p>}
      {s.unsourced_removed && <p className="hint-text code-removed">{t("A point was left out: no source in your docs.")}</p>}
      {warning}
      {say ? (
        (bullets.length > 0 || quietCheck || source) && (
          <details className="facts">
            <summary>{t("Details")}</summary>
            {bullets.length > 0 && (
              <ul className="bullets small">
                {bullets.map((b, i) => (
                  <li key={i}>{b}</li>
                ))}
              </ul>
            )}
            {quietCheck}
            {source}
          </details>
        )
      ) : (
        <>
          {quietCheck}
          {source}
        </>
      )}
    </>
  );
}

/**
 * How far to trust the card, at a glance (answer accuracy audit, step 3): a saved
 * answer, from the docs, not confirmed, or without a source. Shown once the answer
 * is finished; "Not in your knowledge" has its own tag.
 */
function TrustMark({ s }: { s: Suggestion }) {
  if (!s.done || s.not_in_kb || s.local) return null;
  const when = s.approved?.at ? formatDate(s.approved.at) : "";
  if (s.approved)
    return (
      <p className="trust ok" title={when}>
        {t("Your saved answer")}
        {when && <span className="trust-when"> · {when}</span>}
      </p>
    );
  if (s.check) return <p className="trust warn">{t("Not confirmed")}</p>;
  if (s.source && s.source_verified) return <p className="trust">{t("From your docs")}</p>;
  return (
    <p className="trust warn">
      <IconAlert width={12} height={12} /> {t("No source")}
    </p>
  );
}

/**
 * What the check after the call found on this card (answer accuracy audit, step 4):
 * nothing when the docs back it; what they say instead when they contradict it or held
 * the answer; the statements not found when it says more than the docs.
 */
function CheckNote({ s }: { s: Suggestion }) {
  const c = s.checked;
  if (!c || c.grade === "backed") return null;
  if (c.grade === "partly")
    return c.not_backed?.length ? <p className="hint-text check-note">{t("Not found in your docs: {list}", { list: c.not_backed.join(" · ") })}</p> : null;
  return (
    <p className="check-warning check-note" role="note">
      <IconAlert width={14} height={14} />
      <span>
        {c.grade === "missed" ? t("It was in your docs") : t("Your docs say otherwise")}
        {c.says ? `: ${c.says}` : ""}
        {c.section && <span className="check-section"> ({c.section})</span>}
      </span>
    </p>
  );
}

/** A command or config copied from the knowledge (card 3.7): as is, scrollable, with its own Copy. */
function CodeBlock({ code }: { code: string }) {
  const [copied, markCopied] = useCopied();
  return (
    // Copy above the code, not over its first line; long lines wrap (audit F.5).
    <div className="code-block">
      <button
        className="btn code-copy"
        onClick={async () => {
          await api.copyText(code).catch(() => navigator.clipboard.writeText(code));
          markCopied();
        }}
      >
        <IconCopy width={12} height={12} /> {copied ? t("Copied") : t("Copy")}
      </button>
      <pre>
        <code>{code}</code>
      </pre>
    </div>
  );
}

/** "Source: integrations.pdf, page 4 ↗": shows the passage, and opens the page (card 3.2). */
function SourceLine({ source, verified }: { source: string; verified: boolean }) {
  const [open, setOpen] = useState(false);
  const [passage, setPassage] = useState<SourcePassage | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  if (!verified) return <p className="source unverified">{t("Source not found: {source}", { source })}</p>;
  const toggle = async () => {
    setOpen((o) => !o);
    if (passage === undefined) setPassage(await api.sourcePassage(source).catch(() => null));
  };
  return (
    <div className="source-block">
      <button className="source source-link" onClick={toggle} aria-expanded={open} aria-label={t("Source: {source}", { source })}>
        {/* It opens the passage here, not a page: an open/close arrow, not ↗ (audit F.5). */}
        <IconFile width={12} height={12} className="source-icon" /> {source} <IconChevron width={12} height={12} className={`chev ${open ? "up" : "down"}`} />
      </button>
      {open && passage === null && <p className="source-passage hint-text">{t("No longer in your knowledge")}</p>}
      {open && passage && (
        <div className="source-passage">
          <p className="source-file">
            {passage.saved
              ? t("Your saved answer")
              : passage.page
                ? t("{file}, page {page}", { file: passage.file_name, page: passage.page })
                : passage.file_name}
            {passage.at ? ` · ${formatDate(passage.at)}` : ""}
          </p>
          {passage.text && <p className="source-text">{passage.text}</p>}
          {passage.can_open && (
            <button
              className="btn"
              onClick={() =>
                api
                  .openSource(source)
                  .then(() => setError(null))
                  .catch((e) => setError(t(String(e))))
              }
            >
              {passage.url ? t("Open the page ↗") : t("Open the file ↗")}
            </button>
          )}
          {error && <p className="error-text">{error}</p>}
        </div>
      )}
    </div>
  );
}

const ANSWER_REASONS: [FeedbackReason, string][] = [
  ["wrong", "Wrong"],
  ["not_in_docs", "Not in our docs"],
  ["too_long", "Too long"],
];
const MISSING_REASONS: [FeedbackReason, string][] = [
  ["in_docs", "It's in our docs"],
  ["needed", "We need this answer"],
];

/** Thumbs up / down, and for thumbs down one tap on why (card 3.1). */
type RateFn = (rating: "up" | "down" | "none", reason: FeedbackReason | null) => Promise<Suggestion>;

function Rating({ s, projectId, recordingId, rate: rateWith }: { s: Suggestion; projectId?: string; recordingId?: string; rate?: RateFn }) {
  const [feedback, setFeedback] = useState(s.feedback ?? null);
  const [asking, setAsking] = useState(false);
  const rate = async (rating: "up" | "down" | "none", reason: FeedbackReason | null) => {
    setAsking(false);
    try {
      const saved = rateWith ? await rateWith(rating, reason) : await api.rateAnswer(s.id, rating, reason, projectId, recordingId);
      setFeedback(saved.feedback ?? null);
    } catch {
      /* the card stays as it was */
    }
  };
  const reasons = s.not_in_kb ? MISSING_REASONS : ANSWER_REASONS;
  if (asking)
    return (
      <span className="rating-reasons" role="group" aria-label={t("What was wrong?")}>
        {reasons.map(([r, label]) => (
          <button key={r} className="btn chip-btn" onClick={() => rate("down", r)}>
            {t(label)}
          </button>
        ))}
        {/* Cancels: nothing is saved (audit F.5: it used to save a thumbs down). */}
        <button className="btn quiet icon-sm" onClick={() => setAsking(false)} aria-label={t("Cancel")}>
          <IconX width={12} height={12} />
        </button>
      </span>
    );
  return (
    <span className="rating" role="group" aria-label={t("Rate this answer")}>
      <button
        className={`btn quiet icon-sm${feedback?.rating === "up" ? " on" : ""}`}
        // Pressed again: the rating is taken back (audit F.5).
        onClick={() => rate(feedback?.rating === "up" ? "none" : "up", null)}
        aria-label={t("Helpful")}
        aria-pressed={feedback?.rating === "up"}
        title={t("Helpful")}
      >
        <IconThumbUp width={14} height={14} />
      </button>
      <button
        className={`btn quiet icon-sm${feedback?.rating === "down" ? " on" : ""}`}
        onClick={() => (feedback?.rating === "down" ? rate("none", null) : setAsking(true))}
        aria-label={t("Not helpful")}
        aria-pressed={feedback?.rating === "down"}
        title={t("Not helpful")}
      >
        <IconThumbDown width={14} height={14} />
      </button>
    </span>
  );
}

/** A local card that is one short line ("Nothing agreed yet"), not an answer: see Ask.tsx. */
export type NoteSuggestion = Suggestion & { note?: boolean };

/** Keep the newest suggestion on top and the five before it. */
export function pushSuggestion(prev: Suggestion[], s: Suggestion): Suggestion[] {
  const rest = prev.filter((x) => x.id !== s.id);
  return [s, ...rest].slice(0, 6);
}
