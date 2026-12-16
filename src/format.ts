import { locale, t } from "./i18n";

/** The speech engine's download: the speech model, voices and search (models.rs). */
export const ENGINE_BYTES = 1_181_756_400;

export function formatMb(bytes: number) {
  return `${Math.round(bytes / 1_000_000)} MB`;
}

/** Position in a call, from ms: 4:07, 1:02:15. */
export function formatClock(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}

/** Human duration: 45 s, 12 min, 1 h 05. */
export function formatDuration(ms: number) {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")}`;
}

const dateTime = new Intl.DateTimeFormat(locale, {
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
});
const dateOnly = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });

export function formatDateTime(ms: number) {
  return dateTime.format(new Date(ms));
}

export function formatDate(ms: number) {
  return dateOnly.format(new Date(ms));
}

/** "Today", "Yesterday", "3 days ago", or a date. */
export function formatRelative(ms: number) {
  const day = 86_400_000;
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  const diff = start.getTime() - ms;
  if (ms >= start.getTime()) return t("Today");
  if (diff < day) return t("Yesterday");
  if (diff < 7 * day) return t("{n} days ago", { n: Math.ceil(diff / day) });
  return formatDate(ms);
}
