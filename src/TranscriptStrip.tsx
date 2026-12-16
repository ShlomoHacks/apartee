// The live transcript in the copilot, as an option (build plan, card 4.4):
// one line with the client's last words, opening to the last five lines, so
// a rep on one screen can see Apartee heard the question.
import { useEffect, useState } from "react";
import { events, subscribe, TranscriptLine } from "./api";
import { t } from "./i18n";

const KEEP = 5;
/** The last words of a long line: what was said most recently matters. */
const tail = (s: string, n = 90) => (s.length > n ? `…${s.slice(-n).replace(/^\S*\s/, "")}` : s);

export function TranscriptStrip({ listenOnly }: { listenOnly: boolean }) {
  const [lines, setLines] = useState<TranscriptLine[]>([]);
  const [open, setOpen] = useState(false);
  useEffect(
    () =>
      subscribe([
        events.onTranscript((line) =>
          setLines((prev) => {
            // A draft is replaced by its next version (same id).
            const rest = prev.filter((l) => l.id !== line.id || l.speaker !== line.speaker);
            return [...rest, line].slice(-KEEP * 2);
          }),
        ),
        events.onListening((on) => on && setLines([])),
      ]),
    [],
  );
  const client = [...lines].reverse().find((l) => l.speaker === "client");
  const last = lines.slice(-KEEP);
  if (!client && lines.length === 0) return null;
  const who = (l: TranscriptLine) => (listenOnly ? t("Call") : l.speaker === "me" ? t("You") : t("Prospect"));
  const toggleLabel = open ? t("Show only the prospect's last words") : t("Show the last five lines");
  return (
    <div className={`hud-transcript${open ? " open" : ""}`}>
      <button
        className="hud-transcript-toggle"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        // A name, not only ▸/▾ (audit F.5).
        aria-label={toggleLabel}
        title={toggleLabel}
      >
        {open ? "▾" : "▸"}
      </button>
      {open ? (
        <ul>
          {last.map((l) => (
            <li key={`${l.speaker}-${l.id}`} className={l.partial ? "draft" : undefined}>
              <b>{who(l)}</b> {l.text}
            </li>
          ))}
        </ul>
      ) : (
        <p className={client?.partial ? "draft" : undefined}>
          <b>{listenOnly ? t("Call") : t("Prospect")}</b> {client ? tail(client.text) : "…"}
        </p>
      )}
    </div>
  );
}
