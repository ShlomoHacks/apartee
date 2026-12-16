// "Ask anything" (build plan, list 5): the copilot's ask box (5.2), the quick
// prompts (5.3), and the answers with links to the transcript, for one saved
// call (5.4) or every call (5.5). One grounded engine behind all of them
// (ask.rs): knowledge and the matching transcript lines, never a guess.
import { useEffect, useRef, useState } from "react";
import { api, AskAnswer, events, LineRef, QuickLane, QuickResult, subscribe, Suggestion } from "./api";
import { formatClock, formatDate } from "./format";
import { SuggestionCard, type NoteSuggestion } from "./SuggestionCard";
import { copilotMessage, t, tp } from "./i18n";

export const LANES: QuickLane[] = ["ask_next", "answer_again", "concern", "competitive", "next_steps", "how_going"];
const DEFAULT_FIRST: QuickLane[] = ["ask_next", "answer_again", "concern"];

export function laneLabel(l: QuickLane): string {
  return {
    ask_next: t("Ask next"),
    answer_again: t("Answer again"),
    concern: t("Handle concern"),
    competitive: t("Competitive angle"),
    next_steps: t("Next steps"),
    how_going: t("Call so far"),
  }[l];
}

let localIds = 9e15;

/** A local card (no AI, not saved): a quick prompt's checklist or facts. */
function localCard(question: string, bullets: string[]): Suggestion {
  return { id: localIds++, question, bullets, source: null, source_verified: false, not_in_kb: false, done: true, latency_ms: 0, on_demand: true, check: null, local: true };
}

/** The local results of a quick prompt, worded here; AI answers and battlecards arrive by themselves. */
function cardFor(lane: QuickLane, r: QuickResult): Suggestion | null {
  if (r.kind === "checklist") return localCard(laneLabel(lane), r.items);
  if (r.kind === "facts") {
    const bullets = [
      r.me_share !== null ? t("You {pct}%, prospect {other}%", { pct: r.me_share, other: 100 - r.me_share }) : null,
      r.client_questions > 0
        ? tp(r.client_questions, "{n} prospect question", "{n} prospect questions") +
          (r.not_in_knowledge > 0 ? t(", {n} not in your knowledge", { n: r.not_in_knowledge }) : "")
        : t("No prospect question yet"),
      r.checklist_total > 0
        ? t("Checklist {done} of {total}", { done: r.checklist_done, total: r.checklist_total }) +
          (r.required_left > 0 ? " · " + tp(r.required_left, "{n} required left", "{n} required left") : "")
        : null,
      t("{n} min in", { n: r.minutes }),
    ].filter((b): b is string => !!b);
    return localCard(laneLabel(lane), bullets);
  }
  // Why there's nothing, for this lane, instead of a bare "Not in your knowledge".
  // One short line, not an answer-size sentence (SuggestionCard draws a note small).
  if (r.kind === "nothing") return { ...localCard(laneLabel(lane), [nothingFor(lane, r.reason)]), note: true } as NoteSuggestion;
  return null;
}

function nothingFor(lane: QuickLane, reason: "quiet" | "not_in_knowledge"): string {
  if (reason === "quiet") return lane === "competitive" ? t("No competitor named lately") : t("No concern raised lately");
  switch (lane) {
    case "ask_next":
      return t("Nothing to suggest yet");
    case "concern":
      // What to say, so it stays.
      return t("Not in your knowledge: offer to follow up");
    case "competitive":
      return t("No matching battlecard");
    case "next_steps":
      return t("Nothing agreed yet");
    default:
      return t("Nothing to go on yet");
  }
}

/** The three lanes shown first, then the others. */
function useLaneOrder(): QuickLane[] {
  return [...DEFAULT_FIRST, ...LANES.filter((l) => !DEFAULT_FIRST.includes(l))];
}

