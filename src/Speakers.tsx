import { useEffect, useRef, useState } from "react";
import { canonicalVoice } from "./api";
import type { NameWarning, Side, SpeakerInfo, SpeakerNames, TranscriptLine } from "./api";
import { t } from "./i18n";

/** Voices heard so far, in order of first appearance. */
export function voicesIn(lines: TranscriptLine[]): number[] {
  const seen: number[] = [];
  for (const l of lines) if (l.voice && !seen.includes(l.voice)) seen.push(l.voice);
  return seen;
}

/** Name the voices on the call and say which side they're on. */
export function SpeakersPanel({
  voices,
  names,
  attendees,
  focus,
  onSave,
  onFocused,
  check,
}: {
  voices: number[];
  names: SpeakerNames;
  /** People from the prospect brief, offered as names. */
  attendees: string[];
  /** Voice whose name field should take focus (clicked in the transcript). */
  focus?: number | null;
  onSave: (voice: number, info: SpeakerInfo) => Promise<void> | void;
  onFocused?: () => void;
  /** Before naming a voice: would it merge two clearly different voices? */
  check?: (voice: number, name: string) => Promise<NameWarning | null>;
}) {
  if (voices.length === 0) return null;
  // Only the name part of "Jane Doe, CTO: cares about…" goes in the field.
  const options = attendees.map((a) => a.split(/[,:(–-]/)[0].trim()).filter(Boolean);
  return (
    <section className="panel speakers" aria-label={t("Speakers")}>
      <h2 className="group-title">{t("Speakers")}</h2>
      <p className="hint-text">{t("Same name merges voices. Team gets no answers.")}</p>
      <datalist id="speaker-names">
        {options.map((o) => (
          <option key={o} value={o} />
        ))}
      </datalist>
      {/* One row per person: voices given the same name are merged into the first. */}
      {[...new Set(voices.map((v) => canonicalVoice(v, names)))].map((v) => (
        <SpeakerRow
          key={v}
          voice={v}
          info={names[v] ?? { name: "", side: null }}
          merged={voices.filter((o) => o !== v && canonicalVoice(o, names) === v).length}
          focus={focus === v}
          onFocused={onFocused}
          onSave={(info) => onSave(v, info)}
          check={check ? (name) => check(v, name) : undefined}
          onSplit={() => {
            // Clearing the other voices' names makes them separate people again.
            for (const o of voices.filter((o) => o !== v && canonicalVoice(o, names) === v)) onSave(o, { name: "", side: null });
          }}
        />
      ))}
    </section>
  );
}

function SpeakerRow({
  voice,
  info,
  merged,
  focus,
  onSave,
  onFocused,
  onSplit,
  check,
}: {
  voice: number;
  info: SpeakerInfo;
  /** Other voices merged into this person. */
  merged: number;
  onSplit: () => void;
  focus: boolean;
  onSave: (info: SpeakerInfo) => Promise<void> | void;
  onFocused?: () => void;
  check?: (name: string) => Promise<NameWarning | null>;
}) {
  const [name, setName] = useState(info.name);
  const [warning, setWarning] = useState<NameWarning | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => setName(info.name), [info.name]);
  useEffect(() => {
    if (focus) {
      input.current?.focus();
      input.current?.select();
      onFocused?.();
    }
  }, [focus, onFocused]);

  const saveName = async () => {
    const n = name.trim();
    if (n === info.name) return;
    const w = n && check ? await check(n).catch(() => null) : null;
    if (w) {
      setWarning(w);
      return;
    }
    onSave({ name: n, side: info.side });
  };
  const label = t("Speaker {n}", { n: voice });
  const setSide = (side: Side | null) => onSave({ name: name.trim(), side: info.side === side ? null : side });

  return (
    <div className={`speaker-row v${((voice - 1) % 6) + 1}`}>
      <span className="voice-dot" aria-hidden="true" />
      <input
        ref={input}
        className="field"
        list="speaker-names"
        aria-label={label}
        placeholder={label}
        value={name}
        onChange={(e) => setName(e.target.value)}
        onBlur={saveName}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        }}
      />
      <div className="segmented small" role="group" aria-label={t("Side of speaker {n}", { n: voice })}>
        <button type="button" aria-pressed={info.side === "team"} className={info.side === "team" ? "on" : ""} onClick={() => setSide("team")}>
          {t("Team")}
        </button>
        <button
          type="button"
          aria-pressed={info.side === "client"}
          className={info.side === "client" ? "on" : ""}
          onClick={() => setSide("client")}
        >
          {t("Prospect")}
        </button>
      </div>
      {warning && (
        <div className="speaker-warning" role="alert">
          <span>
            {warning.kind === "voice"
              ? t("Speaker {n} is also {name} but sounds different.", { n: warning.other_voice ?? "?", name: name.trim() })
              : t("Doesn't sound like {name} from before.", { name: name.trim() })}
          </span>
          <span className="speaker-warning-actions">
            <button
              className="btn"
              onClick={() => {
                setWarning(null);
                onSave({ name: name.trim(), side: info.side });
              }}
            >
              {t("Keep anyway")}
            </button>
            <button
              className="btn"
              autoFocus
              onClick={() => {
                setWarning(null);
                setName(info.name);
              }}
            >
              {t("Rename")}
            </button>
          </span>
        </div>
      )}
      {(merged > 0 || info.from_intro || info.recognised) && (
        <div className="speaker-note hint-text">
          {info.from_intro && <span>{t("From their intro")}</span>}
          {info.recognised && <span>{t("Recognised voice")}</span>}
          {merged > 0 && (
            <span>
              {t("{n} voices", { n: merged + 1 })} ·{" "}
              <button className="link-btn" onClick={onSplit}>
                {t("Split")}
              </button>
            </span>
          )}
        </div>
      )}
    </div>
  );
}
