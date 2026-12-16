import { memo, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, canonicalVoice } from "./api";
import type { Mode, Speaker, SpeakerNames, TranscriptLine } from "./api";
import { formatClock } from "./format";
import { t } from "./i18n";

export function speakerLabel(speaker: Speaker, mode: Mode, voice?: number | null, names?: SpeakerNames) {
  if (speaker === "me") return t("Me");
  if (voice) {
    const main = canonicalVoice(voice, names);
    return names?.[main]?.name || t("Speaker {n}", { n: main });
  }
  // Listen-only: system audio is everyone on the call, not just the client.
  return mode === "listen" ? t("Call") : t("Prospect");
}

/** Insert or update a line, keeping call order (Me lines arrive a bit late). */
export function upsertLine(prev: TranscriptLine[], l: TranscriptLine): TranscriptLine[] {
  const existing = prev.findIndex((p) => p.id === l.id);
  if (existing >= 0) {
    const next = prev.slice();
    next[existing] = l;
    return next;
  }
  const next = [...prev, l];
  let i = next.length - 1;
  while (i > 0 && next[i - 1].start_ms > l.start_ms) {
    next[i] = next[i - 1];
    i--;
  }
  next[i] = l;
  return next;
}

/** While live, only the latest lines are drawn: a long call has well over a thousand. */
const LIVE_WINDOW = 200;

/** Shown after a speaker that was changed from what was said rather than the audio. */
function FixedMark() {
  return (
    <span className="fixed-mark" title={t("Speaker changed from what was said, not from the audio")}>
      {" "}*
    </span>
  );
}

export function Transcript({
  lines,
  mode,
  live,
  empty,
  names,
  onPickVoice,
  focusMs,
  marks,
  onCorrect,
}: {
  lines: TranscriptLine[];
  mode: Mode;
  live?: boolean;
  empty?: React.ReactNode;
  /** Names given to separated voices. */
  names?: SpeakerNames;
  /** Clicking a voice's label opens its naming field. */
  onPickVoice?: (voice: number) => void;
  /** Scroll to and highlight the line at this moment. */
  focusMs?: number;
  /** Lines bookmarked during the call. */
  marks?: number[];
  /** Select a word in a line to correct it: fixed in the recording and added to the glossary. */
  onCorrect?: (lineId: number, heard: string, term: string) => Promise<void>;
}) {
  const ref = useRef<HTMLDivElement>(null);
  // A word selected in a line, being corrected.
  const [fixing, setFixing] = useState<{ lineId: number; heard: string } | null>(null);
  const [fixTo, setFixTo] = useState("");
  const [fixError, setFixError] = useState<string | null>(null);
  // Only names and abbreviations are remembered for the next calls; anything else fixes this line.
  const [learned, setLearned] = useState(false);
  useEffect(() => {
    const term = fixTo.trim();
    if (!fixing || !term) return setLearned(false);
    let stale = false;
    api
      .correctionIsLearned(fixing.heard, term)
      .then((yes) => !stale && setLearned(yes))
      .catch(() => !stale && setLearned(false));
    return () => {
      stale = true;
    };
  }, [fixing, fixTo]);
  const pickWord = () => {
    if (!onCorrect) return;
    const sel = window.getSelection();
    const text = sel?.toString().trim().replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "") ?? "";
    const node = sel?.anchorNode?.parentElement?.closest("[data-line]");
    const words = text.split(/\s+/).filter(Boolean).length;
    if (!text || !node || words > 3 || text.length > 60) return;
    setFixing({ lineId: Number(node.getAttribute("data-line")), heard: text });
    setFixTo(text);
    setFixError(null);
  };
  const stick = useRef(true);
  const focusId =
    focusMs === undefined ? null : (lines.find((l) => l.start_ms === focusMs) ?? lines.find((l) => l.end_ms >= focusMs))?.id ?? null;
  useEffect(() => {
    if (focusId === null) return;
    ref.current?.querySelector<HTMLElement>(`[data-line="${focusId}"]`)?.scrollIntoView({ block: "center" });
  }, [focusId]);

  // Auto-scroll while live, paused when the user scrolls up. Once a frame at most, so a burst
  // of words doesn't force a layout at each one.
  const frame = useRef(0);
  useEffect(() => {
    if (!live || !stick.current || frame.current) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      const el = ref.current;
      if (el && stick.current) el.scrollTop = el.scrollHeight;
    });
  }, [lines, live]);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  // Live: the last LIVE_WINDOW lines, the earlier ones one click away (and when a focused line is among them).
  const [showAll, setShowAll] = useState(false);
  const cut = live && !showAll ? Math.max(0, lines.length - LIVE_WINDOW) : 0;
  const focusIndex = focusId === null ? -1 : lines.findIndex((l) => l.id === focusId);
  const from = focusIndex >= 0 && focusIndex < cut ? 0 : cut;
  const shown = from > 0 ? lines.slice(from) : lines;
  // Revealing the earlier lines keeps in view the line that was first.
  const keepInView = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (keepInView.current === null) return;
    ref.current?.querySelector<HTMLElement>(`[data-line="${keepInView.current}"]`)?.scrollIntoView({ block: "start" });
    keepInView.current = null;
  }, [showAll]);

  return (
    <div
      className="transcript"
      ref={ref}
      onMouseUp={pickWord}
      // Selected with the keyboard too (Shift and the arrows, with caret browsing), not only the mouse (audit F.4).
      onKeyUp={(e) => e.shiftKey && pickWord()}
      // Not a live region: it was read again at every new word. Screen readers read it when asked (audit F.5).
      aria-label={live ? t("Live transcript") : undefined}
      onScroll={() => {
        const el = ref.current;
        if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      }}
    >
      {lines.length === 0 ? (
        <div className="empty">{empty}</div>
      ) : (
        <>
        {from > 0 && (
          <button
            className="btn quiet small-btn transcript-more"
            onClick={() => {
              keepInView.current = shown[0]?.id ?? null;
              setShowAll(true);
            }}
          >
            {t("See all {n}", { n: lines.length })}
          </button>
        )}
        {shown.map((l) => (
          // Each line only redraws when it changed (audit A.6): a call has hundreds of lines.
          <LineRow
            key={l.id}
            line={l}
            mode={mode}
            names={names}
            focus={l.id === focusId}
            marked={!!marks?.includes(l.id)}
            onPickVoice={onPickVoice}
            correcting={
              fixing?.lineId === l.id && onCorrect ? (
                <form
                  className="correct-word"
                  onSubmit={async (e) => {
                    e.preventDefault();
                    const term = fixTo.trim();
                    if (!term || term === fixing.heard) return setFixing(null);
                    try {
                      await onCorrect(fixing.lineId, fixing.heard, term);
                      setFixing(null);
                    } catch (err) {
                      setFixError(String(err));
                    }
                  }}
                >
                  <span className="correct-hint">{t("“{heard}” should be:", { heard: fixing.heard })}</span>
                  <input className="field" autoFocus value={fixTo} onChange={(e) => setFixTo(e.target.value)} aria-label={t("Correct spelling")} />
                  <button className="btn primary small-btn" type="submit">
                    {t("Correct")}
                  </button>
                  <button className="btn quiet small-btn" type="button" onClick={() => setFixing(null)}>
                    {t("Cancel")}
                  </button>
                  {learned && <span className="hint-text">{t("Also added to your glossary")}</span>}
                  {fixError && <span className="error-text">{fixError}</span>}
                </form>
              ) : undefined
            }
          />
        ))}
        </>
      )}
    </div>
  );
}