/** Quick prompts and the ask box, under the copilot's card (cards 5.2, 5.3). */
export function CopilotAsk({ onLocal, disabled }: { onLocal: (s: Suggestion) => void; disabled?: boolean }) {
  const order = useLaneOrder();
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [question, setQuestion] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => subscribe([events.onAskFocus(() => input.current?.focus())]), []);
  // Call → Quick prompts in the menu at the top of the screen.
  const runRef = useRef<(lane: QuickLane) => void>(() => {});
  useEffect(() => subscribe([events.onMenuQuickPrompt((lane) => runRef.current(lane))]), []);

  const run = async (lane: QuickLane) => {
    setBusy(lane);
    setError(null);
    setMore(false);
    try {
      const card = cardFor(lane, await api.quickPrompt(lane));
      if (card) onLocal(card);
    } catch (e) {
      setError(copilotMessage(String(e)));
    } finally {
      setBusy(null);
    }
  };
  const ask = async () => {
    const q = question.trim();
    if (!q) return;
    setBusy("ask");
    setError(null);
    try {
      await api.ask(q, "live"); // the answer arrives as a card
      setQuestion("");
    } catch (e) {
      setError(copilotMessage(String(e)));
    } finally {
      setBusy(null);
    }
  };
  runRef.current = (lane) => {
    if (!disabled && busy === null) run(lane);
  };
  const shown = more ? order : order.slice(0, 3);
  return (
    <div className="copilot-ask">
      <div className="quick-row" role="group" aria-label={t("Quick prompts")}>
        {shown.map((l) => (
          <button key={l} className="btn chip-btn" disabled={disabled || busy !== null} onClick={() => run(l)}>
            {busy === l ? "…" : laneLabel(l)}
          </button>
        ))}
        <button className="btn quiet chip-btn" onClick={() => setMore((m) => !m)} aria-expanded={more}>
          {more ? t("Less") : t("More")}
        </button>
      </div>
      <form
        className="ask-field"
        onSubmit={(e) => {
          e.preventDefault();
          ask();
        }}
      >
        <input
          ref={input}
          className="field"
          value={question}
          disabled={disabled}
          onChange={(e) => setQuestion(e.target.value)}
          placeholder={t("Ask about this call")}
          aria-label={t("Ask about this call")}
        />
        {busy === "ask" ? <span className="hint-text">{t("Asking…")}</span> : <kbd>⌃⇧A</kbd>}
      </form>
      {error && <p className="hud-hint error-text">{error}</p>}
    </div>
  );
}

/** An ask answer as a card, with links to the moments it used (cards 5.4, 5.5). */
export function AskResult({
  answer,
  showCall,
  onOpenLine,
}: {
  answer: AskAnswer;
  /** Every call: say which call each line is from. */
  showCall?: boolean;
  onOpenLine: (r: LineRef) => void;
}) {
  const card: Suggestion = {
    id: 0,
    question: answer.question,
    say: answer.say ?? null,
    bullets: answer.bullets,
    source: answer.source,
    source_verified: answer.source_verified,
    not_in_kb: answer.not_in_kb,
    done: true,
    latency_ms: 0,
    on_demand: true,
    check: answer.check,
    // A saved answer shows in its own words, as on the copilot's cards.
    approved: answer.approved,
    local: true,
  };
  return (
    <div className="ask-result">
      <SuggestionCard s={card} compact />
      {answer.refs.length > 0 && (
        <ul className="ask-refs" aria-label={t("From the calls")}>
          {answer.refs.map((r) => (
            <li key={`${r.recording_id}-${r.at_ms}`}>
              <button className="link-btn" onClick={() => onOpenLine(r)}>
                {showCall ? `${r.project_name} · ${formatDate(r.started_at)} · ${formatClock(r.at_ms)}` : formatClock(r.at_ms)}
              </button>
              <span className="ask-ref-text">“{r.text}”</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** A question field and its answer: one saved call (5.4) or every call (5.5). */
export function AskBox({
  scope,
  projectId,
  recordingId,
  placeholder,
  onOpenLine,
  initial,
}: {
  scope: "recording" | "all";
  projectId?: string;
  recordingId?: string;
  placeholder: string;
  onOpenLine: (r: LineRef) => void;
  /** Start with this question typed (Home's search box). */
  initial?: string;
}) {
  const [question, setQuestion] = useState(initial ?? "");
  const [answer, setAnswer] = useState<AskAnswer | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ask = async () => {
    if (!question.trim()) return;
    setBusy(true);
    setError(null);
    try {
      setAnswer(await api.ask(question, scope, projectId, recordingId));
    } catch (e) {
      setError(copilotMessage(String(e)));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="ask-box" aria-label={placeholder}>
      <form
        className="inline"
        onSubmit={(e) => {
          e.preventDefault();
          ask();
        }}
      >
        <input className="field" value={question} onChange={(e) => setQuestion(e.target.value)} placeholder={placeholder} aria-label={placeholder} />
        <button className="btn" disabled={busy || !question.trim()}>
          {busy ? t("Asking…") : t("Ask Apartee")}
        </button>
      </form>
      {error && <p className="error-text">{error}</p>}
      {answer && <AskResult answer={answer} showCall={scope === "all"} onOpenLine={onOpenLine} />}
    </section>
  );
}
