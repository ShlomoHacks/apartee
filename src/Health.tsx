// Call-audio health (build plan, cards 4.1 and 4.2): live level bars for Me
// and Client, and the "needs attention" reason the Mac works out (no call
// audio, microphone silent, AI limit). One colour language everywhere: red
// recording, blue answering, amber needs attention.
import { useEffect, useState } from "react";
import { api, AttentionReason, events, subscribe } from "./api";
import { t } from "./i18n";

export function useAttention(): AttentionReason | null {
  const [reason, setReason] = useState<AttentionReason | null>(null);
  useEffect(() => {
    api
      .attentionReason()
      .then(setReason)
      .catch(() => {});
    return subscribe([events.onAttention(setReason), events.onListening((on) => !on && setReason(null))]);
  }, []);
  return reason;
}

/** Short label for the status line. */
export function attentionLabel(r: AttentionReason): string {
  return r === "no_call_audio" ? t("No call audio") : r === "mic_silent" ? t("Microphone silent") : t("AI limit reached");
}

/** What to do about it, one sentence. */
export function attentionHelp(r: AttentionReason): string {
  return r === "no_call_audio"
    ? t("No call audio: check the call's speaker and System Audio Recording.")
    : r === "mic_silent"
      ? t("Microphone silent: unmute it, or allow Apartee to use it.")
      : t("This month's included AI is used up: transcription only.");
}

/** Live loudness of Me and Client, updated five times a second. */
export function useLevels(): { me: number; client: number } {
  const [levels, setLevels] = useState({ me: 0, client: 0 });
  useEffect(
    () =>
      subscribe([
        events.onAudioHealth((h) => setLevels((l) => ({ ...l, [h.speaker]: h.level ?? 0 }))),
        events.onListening((on) => !on && setLevels({ me: 0, client: 0 })),
      ]),
    [],
  );
  return levels;
}

/** Two small bars: Me and Client. The Client bar turns amber with no call audio. */
export function LevelBars({ me, client, listenOnly, warn }: { me: number; client: number; listenOnly?: boolean; warn?: boolean }) {
  const bar = (v: number, label: string, cls: string) => (
    <span className={`level-bar ${cls}`} title={label} aria-hidden="true">
      <span style={{ transform: `scaleY(${Math.max(0.08, v)})` }} />
    </span>
  );
  return (
    <span className="level-bars" role="img" aria-label={t("Audio levels")}>
      {!listenOnly && bar(me, t("You"), "me")}
      {bar(client, t("Call audio"), `client${warn ? " warn" : ""}`)}
    </span>
  );
}

/** The level bars with their own subscription: only the bars redraw on each level
 * update, not the panel around them (audit A.6). */
export function LiveLevels({ listenOnly, warn }: { listenOnly?: boolean; warn?: boolean }) {
  const { me, client } = useLevels();
  return <LevelBars me={me} client={client} listenOnly={listenOnly} warn={warn} />;
}
