// First run (build plan, list 7, reworked after the Hero teardown): a
// multi-step onboarding, one question per screen. A welcome, then about you
// (what sounds familiar, the calls you run), set-up (voice, calendar, the AI,
// knowledge), a dry run that answers questions from the knowledge (item 4),
// and a summary of what's ready. The engine downloads all along.
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  AskAnswer,
  CALL_LANGUAGES,
  CalendarEvent,
  CallPrefs,
  DownloadProgress,
  DryQuestion,
  DryRun,
  events,
  Language,
  Permissions,
  PermissionState,
  prefs,
  savedCallLanguage,
  Status,
  Suggestion,
} from "./api";
import { AiChooser } from "./AiSettings";
import { AddKnowledgeFiles } from "./Knowledge";
import { ENGINE_BYTES, formatMb } from "./format";
import { IconBook, IconCalendar, IconCheck, IconGlobe, IconHeadphones, IconLock, IconMic, IconSpark } from "./icons";
import { Mark } from "./Mark";
import { downloadErrorText, lang, LANGS, Lang, setLang, t, tp } from "./i18n";
import { chosenPains, CompanyWebsiteForm, Pain, painAnswer, painLabel, PAINS } from "./Onboarding";
import { SuggestionCard } from "./SuggestionCard";

/** Everything the engine downloads (speech, voices, search), when the backend hasn't said yet. */

/**
 * The engine's download, started by the app at first launch (build plan,
 * card 7.1): progress, and a rough time left from the speed so far.
 */
export function useDownload(initial: Status) {
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [installed, setInstalled] = useState(initial.models_installed);
  const [error, setError] = useState<string | null>(null);
  const [started] = useState(() => Date.now());
  useEffect(() => {
    const un = events.onDownloadProgress((p) => {
      setError(null);
      setProgress(p);
      if (p.total > 0 && p.downloaded >= p.total) setInstalled(true);
    });
    const unError = events.onDownloadError((m) => {
      setError(m);
      setProgress(null);
    });
    const timer = window.setInterval(() => {
      api
        .getStatus()
        .then((s) => s.models_installed && setInstalled(true))
        .catch(() => {});
    }, 5000);
    return () => {
      un.then((f) => f());
      unError.then((f) => f());
      window.clearInterval(timer);
    };
  }, []);
  const pct = progress && progress.total > 0 ? Math.min(100, (progress.downloaded / progress.total) * 100) : 0;
  const elapsed = (Date.now() - started) / 1000;
  const rate = progress && elapsed > 3 ? progress.downloaded / elapsed : 0;
  const secondsLeft = progress && rate > 0 ? (progress.total - progress.downloaded) / rate : null;
  return { installed, progress, pct, secondsLeft, error };
}

/** "about 2 minutes", "less than a minute". */
export function timeLeft(seconds: number | null): string {
  if (seconds === null) return "";
  if (seconds < 60) return t("less than a minute");
  const m = Math.round(seconds / 60);
  return m === 1 ? t("about a minute") : t("about {n} minutes", { n: m });
}

/** A state as a dot and a word. */
function State({ tone, children }: { tone?: "ok" | "warn"; children: React.ReactNode }) {
  return (
    <span className={`ob-state${tone ? ` ${tone}` : ""}`}>
      <span className={`status-dot${tone ? ` ${tone}` : ""}`} aria-hidden="true" />
      {children}
    </span>
  );
}

/** A permission's state: allowed, refused, or not yet. */
const permState = (s: PermissionState) =>
  s === "granted" ? <State tone="ok">{t("Allowed")}</State> : s === "denied" ? <State tone="warn">{t("Not allowed")}</State> : <State>{t("Not yet")}</State>;

type StepId = "welcome" | "pains" | "calls" | "voice" | "calendar" | "ai" | "knowledge" | "practice" | "finish";
const STEPS: StepId[] = ["welcome", "pains", "calls", "voice", "calendar", "ai", "knowledge", "practice", "finish"];

/** The four parts shown above the steps. */
const PHASES: { label: () => string; steps: StepId[] }[] = [
  { label: () => t("About you"), steps: ["pains", "calls"] },
  { label: () => t("Set up"), steps: ["voice", "calendar", "ai", "knowledge"] },
  { label: () => t("See it work"), steps: ["practice"] },
  { label: () => t("Ready"), steps: ["finish"] },
];

