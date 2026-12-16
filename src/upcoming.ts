// The calendar's coming calls (today and tomorrow), shared by the sidebar and Home so each
// prospect can show when you talk to them next. Read from what the Mac already has (no Google
// refresh here: Home's "Coming up" does that), again every minute and when the window comes back.
import { useEffect, useState } from "react";
import { api, type UpcomingCall } from "./api";
import { t } from "./i18n";

let calls: UpcomingCall[] = [];
const listeners = new Set<(c: UpcomingCall[]) => void>();
let timer: number | undefined;

function load() {
  api
    .upcomingCalls(false)
    .then((c) => {
      calls = Array.isArray(c) ? c : [];
      listeners.forEach((f) => f(calls));
    })
    .catch(() => {});
}

export function useUpcomingCalls(): UpcomingCall[] {
  const [list, setList] = useState(calls);
  useEffect(() => {
    listeners.add(setList);
    if (listeners.size === 1) {
      load();
      timer = window.setInterval(load, 60_000);
      window.addEventListener("focus", load);
    }
    return () => {
      listeners.delete(setList);
      if (listeners.size === 0) {
        window.clearInterval(timer);
        window.removeEventListener("focus", load);
      }
    };
  }, []);
  return list;
}

/** The prospect's next call on the calendar (or the one going on now), if any. */
export function nextCallFor(list: UpcomingCall[], projectId: string, now = Date.now()): UpcomingCall | null {
  return list.filter((u) => u.project_id === projectId && u.event.end_ms > now).sort((a, b) => a.event.start_ms - b.event.start_ms)[0] ?? null;
}

/** "Now", "Today 14:30" or "Tomorrow 10:00". */
export function whenLabel(u: UpcomingCall, now = Date.now()): string {
  if (u.event.start_ms <= now) return t("Now");
  const time = new Date(u.event.start_ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  return new Date(u.event.start_ms).toDateString() === new Date(now).toDateString()
    ? t("Today {time}", { time })
    : t("Tomorrow {time}", { time });
}