/** One transcript line. Memoised: unchanged lines keep the same object, so they skip redrawing. */
const LineRow = memo(function LineRow({
  line: l,
  mode,
  names,
  focus,
  marked,
  onPickVoice,
  correcting,
}: {
  line: TranscriptLine;
  mode: Mode;
  names?: SpeakerNames;
  focus: boolean;
  marked: boolean;
  onPickVoice?: (voice: number) => void;
  correcting?: ReactNode;
}) {
  // Voices merged into one person share its colour and side.
  const main = l.voice ? canonicalVoice(l.voice, names) : null;
  const side = main ? names?.[main]?.side : null;
  const label = speakerLabel(l.speaker, mode, l.voice, names);
  return (
    <div
      data-line={l.id}
      className={`line ${focus ? "focus " : ""}${marked ? "marked " : ""}${l.speaker}${l.partial ? " partial" : ""}${main ? ` voice v${((main - 1) % 6) + 1}` : ""}${side === "team" ? " team" : ""}`}
    >
      <span className="time">
        {formatClock(l.start_ms)}
        {marked && (
          <span className="mark-flag" title={t("Bookmarked")} aria-label={t("Bookmarked")}>
            {" "}●
          </span>
        )}
      </span>
      {l.voice && onPickVoice ? (
        <button className="who who-btn" title={t("Name this speaker")} onClick={() => onPickVoice(main!)}>
          {label}
          {l.voice_fixed && <FixedMark />}
        </button>
      ) : (
        <span className={`who${l.voice_pending ? " pending" : ""}`}>
          {l.voice_pending ? "…" : label}
          {l.voice_fixed && <FixedMark />}
        </span>
      )}
      <p>{l.text}</p>
      {correcting}
    </div>
  );
});