/** A choice as a card: radio (one) or checkbox (several). */
function Choice({
  on,
  onPick,
  title,
  desc,
  icon,
  multi,
  extra,
  action,
}: {
  /** An action card (a button), not one choice among several. */
  action?: boolean;
  on: boolean;
  onPick: () => void;
  title: string;
  desc?: string;
  icon?: React.ReactNode;
  multi?: boolean;
  extra?: React.ReactNode;
}) {
  return (
    <button
      type="button"
      className={`ob-choice${on ? " on" : ""}`}
      role={action ? undefined : multi ? "checkbox" : "radio"}
      aria-checked={action ? undefined : on}
      onClick={onPick}
    >
      <span className={`ob-tick${multi ? " square" : ""}`} aria-hidden="true">
        {on && <IconCheck width={12} height={12} />}
      </span>
      {icon && <span className="ob-choice-icon">{icon}</span>}
      <span className="ob-choice-text">
        <span className="ob-choice-title">{title}</span>
        {desc && <span className="ob-choice-desc">{desc}</span>}
        {on && extra}
      </span>
    </button>
  );
}

/** The engine's download, in the corner of every step. */
function EnginePill({ status }: { status: Status }) {
  const dl = useDownload(status);
  const [retrying, setRetrying] = useState(false);
  if (dl.installed)
    return (
      <span className="ob-engine ready">
        <IconCheck width={12} height={12} /> {t("Speech model ready")}
      </span>
    );
  if (dl.error || (!dl.progress && !status.downloading))
    return (
      <button
        className={`ob-engine${dl.error ? " failed" : ""}`}
        // Why it stopped, and a retry (audit F.9).
        title={dl.error ? downloadErrorText(dl.error) : undefined}
        disabled={retrying}
        onClick={() => {
          setRetrying(true);
          api.downloadModels().finally(() => setRetrying(false));
        }}
      >
        {retrying
          ? t("Starting…")
          : dl.error
            ? t("Download stopped: try again")
            : t("Download the speech model ({size})", { size: formatMb(status.missing_bytes || ENGINE_BYTES) })}
      </button>
    );
  return (
    <span className="ob-engine">
      <span className="ob-engine-bar" aria-hidden="true">
        <span style={{ width: `${dl.pct}%` }} />
      </span>
      {dl.progress ? t("Speech model {pct}%", { pct: Math.round(dl.pct) }) : t("Starting…")}
      {dl.secondsLeft !== null && ` · ${timeLeft(dl.secondsLeft)}`}
    </span>
  );
}

/** A step saved by an earlier version: the role step is gone (carry on after it), sign-in is now the welcome. */
function savedStep(): StepId {
  const saved = prefs.get("setup.step");
  if (saved === "role") return "pains";
  if (saved === "signin" || saved === "team") return "welcome";
  return saved && (STEPS as string[]).includes(saved) ? (saved as StepId) : "welcome";
}

/** The onboarding: one step per screen, resumed where it was left. */
export function Setup({ status, onReady }: { status: Status; onReady: () => void }) {
  const [step, setStep] = useState<StepId>(savedStep);
  const scroller = useRef<HTMLElement>(null);
  const i = STEPS.indexOf(step);
  const go = (s: StepId) => {
    prefs.set("setup.step", s);
    setStep(s);
    scroller.current?.scrollTo(0, 0);
  };
  const next = () => (i < STEPS.length - 1 ? go(STEPS[i + 1]) : finish());
  const back = () => i > 0 && go(STEPS[i - 1]);
  const finish = () => {
    prefs.set("setup.done", "1");
    onReady();
  };
  const phase = PHASES.findIndex((p) => p.steps.includes(step));

  return (
    <main className="ob" ref={scroller}>
      <header className="ob-top">
        <Mark size={28} />
        {step !== "welcome" && (
          <ol className="ob-phases" aria-label={t("Set-up progress")}>
            {PHASES.map((p, n) => {
              const done = n < phase;
              const fill = n === phase ? (p.steps.indexOf(step) + 1) / p.steps.length : done ? 1 : 0;
              return (
                <li key={n} className={n === phase ? "now" : done ? "done" : ""} aria-current={n === phase ? "step" : undefined}>
                  <span className="ob-phase-bar">
                    <span style={{ width: `${fill * 100}%` }} />
                  </span>
                  <span className="ob-phase-label">{p.label()}</span>
                </li>
              );
            })}
          </ol>
        )}
        <EnginePill status={status} />
      </header>

      <section className="ob-body" key={step}>
        {step === "welcome" && <WelcomeStep onContinue={next} />}
        {step === "pains" && <PainsStep />}
        {step === "calls" && <CallsStep />}
        {step === "voice" && <VoiceStep />}
        {step === "calendar" && <CalendarStep />}
        {step === "ai" && <AiStep />}
        {step === "knowledge" && <KnowledgeStep />}
        {step === "practice" && <DryRunStep go={go} />}
        {step === "finish" && <FinishStep go={go} />}
      </section>

      {step !== "welcome" && (
        <footer className="ob-foot">
          <button className="btn quiet" onClick={back}>
            {t("Back")}
          </button>
          <span className="ob-count" aria-label={t("Step {n} of {total}", { n: i, total: STEPS.length - 1 })}>
            {i} / {STEPS.length - 1}
          </span>
          <button className="btn primary large" onClick={next}>
            {step === "finish" ? t("Open Apartee") : t("Continue")}
          </button>
        </footer>
      )}
    </main>
  );
}

// ---------------------------------------------------------------- welcome

/** The first screen: what Apartee is, in three words, and the interface language. */
function WelcomeStep({ onContinue }: { onContinue: () => void }) {
  return (
    <div className="ob-welcome">
      <Mark size={64} className="setup-mark" />
      <h1 className="ob-title">{t("Welcome to Apartee")}</h1>
      <ul className="ob-badges" aria-label={t("Apartee")}>
        <li>
          <IconCheck width={14} height={14} /> {t("Free")}
        </li>
        <li>
          <IconLock width={14} height={14} /> {t("On your Mac")}
        </li>
        <li>
          <IconBook width={14} height={14} /> {t("Open source")}
        </li>
      </ul>
      <button className="btn primary large" onClick={onContinue} autoFocus>
        {t("Get started")}
      </button>
      <div className="ob-lang" role="group" aria-label={t("Interface language")}>
        {LANGS.map((l: Lang) => (
          <button key={l} className={`link-btn${l === lang ? " on" : ""}`} aria-pressed={l === lang} onClick={() => l !== lang && setLang(l)}>
            {{ en: "English", fr: "Français", es: "Español" }[l]}
          </button>
        ))}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- the AI

/** Which AI answers: a server on this Mac, or a service on the person's own key. */
function AiStep() {
  return (
    <>
      <StepHead title={t("Choose your AI")} lede={t("Nothing leaves your Mac with a local model.")} />
      <div className="ob-card col">
        <AiChooser />
      </div>
    </>
  );
}

/** A step's heading. */
function StepHead({ title, lede, id }: { title: string; lede?: string; id?: string }) {
  return (
    <div className="ob-head">
      <h1 className="ob-title" id={id}>
        {title}
      </h1>
      {lede && <p className="ob-lede">{lede}</p>}
    </div>
  );
}

/** A preference kept in local storage, as React state. */
function usePref(key: string): [string | null, (v: string) => void] {
  const [v, setV] = useState(prefs.get(key));
  return [
    v,
    (x: string) => {
      prefs.set(key, x);
      setV(x);
    },
  ];
}

// ---------------------------------------------------------------- about you

function PainsStep() {
  const [picked, setPicked] = useState<Pain[]>(chosenPains());
  const toggle = (p: Pain) => {
    const next = picked.includes(p) ? picked.filter((x) => x !== p) : [...picked, p];
    setPicked(next);
    prefs.set("setup.pains", next.join(","));
  };
  return (
    <>
      <StepHead title={t("Which of these sound familiar?")} />
      <div className="ob-choices" role="group">
        {PAINS.map((p) => (
          <Choice
            key={p}
            multi
            on={picked.includes(p)}
            onPick={() => toggle(p)}
            title={painLabel(p)}
            extra={
              <span className="ob-answer">
                <IconSpark width={13} height={13} /> {painAnswer(p)}
              </span>
            }
          />
        ))}
      </div>
    </>
  );
}

function CallsStep() {
  const [calls, setCalls] = usePref("setup.calls");
  const [language, setLanguageState] = useState<Language>(savedCallLanguage);
  const setLanguage = (l: Language) => {
    prefs.set("language", l);
    setLanguageState(l);
  };
  const kinds: { id: string; title: string }[] = [
    { id: "discovery", title: t("Discovery calls") },
    { id: "demo", title: t("Product demos") },
    { id: "technical", title: t("Technical deep-dives") },
    { id: "mix", title: t("A bit of everything") },
  ];
  return (
    <>
      <StepHead id="ob-calls" title={t("What calls do you run most?")} />
      <div className="ob-choices two" role="radiogroup" aria-labelledby="ob-calls">
        {kinds.map((k) => (
          <Choice key={k.id} on={calls === k.id} onPick={() => setCalls(k.id)} title={k.title} />
        ))}
      </div>
      <h2 className="ob-sub" id="ob-language">
        {t("What language are your calls in?")}
      </h2>
      <div className="ob-chips" role="radiogroup" aria-labelledby="ob-language">
        {CALL_LANGUAGES.map((l) => (
          <button
            key={l.value}
            type="button"
            role="radio"
            aria-checked={language === l.value}
            className={`btn chip-btn${language === l.value ? " on" : ""}`}
            onClick={() => setLanguage(l.value)}
          >
            {l.label}
          </button>
        ))}
      </div>
    </>
  );
}

// ---------------------------------------------------------------- set up

/** The microphone's loudness while the voice check runs; null when it isn't running. */
function useMicLevel(running: boolean, mic: string | null) {
  const [level, setLevel] = useState<number | null>(null);
  const [device, setDevice] = useState<string | null>(null);
  const [heard, setHeard] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!running) return;
    let live = true;
    // Only this test's levels: an earlier test finishing can't end this one (audit B.11).
    let test: number | null = null;
    const un = listen<{ test: number; level: number }>("mic-level", (e) => {
      if (!live || e.payload.test !== test) return;
      if (e.payload.level < 0) return setLevel(null);
      setLevel(e.payload.level);
      if (e.payload.level > 0.22) setHeard(true);
    });
    api
      .micTestStart(mic)
      .then((d) => {
        if (!live) return;
        test = d.test;
        setDevice(d.device);
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
      un.then((f) => f());
      api.micTestStop().catch(() => {});
    };
  }, [running, mic]);
  return { level, device, heard, error };
}

function VoiceStep() {
  const [perms, setPerms] = useState<Permissions | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [mics, setMics] = useState<string[]>([]);
  const [mic, setMic] = usePref("mic");
  const micOk = perms?.microphone === "granted";
  const check = useMicLevel(micOk, mic || null);
  useEffect(() => {
    const load = () =>
      api
        .permissionStatus()
        .then(setPerms)
        .catch(() => {});
    load();
    api
      .listMicrophones()
      .then(setMics)
      .catch(() => {});
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);
  const [permError, setPermError] = useState<string | null>(null);
  const allow = async (kind: "microphone" | "system_audio") => {
    setAsking(kind);
    setPermError(null);
    try {
      setPerms(await api.requestPermission(kind));
    } catch (e) {
      // Said, not lost (audit F.9).
      setPermError(t("macOS didn't answer: {error}", { error: String(e) }));
    } finally {
      setAsking(null);
    }
  };
  const row = (kind: "microphone" | "system_audio", icon: React.ReactNode, name: string, who: string) => {
    const s = perms?.[kind] ?? "unknown";
    return (
      <div className="ob-card-row">
        {icon}
        <div className="ob-card-text">
          <div className="row-label">{name}</div>
          <div className="row-desc">{who}</div>
        </div>
        {permState(s)}
        {s !== "granted" && (
          <button className="btn primary" disabled={asking !== null} onClick={() => allow(kind)}>
            {asking === kind ? t("Waiting for macOS…") : s === "not_determined" ? t("Allow") : t("Open System Settings")}
          </button>
        )}
      </div>
    );
  };
  return (
    <>
      <StepHead title={t("Let Apartee hear the call")} />
      <div className="ob-card col">
        {row("microphone", <IconMic width={20} height={20} />, t("Microphone"), t("Your voice"))}
        {micOk && (
          <div className="ob-voice">
            <div className={`ob-meter${check.heard ? " heard" : ""}`} aria-hidden="true">
              {Array.from({ length: 24 }, (_, n) => (
                <span key={n} className={(check.level ?? 0) * 24 > n ? "lit" : ""} />
              ))}
            </div>
            <p className={check.heard ? "ok-text" : "hint-text"} role="status">
              {check.error ? check.error : check.heard ? t("We can hear you ✓") : check.level === null ? t("Listening…") : t("Say something")}
            </p>
            {mics.length > 1 && (
              <select className="field" value={mic ?? ""} onChange={(e) => setMic(e.target.value)} aria-label={t("Microphone")}>
                <option value="">{t("Default: {name}", { name: mics[0] })}</option>
                {mics.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            )}
          </div>
        )}
        {row("system_audio", <IconHeadphones width={20} height={20} />, t("System audio"), t("The prospect's voice"))}
      </div>
      {permError && (
        <p className="error-text" role="alert">
          {permError}
        </p>
      )}
      {/* The privacy promise, said once in the whole set-up: every fact, a few words each. */}
      <ul className="ob-facts">
        {[t("Sound only, never your screen"), t("Transcribed on this Mac"), t("Audio never saved or sent"), t("Your calls never train AI")].map((fact) => (
          <li key={fact}>
            <IconLock width={13} height={13} /> {fact}
          </li>
        ))}
      </ul>
    </>
  );
}

/** Google Calendar signed in on this Mac and still working (card 14.1). */
const googleOk = (p: CallPrefs) => !!p.google.email && !p.google.needs_reconnect;

/**
 * Onboarding → calendar (card 14.1): for a Google account that isn't in the Mac's Calendar app.
 * The same sign-in as Settings → Calls → Google Calendar.
 */
function GoogleCalendarOnboarding({ g, onConnected }: { g: CallPrefs["google"]; onConnected: (p: CallPrefs) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const connected = !!g.email && !g.needs_reconnect;
  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      onConnected(await api.googleCalendarConnect());
    } catch (e) {
      const s = String(e);
      if (!/cancelled/.test(s))
        setError(
          /access_denied/.test(s)
            ? t("Google Calendar wasn't connected: access wasn't allowed in the browser.")
            : /timed_out/.test(s)
              ? t("Google Calendar wasn't connected: the sign-in took too long.")
              : t("Google Calendar couldn't be connected. Check your connection and try again."),
        );
    }
    setBusy(false);
  };
  return (
    <>
      <div className="ob-card-row">
        <IconCalendar width={20} height={20} />
        <div className="ob-card-text">
          <div className="row-label">{t("Google Calendar")}</div>
          <div className="row-desc">{busy ? t("Finish in your browser") : g.email ? g.email : t("Read-only")}</div>
        </div>
        {connected ? (
          <State tone="ok">{t("Connected")}</State>
        ) : busy ? (
          <button className="btn" onClick={() => api.googleCalendarCancel().catch(() => {})}>
            {t("Cancel")}
          </button>
        ) : (
          <>
            {g.needs_reconnect && <State tone="warn">{t("Disconnected")}</State>}
            <button className="btn" onClick={connect} aria-label={t("Connect Google Calendar")}>
              {g.needs_reconnect ? t("Connect again") : t("Connect")}
            </button>
          </>
        )}
      </div>
      {error && (
        <p className="hint-text ob-calendar-help" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

function CalendarStep() {
  const [cp, setCp] = useState<CallPrefs | null>(null);
  const [upcoming, setUpcoming] = useState<CalendarEvent[]>([]);
  const [asking, setAsking] = useState(false);
  const load = () =>
    api
      .callPrefs()
      .then((p) => {
        setCp(p);
        if (p.calendar === "granted" || googleOk(p))
          api
            .calendarEvents()
            .then((ev) => setUpcoming(ev.filter((e) => e.end_ms > Date.now() && (e.link || e.attendees.length > 1)).slice(0, 3)))
            .catch(() => {});
      })
      .catch(() => {});
  const [noPrompt, setNoPrompt] = useState(false);
  const [launchedFrom, setLaunchedFrom] = useState<string | null>(null);
  useEffect(() => {
    load();
    // Back from System Settings: read the state again.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);
  const connect = async () => {
    // Refused before (or limited): only System Settings can change it now.
    if (cp && cp.calendar !== "not_determined") {
      api.openPrivacySettings("calendars").catch(() => {});
      return;
    }
    setAsking(true);
    try {
      await api.calendarRequestAccess();
    } finally {
      setAsking(false);
      const p = await api.callPrefs().catch(() => null);
      // macOS showed nothing (it does that for apps it has already decided about).
      setNoPrompt(p?.calendar === "not_determined");
      if (p?.calendar === "not_determined") setLaunchedFrom(await api.calendarLaunchedFrom().catch(() => null));
      load();
    }
  };
  const set = async (key: "when", value: string) => setCp(await api.setCallPref(key, value));
  if (!cp) return null;
  const granted = cp.calendar === "granted";
  // Either calendar is enough to show the next calls.
  const anyCalendar = granted || googleOk(cp);
  const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  // Today, tomorrow, or the date itself, not "Tomorrow" for any other day (audit F.9).
  const day = (ms: number) => {
    const d = new Date(ms);
    const today = new Date();
    const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
    if (d.toDateString() === today.toDateString()) return t("Today");
    if (d.toDateString() === tomorrow.toDateString()) return t("Tomorrow");
    return d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
  };
  return (
    <>
      <StepHead title={t("Be ready when a call starts")} />
      <div className="ob-card col">
        <div className="ob-card-row">
          <IconCalendar width={20} height={20} />
          <div className="ob-card-text">
            <div className="row-label">{t("Your calendar")}</div>
            <div className="row-desc">{t("From the Mac's Calendar app")}</div>
          </div>
          {granted ? (
            <State tone="ok">{t("Connected")}</State>
          ) : (
            <button className="btn primary" disabled={asking} onClick={connect}>
              {asking ? t("Waiting for macOS…") : cp.calendar !== "not_determined" ? t("Open System Settings") : t("Connect")}
            </button>
          )}
        </div>
        {!granted && (cp.calendar !== "not_determined" || noPrompt) && (
          <p className="hint-text ob-calendar-help">
            {noPrompt && launchedFrom
              ? t("Started from {app}, so macOS can't ask. Use the installed Apartee app.", { app: launchedFrom })
              : cp.calendar === "write_only"
                ? t("Set Apartee to Full Access under Calendars.")
                : t("Turn Apartee on in System Settings → Privacy & Security → Calendars.")}
          </p>
        )}
        {cp.google.available && (
          <GoogleCalendarOnboarding
            g={cp.google}
            onConnected={(p) => {
              setCp(p);
              load();
            }}
          />
        )}
        {anyCalendar && (
          <div className="ob-upcoming">
            {upcoming.length === 0 ? (
              <p className="hint-text">{t("No calls today or tomorrow.")}</p>
            ) : (
              <>
                <ul>
                  {upcoming.map((e) => (
                    <li key={e.id}>
                      <span className="ob-when">
                        {day(e.start_ms)} · {time(e.start_ms)}
                      </span>
                      <span className="ob-what">{e.title || t("Untitled")}</span>
                      <span className="hint-text">{tp(e.attendees.filter((a) => !a.me).length, "{n} guest", "{n} guests")}</span>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </div>
        )}
      </div>
      <h2 className="ob-sub" id="ob-when">
        {t("When a call starts")}
      </h2>
      <div className="ob-choices three" role="radiogroup" aria-labelledby="ob-when">
        <Choice on={cp.when === "ask"} onPick={() => set("when", "ask")} title={t("Ask me")} />
        <Choice on={cp.when === "auto"} onPick={() => set("when", "auto")} title={t("Start automatically")} />
        <Choice on={cp.when === "nothing"} onPick={() => set("when", "nothing")} title={t("Do nothing")} />
      </div>
    </>
  );
}

/** The knowledge: the company's website as a short profile, and files. */
function KnowledgeStep() {
  const [profileDone, setProfileDone] = useState(prefs.get("setup.company") === "1");
  return (
    <>
      <StepHead title={t("Teach Apartee what you sell")} lede={t("Apartee answers only from your knowledge.")} />
      <div className="ob-card col">
        <div className="ob-card-row">
          <IconGlobe width={20} height={20} />
          <div className="ob-card-text">
            <div className="row-label">{t("Your company's website")}</div>
          </div>
          {profileDone && <State tone="ok">{t("Done")}</State>}
        </div>
        {!profileDone && <CompanyWebsiteForm onSaved={() => setProfileDone(true)} />}
      </div>
      <div className="ob-card col">
        <AddKnowledgeFiles />
      </div>
    </>
  );
}

// ---------------------------------------------------------------- dry run

/** A dry-run answer as the card a call shows. */
const dryCard = (id: number, a: AskAnswer): Suggestion => ({
  id,
  question: a.question,
  say: a.say ?? null,
  bullets: a.bullets,
  source: a.source,
  source_verified: a.source_verified,
  not_in_kb: a.not_in_kb,
  done: true,
  latency_ms: 0,
  on_demand: false,
  check: a.check,
  local: true,
});

/** What a dry-run question asks: a saved answer's question, or one about a heading of the knowledge. */
const dryQuestionText = (q: DryQuestion) => (q.kind === "saved" ? q.text : t("What about {heading}?", { heading: q.text }));

type DryAnswer = { card: Suggestion } | { failed: true } | null;

/**
 * The dry run (item 4, "a first correct answer within 7 days"): up to three questions,
 * answered from the knowledge by the path a call uses, one after another, with no audio.
 * Each can be rated. No knowledge or no AI chosen: skipped. Either way the rep carries on.
 */
function DryRunStep({ go }: { go: (s: StepId) => void }) {
  const [run, setRun] = useState<DryRun | null>(null);
  const [answers, setAnswers] = useState<DryAnswer[]>([]);
  // Knowledge added a moment ago may still be indexing: look again for a little while.
  useEffect(() => {
    let tries = 0;
    let stop = false;
    let timer = 0;
    const look = () =>
      api
        .dryRunQuestions()
        .then((r) => {
          if (stop) return;
          setRun(r);
          if (r.questions.length === 0 && ++tries < 6) timer = window.setTimeout(look, 5000);
        })
        .catch(() => !stop && setRun({ questions: [], knowledge: false, ai: false }));
    look();
    return () => {
      stop = true;
      window.clearTimeout(timer);
    };
  }, []);
  const questions = run?.ai ? run.questions : [];
  // One at a time, like questions on a call.
  useEffect(() => {
    if (questions.length === 0) return;
    let stop = false;
    (async () => {
      for (let n = 0; n < questions.length && !stop; n++) {
        const a = await api.dryRunAnswer(dryQuestionText(questions[n])).catch(() => null);
        if (stop) return;
        setAnswers((prev) => {
          const next = [...prev];
          next[n] = a ? { card: dryCard(n + 1, a) } : { failed: true };
          return next;
        });
      }
    })();
    return () => {
      stop = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [questions.length]);

  const head = <StepHead title={t("Your questions, your answers")} />;
  if (!run) return head;
  if (!run.knowledge || run.questions.length === 0)
    return (
      <>
        {head}
        <div className="ob-card">
          <IconBook width={20} height={20} />
          <div className="row-label">{t("No knowledge yet: answers come from it.")}</div>
          <button className="btn" onClick={() => go("knowledge")}>
            {t("Set up")}
          </button>
        </div>
      </>
    );
  const allFailed = questions.length > 0 && answers.filter(Boolean).length === questions.length && answers.every((a) => a && "failed" in a);
  if (!run.ai || allFailed)
    return (
      <>
        {head}
        <div className="ob-card">
          <IconSpark width={20} height={20} />
          <div className="row-label">{run.ai ? t("The AI didn't answer.") : t("No AI chosen yet.")}</div>
          <button className="btn" onClick={() => go("ai")}>
            {run.ai ? t("Check") : t("Set up")}
          </button>
        </div>
      </>
    );
  const shown = answers.filter((a): a is { card: Suggestion } => !!a && "card" in a);
  const waiting = answers.filter(Boolean).length < questions.length;
  return (
    <>
      {head}
      <div className="ob-practice">
        <div className="ob-call">
          <div className="ob-call-head">
            <IconBook width={14} height={14} /> {t("Practice call")}
            <span className="ob-call-clock">{`${answers.filter(Boolean).length}/${questions.length}`}</span>
          </div>
          <ol className="ob-lines" aria-live="polite">
            {/* Asked one at a time: the next shows once the one before is answered. */}
            {questions.slice(0, Math.min(questions.length, answers.filter(Boolean).length + 1)).map((q, n) => (
              <li key={n} className="client">
                <span className="ob-who">{q.kind === "saved" ? t("Asked on a call") : t("From your knowledge")}</span>
                {dryQuestionText(q)}
              </li>
            ))}
            {waiting && <li className="ob-typing" aria-hidden="true">···</li>}
          </ol>
        </div>
        <div className="ob-copilot" aria-label={t("Apartee copilot")}>
          <div className="ob-copilot-head">
            <Mark size={18} /> Apartee
          </div>
          {shown.length === 0 && <p className="hint-text">{t("Listening")}</p>}
          {/* The newest on top, as the copilot shows them; each can be rated. */}
          {[...shown].reverse().map((a) => (
            <div key={a.card.id} className="ob-card-anim">
              <SuggestionCard s={a.card} compact rate={(rating) => api.dryRunRate(rating).then(() => ({ ...a.card, feedback: rating === "none" ? null : { rating, reason: null, at: Date.now() } }))} />
            </div>
          ))}
        </div>
      </div>
    </>
  );
}

// ---------------------------------------------------------------- finish

function FinishStep({ go }: { go: (s: StepId) => void }) {
  const [ai, setAi] = useState<string | null>(null);
  const [perms, setPerms] = useState<Permissions | null>(null);
  const [cp, setCp] = useState<CallPrefs | null>(null);
  const [files, setFiles] = useState(0);
  const [login, setLogin] = useState<string | null>(null);
  const [next, setNext] = useState<CalendarEvent | null>(null);
  // How many of the three reads below have come back: the heading counts what's left only then.
  const [read, setRead] = useState(0);
  // The speech model: calls can't start without it (pilot audit ONB-15), so it counts here too.
  const [engine, setEngine] = useState<boolean | null>(null);
  useEffect(() => {
    const look = () =>
      api
        .getStatus()
        .then((st) => setEngine(st.models_installed))
        .catch(() => {});
    look();
    const timer = window.setInterval(look, 3000);
    return () => window.clearInterval(timer);
  }, []);
  useEffect(() => {
    const one = () => setRead((n) => n + 1);
    api.permissionStatus().then(setPerms).catch(() => {}).finally(one);
    api
      .callPrefs()
      .then((p) => {
        setCp(p);
        if (p.calendar === "granted" || googleOk(p))
          api
            .calendarEvents()
            .then((ev) => setNext(ev.find((e) => e.start_ms > Date.now() && (e.link || e.attendees.length > 1)) ?? null))
            .catch(() => {});
      })
      .catch(() => {})
      .finally(one);
    api
      .getSettings()
      .then((s) => {
        setFiles(s.knowledge.files.length);
        setAi(s.has_api_key ? s.provider_label : "");
      })
      .catch(() => {})
      .finally(one);
    api
      .loginItemStatus()
      .then(setLogin)
      .catch(() => setLogin("unavailable"));
  }, []);
  const heard = perms?.microphone === "granted" && perms.system_audio === "granted";
  const rows: { ok: boolean; label: string; detail: string; fix?: StepId }[] = [
    { ok: !!ai, label: t("AI"), detail: ai || t("Needed for answers"), fix: "ai" },
    // No step to go back to: the download shows its progress, or Try again, in the corner.
    { ok: engine !== false, label: t("Speech model"), detail: engine === false ? t("Still downloading: calls start once it's in") : "" },
    { ok: heard, label: t("Hearing the call"), detail: heard ? "" : t("Permission missing"), fix: "voice" },
    {
      ok: cp?.calendar === "granted" || (!!cp && googleOk(cp)),
      label: t("Calendar"),
      detail: cp?.calendar === "granted" || (!!cp && googleOk(cp)) ? (cp.when === "auto" ? t("Start automatically") : cp.when === "ask" ? t("Ask me") : t("Do nothing")) : t("Not connected"),
      fix: "calendar",
    },
    {
      ok: files > 0 || prefs.get("setup.company") === "1",
      label: t("Knowledge"),
      // The tick and the words agree: a saved company profile counts (audit E.4).
      detail: files > 0 ? tp(files, "{n} file", "{n} files") : prefs.get("setup.company") === "1" ? t("Your company profile") : t("Needed for answers"),
      fix: "knowledge",
    },
  ];
  const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const left = read >= 3 ? rows.filter((r) => !r.ok).length : 0;
  return (
    <>
      <StepHead title={left > 0 ? tp(left, "Almost ready: {n} thing left", "Almost ready: {n} things left") : t("You're ready for your next call")} lede={next ? t("Next: {title} at {time}", { title: next.title || t("Untitled"), time: time(next.start_ms) }) : undefined} />
      <ul className="ob-summary">
        {rows.map((r) => (
          <li key={r.label} className={r.ok ? "ok" : "todo"}>
            <span className="ob-tick" aria-hidden="true">
              {r.ok ? <IconCheck width={12} height={12} /> : "!"}
            </span>
            <span className="ob-card-text">
              <span className="row-label">{r.label}</span>
              {r.detail && <span className="row-desc">{r.detail}</span>}
            </span>
            {!r.ok && r.fix && (
              <button className="btn" onClick={() => go(r.fix!)}>
                {t("Set up")}
              </button>
            )}
          </li>
        ))}
      </ul>

      {login === "off" || login === "on" || login === "needs_approval" ? (
        <label className="ob-toggle">
          <input type="checkbox" checked={login !== "off"} onChange={async (e) => setLogin(await api.setLoginItem(e.target.checked).catch(() => login))} />
          <span>
            <span className="row-label">{t("Open Apartee when I log in")}</span>
            {login === "needs_approval" && <span className="row-desc">{t("Allow Apartee in System Settings → General → Login Items.")}</span>}
          </span>
        </label>
      ) : null}

      <div className="ob-two">
        <div className="ob-card ob-shortcut">
          <span className="ob-keycaps">
            <kbd className="kbd-large">⌃</kbd>
            <kbd className="kbd-large">⇧</kbd>
            <kbd className="kbd-large">Space</kbd>
          </span>
          <span className="row-label">{t("Help me now")}</span>
        </div>
      </div>
    </>
  );
}
