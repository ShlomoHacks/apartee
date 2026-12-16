import { ENGINE_BYTES, formatMb } from "./format";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import type { ComponentType, SVGProps } from "react";
import type { ReactNode } from "react";
import { SupportDialog } from "./Support";
import { api, events, prefs, UpdateStatus, MasteryView, CopilotShows, CopilotShowsKey, ClaudeStatus, AnswerStyle, NudgeKind, NudgeSettings, CallPrefs, GoogleCalendar, ConsentMode, ConsentSetting, CopilotWindowPrefs, HelpShortcut, Settings, ShortcutKind, TeamVoice } from "./api";
import { acceleratorFromEvent, heldModifiers, useHelpShortcut } from "./useHelpShortcut";
import { announceAnswerStyle } from "./answerView";
import { AiChooser } from "./AiSettings";
import { CardTiming, CopilotTheme, readCopilotPrefs, saveCopilotPref, TextSize, useCopilotPrefs, WIDTH } from "./copilotPrefs";
import { Confirm, DropZone, Group, pickFile, Row, RowsError, RowsLoading, Segmented, Switch, useCopied } from "./ui";
import { getTheme, lang, locale, setLang, setTheme, t, Theme } from "./i18n";
import { SETTINGS_SEARCH_INDEX } from "./settingsSearchIndex";
import { CopilotPreview } from "./CopilotPreview";
import { IconBook, IconBulb, IconCalendar, IconChat, IconCheck, IconCopilot, IconFile, IconGlobe, IconKeyboard, IconLock, IconMic, IconSearch, IconSettings, IconShield, IconSpark, IconUser, IconUsers } from "./icons";

type Msg = { ok: boolean; text: string } | null;

/** A row whose control is an on/off switch, named by the row's label. */
function SwitchRow({
  label,
  description,
  on,
  onChange,
  disabled,
  children,
}: {
  label: string;
  description?: ReactNode;
  on: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
  /** Shown before the switch (a number field, a badge). */
  children?: ReactNode;
}) {
  return (
    <Row label={label} description={description}>
      {children}
      <Switch
        label={label}
        value={on ? "on" : "off"}
        disabled={disabled}
        onChange={(v) => onChange(v === "on")}
        options={[
          { value: "on", label: "" },
          { value: "off", label: "" },
        ]}
      />
    </Row>
  );
}

/** A row whose control is a choice between a few options, named by the row's label. */
function ChoiceRow<T extends string>({
  label,
  description,
  value,
  options,
  onChange,
  disabled,
  stack,
  tall,
}: {
  label: string;
  description?: ReactNode;
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (v: T) => void;
  disabled?: boolean;
  stack?: boolean;
  /** Room for drawn options (letters at their real size). */
  tall?: boolean;
}) {
  const control = <Segmented<T> label={label} value={value} options={options} onChange={onChange} disabled={disabled} />;
  return (
    <Row label={label} description={description} stack={stack}>
      {tall ? <div className="seg-tall">{control}</div> : control}
    </Row>
  );
}

/** An option that is drawn: the picture, then its name (`bare`: the picture alone, named for screen readers and on hover). */
function Art({ label, bare, children }: { label: string; bare?: boolean; children: ReactNode }) {
  if (bare)
    return (
      <span className="opt-art" role="img" aria-label={label} title={label}>
        {children}
      </span>
    );
  return (
    <span className="opt-art">
      <span className="opt-art-pic" aria-hidden="true">
        {children}
      </span>
      {label}
    </span>
  );
}

/** Light, dark, or half and half (following macOS). */
function themeOptions<T extends string>(): { value: T; label: ReactNode }[] {
  return [
    { value: "system" as T, label: <Art label={t("System")}><i className="swatch swatch-system" /></Art> },
    { value: "light" as T, label: <Art label={t("Light")}><i className="swatch swatch-light" /></Art> },
    { value: "dark" as T, label: <Art label={t("Dark")}><i className="swatch swatch-dark" /></Art> },
  ];
}

/** A small screen with the copilot drawn where it sits: a panel in the corner, or a band in the notch. */
function ScreenArt({ notch }: { notch?: boolean }) {
  return (
    <svg className="screen-art" width={26} height={17} viewBox="0 0 26 17" fill="none" aria-hidden="true">
      <rect x={0.75} y={0.75} width={24.5} height={15.5} rx={2.5} stroke="currentColor" strokeWidth={1.5} opacity={0.55} />
      {notch ? <rect x={8.5} y={0.75} width={9} height={4.5} rx={1.5} fill="currentColor" /> : <rect x={15.5} y={3.5} width={7} height={8} rx={1.5} fill="currentColor" />}
    </svg>
  );
}

/** An answer drawn as it is worded: one sentence to say, or short points. */
function AnswerArt({ bullets }: { bullets?: boolean }) {
  return (
    <svg width={18} height={14} viewBox="0 0 18 14" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" aria-hidden="true">
      {bullets ? (
        <path d="M1.5 2.5h.01M5.5 2.5h11M1.5 7h.01M5.5 7h8M1.5 11.5h.01M5.5 11.5h10" />
      ) : (
        <path d="M2.5 1.5h13a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H8l-3.5 3v-3h-2a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1Z" strokeLinejoin="round" />
      )}
    </svg>
  );
}

/** A state as a dot and a word: connected, not, or needing attention. */
function Status({ label, on, warn }: { label: string; on?: boolean; warn?: boolean }) {
  return (
    <span className={`conn-state${on ? " on" : warn ? " warn" : ""}`}>
      <i />
      {label}
    </span>
  );
}

/** Connected or not: a dot and one word. */
function ConnState({ on, warn }: { on: boolean; warn?: boolean }) {
  return <Status on={on} warn={warn} label={on ? t("Connected") : t("Not connected")} />;
}

const notSaved = (e: unknown) => t("Not saved: {error}", { error: String(e) });

/** Which calls are with someone outside: said the same way under "Which calls" and "Consent reminder". */
const fromInvite = () => t("From the invite. Calls not on your calendar count as outside.");

/** A row with a text area under it, named by the row's label. */
function TextAreaRow({
  label,
  description,
  children,
  above,
  ...area
}: {
  label: string;
  description?: ReactNode;
  /** The row's control (a button, "Saved"). */
  children?: ReactNode;
  /** Shown over the text area (what a button just did). */
  above?: ReactNode;
} & React.TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return (
    <>
      <Row label={label} description={description}>
        {children}
      </Row>
      <div className="row-extra">
        {above}
        <textarea className="field style-note" aria-label={label} {...area} />
      </div>
    </>
  );
}

const MODIFIERS = "⌃⌥⇧⌘";

/** A shortcut as keycaps ("⌃⇧Space": one cap per modifier, one for the key). */
function Keys({ combo, large }: { combo: string; large?: boolean }) {
  const chars = [...combo];
  const key = chars.filter((c) => !MODIFIERS.includes(c)).join("");
  return (
    <span className={`keys${large ? " large" : ""}`} role="img" aria-label={combo}>
      {chars
        .filter((c) => MODIFIERS.includes(c))
        .map((c) => (
          <kbd key={c}>{c}</kbd>
        ))}
      {key && <kbd>{key}</kbd>}
    </span>
  );
}

/** A whole number with its limits: saved as soon as it is valid, and brought back in range when left. */
function NumberField({
  value,
  min,
  max,
  step,
  disabled,
  label,
  onCommit,
}: {
  value: number;
  min: number;
  max: number;
  step: number;
  disabled?: boolean;
  label: string;
  onCommit: (n: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const settle = (raw: string) => {
    const n = Math.round(Number(raw));
    const next = raw.trim() !== "" && Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : value;
    setDraft(String(next));
    if (next !== value) onCommit(next);
  };
  return (
    <input
      type="number"
      className="field num-field"
      inputMode="numeric"
      min={min}
      max={max}
      step={step}
      value={draft}
      disabled={disabled}
      aria-label={label}
      onChange={(e) => {
        const raw = e.target.value;
        setDraft(raw);
        const n = Number(raw);
        if (raw.trim() !== "" && Number.isInteger(n) && n >= min && n <= max && n !== value) onCommit(n);
      }}
      onBlur={(e) => settle(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") settle(e.currentTarget.value);
      }}
    />
  );
}

/** The Settings sections (one subject each), in the order shown in the window's sidebar. */
export type SettingsSection = "general" | "ai" | "copilot" | "answers" | "calls" | "coaching" | "voices" | "shortcuts" | "connections" | "privacy";

type Section = {
  id: SettingsSection;
  label: () => string;
  icon: ComponentType<SVGProps<SVGSVGElement>>;
  /** The icon tile's colour (System Settings' coloured tiles). */
  tint: string;
};

const SECTIONS: Section[] = [
  {
    id: "general",
    label: () => t("General"),
    icon: IconSettings,
    tint: "#7d7d93",
  },
  {
    id: "ai",
    label: () => t("AI"),
    icon: IconSpark,
    tint: "#2b2bd9",
  },
  {
    id: "copilot",
    label: () => t("Copilot"),
    icon: IconCopilot,
    tint: "#ff4d2e",
  },
  {
    id: "answers",
    label: () => t("Answers"),
    icon: IconChat,
    tint: "#7a3fd1",
  },
  {
    id: "calls",
    label: () => t("Calls"),
    icon: IconCalendar,
    tint: "#1f7a4d",
  },
  {
    id: "coaching",
    label: () => t("Coaching"),
    icon: IconBulb,
    tint: "#e08a00",
  },
  {
    id: "voices",
    label: () => t("Team voices"),
    icon: IconUsers,
    tint: "#0d8aa8",
  },
  {
    id: "shortcuts",
    label: () => t("Shortcuts"),
    icon: IconKeyboard,
    tint: "#55556b",
  },
  {
    // What Apartee is connected to: Slack, Google Calendar, Claude.
    id: "connections",
    label: () => t("Connections"),
    icon: IconGlobe,
    tint: "#4a154b",
  },
  {
    id: "privacy",
    label: () => t("Privacy"),
    icon: IconShield,
    tint: "#3d3d5c",
  },
];

/** A section asked for by name, including the old ones (Appearance and About are in General now, Slack in Connections). */
function toSection(s: string | null | undefined): SettingsSection | null {
  if (!s) return null;
  const id = s === "appearance" || s === "about" ? "general" : s === "slack" ? "connections" : s === "account" ? "ai" : s;
  return SECTIONS.some((x) => x.id === id) ? (id as SettingsSection) : null;
}

/** For matching: lower case, without accents ("Réglages" is found by "reglages"). */
function fold(s: string): string {
  return s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase();
}

/**
 * The sections search finds: by their name, or by any word on their rows (labels, descriptions,
 * option names), in the interface language. The words come from settingsSearchIndex.ts, built
 * from this file by scripts/settings-search-index.mjs.
 */
function matchesQuery(q: string): SettingsSection[] {
  return SECTIONS.filter((x) =>
    [x.label(), ...(SETTINGS_SEARCH_INDEX[x.id] ?? [])].some((en) => fold(t(en).replace(/\{\w+\}/g, " ")).includes(q)),
  ).map((x) => x.id);
}

/** Rows already reported as missing from the search index (while developing). */
const notIndexed = new Set<string>();

/** The Settings window (⌘,). Opens on ?section=…&row=…, and moves when asked for another one. */
export function SettingsWindow() {
  const [asked, setAsked] = useState<{ section?: SettingsSection; row?: string; n: number }>(() => {
    const q = new URLSearchParams(window.location.search);
    return { section: toSection(q.get("section")) ?? undefined, row: q.get("row") ?? undefined, n: 0 };
  });
  useEffect(() => {
    const un = events.onSettingsSection(({ section, row }) => {
      const s = toSection(section);
      if (s) setAsked((a) => ({ section: s, row: row ?? undefined, n: a.n + 1 }));
    });
    return () => {
      un.then((f) => f());
    };
  }, []);
  return <SettingsView key={asked.n} section={asked.section} row={asked.row} />;
}

/**
 * Point at a row asked for by its English label (a link from the copilot, Home…): scroll to
 * it and light it up for a moment. Rows can arrive after the section opens, so it waits a
 * little for the row to show.
 */
function usePointAtRow(body: React.RefObject<HTMLDivElement | null>, row: string | undefined) {
  useEffect(() => {
    const root = body.current;
    if (!root || !row) return;
    const label = fold(t(row));
    let done = false;
    let clear: number | undefined;
    const find = () => {
      if (done) return;
      const el = [...root.querySelectorAll<HTMLElement>(".row")].find((r) => fold(r.querySelector(".row-label")?.textContent ?? "") === label);
      if (!el) return;
      done = true;
      watcher.disconnect();
      el.scrollIntoView({ block: "center" });
      el.classList.add("pointed");
      clear = window.setTimeout(() => el.classList.remove("pointed"), 2400);
    };
    const watcher = new MutationObserver(find);
    watcher.observe(root, { childList: true, subtree: true });
    const giveUp = window.setTimeout(() => watcher.disconnect(), 4000);
    find();
    return () => {
      watcher.disconnect();
      window.clearTimeout(giveUp);
      window.clearTimeout(clear);
    };
  }, [body, row]);
}

export function SettingsView({ onChange, section: initialSection, row }: { onChange?: () => void; section?: SettingsSection; row?: string }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [confirmWipe, setConfirmWipe] = useState(false);
  const [wipeModels, setWipeModels] = useState(false);
  const [wipeMsg, setWipeMsg] = useState<Msg>(null);

  const refresh = () =>
    api
      .getSettings()
      .then((s) => {
        setSettings(s);
        onChange?.();
      })
      .catch(() => {});
  useEffect(() => {
    refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [section, setSectionState] = useState<SettingsSection>(() => initialSection ?? toSection(prefs.get("settings.section")) ?? "general");
  const body = useRef<HTMLDivElement>(null);
  const setSection = (s: SettingsSection) => {
    prefs.set("settings.section", s);
    setSectionState(s);
    body.current?.scrollTo(0, 0);
  };
  const current = SECTIONS.find((x) => x.id === section) ?? SECTIONS[0];
  usePointAtRow(body, row);

  // Search: only the sections whose rows match stay in the sidebar, and the matching rows of
  // the open section are highlighted.
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const q = fold(query.trim());
  const matching = useMemo(() => (q ? matchesQuery(q) : null), [q]);
  const shown = matching === null ? SECTIONS : SECTIONS.filter((x) => matching.includes(x.id));
  // Typing moves to the first section that matches, when the open one doesn't.
  useEffect(() => {
    if (matching && matching.length > 0 && !matching.includes(section)) setSection(matching[0]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [matching]);
  // Highlight the rows, again as they load (some rows arrive after the section opens).
  useEffect(() => {
    const root = body.current;
    if (!root) return;
    const indexed = new Set((SETTINGS_SEARCH_INDEX[section] ?? []).map((en) => fold(t(en))));
    const mark = () => {
      for (const row of root.querySelectorAll<HTMLElement>(".row")) {
        const text = row.querySelector(".row-text")?.textContent ?? "";
        row.classList.toggle("search-hit", !!q && fold(text).includes(q));
        // While developing: a row search can't find from another section means the index is old.
        const label = row.querySelector(".row-label")?.textContent;
        if (import.meta.env.DEV && label && !row.classList.contains("rows-loading") && !indexed.has(fold(label)) && !notIndexed.has(label)) {
          notIndexed.add(label);
          console.warn(`[settings search] "${label}" isn't in settingsSearchIndex.ts: run node scripts/settings-search-index.mjs`);
        }
      }
    };
    mark();
    const watcher = new MutationObserver(mark);
    watcher.observe(root, { childList: true, subtree: true });
    return () => watcher.disconnect();
  }, [q, section]);
  const goToFirstHit = () => body.current?.querySelector(".search-hit")?.scrollIntoView({ block: "center", behavior: "smooth" });
  // ⌘F searches, like System Settings.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        search.current?.focus();
        search.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="settings-window">
      <aside className="sw-side">
        {/* Room for the traffic lights; drags the window. */}
        <div className="sw-titlebar" data-tauri-drag-region />
        <label className="sw-search">
          <IconSearch width={14} height={14} />
          <input
            ref={search}
            type="search"
            placeholder={t("Search")}
            aria-label={t("Search settings")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") goToFirstHit();
              if (e.key === "Escape") setQuery("");
            }}
          />
        </label>
        <nav className="sw-nav" aria-label={t("Settings")}>
          {shown.map((x) => {
            const Icon = x.icon;
            return (
              <button
                key={x.id}
                className={`sw-nav-item${x.id === section ? " active" : ""}`}
                aria-current={x.id === section ? "page" : undefined}
                onClick={() => setSection(x.id)}
              >
                <span className="sw-tile" style={{ background: x.tint }}>
                  <Icon width={14} height={14} strokeWidth={2.2} />
                </span>
                {x.label()}
              </button>
            );
          })}
        </nav>
        {matching !== null && matching.length === 0 && (
          <p className="sw-no-match" role="status">
            {t("No settings match “{query}”.", { query: query.trim() })}
          </p>
        )}
      </aside>

      <section className="sw-main">
        <header className="sw-head" data-tauri-drag-region>
          <h1 className="sw-title" data-tauri-drag-region>
            {current.label()}
          </h1>
        </header>
        <div className="sw-body" ref={body}>
          {section === "general" && (
            <>
              <AppearanceGroup />
              <Group title={t("Startup")} footer={t("Apartee keeps running in the menu bar.")}>
                <LoginRow />
              </Group>
              <Group title={t("About")}>
                <Row label={t("Version")}>
                  <span className="row-value">{settings?.app_version ?? "…"}</span>
                </Row>
                <UpdatesRow />
                <ContactSupportRow />
                <Row label={t("Welcome tour")}>
                  <button className="btn" onClick={() => api.restartWelcome().catch(() => {})}>
                    {t("Show again")}
                  </button>
                </Row>
              </Group>
            </>
          )}

          {section === "ai" && (
            <Group footer={t("Keys stay in this Mac's Keychain. Requests go straight from this Mac to the AI you choose.")}>
              <div className="row-extra">
                <AiChooser onSaved={setSettings} />
              </div>
            </Group>
          )}

          {section === "copilot" && (
            <>
              <CopilotPreview />
              <Group title={t("Look")}>
                <CopilotLookRows />
              </Group>
              <CopilotWindowGroup />
            </>
          )}

          {section === "answers" && (
            <>
              <CopilotPreview />
              <Group title={t("During a call")}>
                <CopilotShowsRows />
                <StrictAnswersRow />
              </Group>
              <Group title={t("Wording")}>
                <AnswerStyleRows />
              </Group>
              <Group title={t("Answers you know")}>
                <KnownAnswersRows />
              </Group>
            </>
          )}

          {section === "calls" && (
            <>
              <Group title={t("Starting calls")}>
                <CallStartRows />
              </Group>
              <Group title={t("Consent")}>
                <ConsentRow />
              </Group>
            </>
          )}

          {section === "coaching" && (
            <Group>
              <NudgeRows />
            </Group>
          )}

          {section === "voices" && <TeamVoicesGroup />}

          {section === "shortcuts" && (
            <Group footer={t("Shortcuts work from any app.")}>
              <ShortcutRow which="help" />
              <ShortcutRow which="copilot" />
              <ShortcutRow which="bookmark" />
            </Group>
          )}

          {section === "connections" && (
            <>
              {/* The Claude row is always there (add, remove, or why not), so this section is never empty. */}
              <Group>
                <GoogleCalendarRows />
                <ClaudeRows />
              </Group>
            </>
          )}

          {section === "privacy" && (
            <>
              <PrivacyGroup settings={settings} onSaved={refresh} />
              <Group title={t("Reset")}>
                <Row label={t("Delete everything")}>
                  <button className="btn danger" onClick={() => setConfirmWipe(true)}>
                    {t("Delete…")}
                  </button>
                </Row>
                {wipeMsg && <p className={`row-extra ${wipeMsg.ok ? "ok-text" : "error-text"}`}>{wipeMsg.text}</p>}
              </Group>
            </>
          )}
        </div>
      </section>

      {confirmWipe && (
        <Confirm
          title={t("Delete everything?")}
          body={
            <>
              <p>{t("Removed from this Mac: every prospect, call, brief, checklist, knowledge file, learned answer and setting.")}</p>
              <p>{t("Saved keys are removed too. This can't be undone.")}</p>
              <label className="wipe-models">
                <input type="checkbox" checked={wipeModels} onChange={(e) => setWipeModels(e.target.checked)} />{" "}
                {t("Also remove the speech model ({size}, downloaded again later)", { size: formatMb(ENGINE_BYTES) })}
              </label>
            </>
          }
          confirmLabel={t("Delete everything")}
          onCancel={() => setConfirmWipe(false)}
          onConfirm={async () => {
            setConfirmWipe(false);
            try {
              await api.deleteAllData(wipeModels);
              // This window's own saved settings go too; Apartee restarts by itself in a moment.
              try {
                for (const k of Object.keys(localStorage)) if (k.startsWith("apartee.")) localStorage.removeItem(k);
              } catch {
                /* ignore */
              }
              setWipeMsg({ ok: true, text: t("Apartee is starting again…") });
            } catch (e) {
              setWipeMsg({ ok: false, text: String(e) });
            }
          }}
        />
      )}
    </div>
  );
}

/** A global shortcut ("help me now", "bookmark", "copilot"), with a recorder: click Change, press the keys. */
function ShortcutRow({ which }: { which: ShortcutKind }) {
  const [current, setCurrent] = useState<HelpShortcut | null>(null);
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState("");
  // Only a refusal is said: a saved shortcut shows on its keycaps.
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.getShortcut(which).then(setCurrent).catch(() => {});
  }, [which]);

  const apply = async (accelerator: string) => {
    try {
      await api.setShortcut(which, accelerator);
      setCurrent(await api.getShortcut(which));
    } catch (e) {
      setError(String(e));
    }
  };

  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.type === "keyup") {
        setHeld(heldModifiers(e));
        return;
      }
      if (e.code === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        setRecording(false);
        setHeld("");
        return;
      }
      const accel = acceleratorFromEvent(e);
      if (!accel) {
        setHeld(heldModifiers(e));
        return;
      }
      setRecording(false);
      setHeld("");
      apply(accel);
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("keyup", onKey, true);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording]);

  const isDefault = current && current.accelerator === current.default_accelerator;

  return (
    <>
      <Row
        label={which === "help" ? t("Help me now") : which === "bookmark" ? t("Bookmark this moment") : t("Show or collapse the copilot")}
        description={
          recording && (
            <span className="keys-line">
              <Keys combo={MODIFIERS} /> {t("or an F-key alone")}
            </span>
          )
        }
      >
        <div className="inline">
          {recording ? (
            <span className="keys large recording-keys" aria-live="polite">
              {held ? <Keys combo={held} large /> : <kbd>{t("Press keys…")}</kbd>}
            </span>
          ) : (
            <Keys combo={current?.label ?? "…"} large />
          )}
          {recording ? (
            <button className="btn quiet" onClick={() => setRecording(false)}>
              {t("Cancel")} <kbd>esc</kbd>
            </button>
          ) : (
            <button
              className="btn"
              onClick={() => {
                setError(null);
                setRecording(true);
              }}
            >
              {t("Change")}
            </button>
          )}
          {!recording && current && !isDefault && (
            <button className="btn quiet" onClick={() => apply(current.default_accelerator)}>
              {t("Reset")}
            </button>
          )}
        </div>
      </Row>
      {error && <p className="row-extra error-text">{error}</p>}
    </>
  );
}

const ENROL_SECONDS = 12;

/** Your teammates' voices, recognised on every call and labelled Team. */
export function TeamVoicesGroup() {
  const [voices, setVoices] = useState<TeamVoice[] | null>(null);
  const [name, setName] = useState("");
  const [left, setLeft] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  // Only a failure is said: a saved voice shows in the list.
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const refresh = () => api.teamVoices().then(setVoices).catch(() => setVoices([]));
  useEffect(() => {
    refresh();
  }, []);
  if (!voices) return null;
  const who = name.trim();
  const nameLabel = t("Teammate's name");
  const importLabel = t("Import a voice memo");

  const done = async (p: Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await p;
      setName("");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      setLeft(null);
    }
  };

  const record = () => {
    setLeft(ENROL_SECONDS);
    const timer = window.setInterval(() => setLeft((s) => (s === null || s <= 1 ? (window.clearInterval(timer), 0) : s - 1)), 1000);
    done(api.enrolTeamVoice(who).finally(() => window.clearInterval(timer)));
  };

  return (
    <Group footer={t("Voices stay on this Mac.")}>
      {voices.map((v) => (
        <Row key={v.name} label={v.name} description={new Date(v.updated_at).toLocaleDateString(locale)}>
          <button className="btn" onClick={() => setRemoving(v.name)}>
            {t("Remove")}
          </button>
        </Row>
      ))}
      <div className="row team-voice-add">
        <input className="field" placeholder={nameLabel} aria-label={nameLabel} value={name} disabled={busy} onChange={(e) => setName(e.target.value)} />
        <button className="btn primary" disabled={!who || busy} onClick={record}>
          {left !== null ? t("Recording… {s} s", { s: left }) : t("Record {s} s", { s: ENROL_SECONDS })}
        </button>
        <DropZone
          className="team-voice-file"
          label={importLabel}
          accept=".m4a,.mp3,.wav,.aac,.flac,.ogg,audio/*"
          binary
          onFile={async (fileName, data) => {
            if (!who) {
              setError(t("Enter a name first."));
              return;
            }
            await done(api.enrolTeamVoiceFile(who, fileName, data));
          }}
        >
          <button className="btn" disabled={!who || busy} onClick={pickFile}>
            {importLabel}
          </button>
        </DropZone>
      </div>
      {left !== null && left > 0 && (
        <p className="row-extra hint-text">
          {t("Read aloud: “Hi, this is me. I'm recording my voice so Apartee can recognise me on our calls with prospects. One, two, three, four, five.”")}
        </p>
      )}
      {left === 0 && busy && <p className="row-extra hint-text">{t("Saving…")}</p>}
      {error && <p className="row-extra error-text">{error}</p>}
      {removing && (
        <Confirm
          title={t("Remove {name}'s voice?", { name: removing })}
          body={t("Names in past calls stay.")}
          confirmLabel={t("Remove")}
          onCancel={() => setRemoving(null)}
          onConfirm={async () => {
            await api.deleteTeamVoice(removing);
            setRemoving(null);
            refresh();
          }}
        />
      )}
    </Group>
  );
}

/** Interface language and light/dark theme. */
function AppearanceGroup() {
  const [theme, setThemeState] = useState<Theme>(getTheme());
  return (
    <Group title={t("Appearance")}>
      <ChoiceRow
        label={t("Language")}
        value={lang}
        onChange={(l) => l !== lang && setLang(l)}
        options={[
          { value: "en", label: "English" },
          { value: "fr", label: "Français" },
          { value: "es", label: "Español" },
        ]}
      />
      <ChoiceRow<Theme>
        label={t("Theme")}
        value={theme}
        onChange={(v) => {
          setTheme(v);
          setThemeState(v);
        }}
        options={themeOptions<Theme>()}
      />
    </Group>
  );
}

/** One kind of data in the "What leaves this Mac" table: what it is, where it goes, and whether it is kept (or its switch). */
function LeavesRow({
  icon: Icon,
  label,
  note,
  description,
  kept,
  toggle,
  children,
}: {
  icon: ComponentType<SVGProps<SVGSVGElement>>;
  label: string;
  /** A second line under the name. */
  note?: ReactNode;
  /** Where it goes. */
  description: ReactNode;
  kept?: ReactNode;
  toggle?: { on: boolean; onChange: (on: boolean) => void };
  children?: ReactNode;
}) {
  return (
    <div className="row leaves-row" role="row">
      <div className="row-text">
        <div className="leaves-what" role="cell">
          <Icon width={15} height={15} aria-hidden="true" />
          <div>
            <div className="row-label">{label}</div>
            {note && <div className="row-desc">{note}</div>}
          </div>
        </div>
        <div className="leaves-to" role="cell">
          {description}
        </div>
      </div>
      <div className={`leaves-kept${toggle ? " end" : ""}`} role="cell">
        {kept}
        {children}
        {toggle && (
          <Switch
            label={label}
            value={toggle.on ? "on" : "off"}
            onChange={(v) => toggle.onChange(v === "on")}
            options={[
              { value: "on", label: "" },
              { value: "off", label: "" },
            ]}
          />
        )}
      </div>
    </div>
  );
}

/** A group whose rows are a table of data: what, where it goes, and whether it is kept. */
function LeavesTable({ title, footer, head, children }: { title: string; footer: string; head?: boolean; children: ReactNode }) {
  return (
    <Group title={title} footer={footer}>
      <div className="leaves" role="table" aria-label={title}>
        {head && (
          <div className="leaves-head" role="row">
            <span role="columnheader">{t("Data")}</span>
            <span role="columnheader">{t("Goes to")}</span>
            <span role="columnheader">{t("Kept")}</span>
          </div>
        )}
        {children}
      </div>
    </Group>
  );
}

/** What leaves this Mac, as a table (card 0.2). With a local AI: nothing. */
function PrivacyGroup({ settings }: { settings: Settings | null; onSaved: () => void }) {
  if (!settings) return null;
  const local = settings.ai.kind === "local";
  const to = !settings.has_api_key ? t("The AI you choose") : local ? t("Your local AI, on this Mac") : settings.provider_label;
  // What goes to the AI: four things for answers, only while the copilot is on, then the transcript for the recap.
  const sent: { icon: ComponentType<SVGProps<SVGSVGElement>>; label: string; note?: string; kept?: string }[] = [
    { icon: IconChat, label: t("Last transcript lines") },
    { icon: IconBook, label: t("Matching knowledge passages") },
    { icon: IconUser, label: t("Prospect brief") },
    { icon: IconCheck, label: t("Checklist") },
    { icon: IconFile, label: t("Whole transcript"), note: t("To write the recap"), kept: t("Text only, never audio") },
  ];
  const kept = local ? t("Never leaves this Mac") : t("Your provider's terms");
  return (
    <LeavesTable head title={t("What leaves this Mac")} footer={t("No account, no usage data, no crash reports: Apartee itself receives nothing.")}>
      <LeavesRow
        icon={IconMic}
        label={t("Audio")}
        note={t("Turned into text here")}
        description={
          <span className="leaves-never">
            <IconLock width={12} height={12} aria-hidden="true" />
            {t("Never leaves this Mac")}
          </span>
        }
        kept={t("Never saved")}
      />
      {sent.map((x, i) => (
        <Fragment key={x.label}>
          {(i === 0 || i === 4) && (
            <div className="leaves-when" role="row">
              <span role="cell">{i === 0 ? t("While the copilot is on") : t("After the call")}</span>
              <span role="cell">{to}</span>
              <span role="cell">{i === 0 ? kept : ""}</span>
            </div>
          )}
          <LeavesRow icon={x.icon} label={x.label} note={x.note} description="" kept={i < 4 ? "" : local ? kept : (x.kept ?? kept)} />
        </Fragment>
      ))}
    </LeavesTable>
  );
}

/** Settings → Calls → Consent reminder (build plan, card 1.4). */
function ConsentRow() {
  const [s, setS] = useState<ConsentSetting | null>(null);
  const [msg, setMsg] = useState<Msg>(null);
  useEffect(() => {
    api
      .consentSetting()
      .then(setS)
      .catch(() => {});
  }, []);
  if (!s) return null;
  return (
    <>
      <ChoiceRow<ConsentMode>
        label={t("Consent reminder")}
        description={
          <>
            {t("A line to say, and a notice for the chat.")}
          </>
        }
        value={s.mode}
        onChange={async (mode) => {
          setMsg(null);
          try {
            setS(await api.setConsentSetting(mode));
          } catch (e) {
            setMsg({ ok: false, text: String(e) });
          }
        }}
        options={[
          { value: "every_call", label: t("Every call") },
          { value: "external_only", label: t("Outside the company") },
          { value: "off", label: t("Off") },
        ]}
      />
      {s.mode === "external_only" && <p className="row-extra hint-text">{fromInvite()}</p>}
      {s.mode === "off" && <p className="row-extra hint-text">{t("Only if you handle consent another way.")}</p>}
      {msg && <p className={`row-extra ${msg.ok ? "ok-text" : "error-text"}`}>{msg.text}</p>}
    </>
  );
}

/**
 * Settings → Connections → Claude (card 16.2): Apartee as a local MCP server in Claude Desktop,
 * read only. Claude starts it when it needs it; nothing goes through Apartee's servers.
 */
function ClaudeRows() {
  const [s, setS] = useState<ClaudeStatus | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const [copied, markCopied] = useCopied();
  const [failed, setFailed] = useState(false);
  const load = () => {
    setFailed(false);
    api.claudeStatus().then(setS).catch(() => setFailed(true));
  };
  useEffect(load, []);
  if (!s) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const toggle = async (on: boolean) => {
    setMsg(null);
    try {
      const next = await api.connectClaude(on);
      setS(next);
      setMsg(t("Quit and reopen Claude."));
    } catch (e) {
      setMsg(String(e));
    }
  };
  return (
    <>
      <Row
        label={t("Use your calls in Claude")}
        description={
          <>
            {!s.installed && <div>{t("Install Claude Desktop first.")}</div>}
            <div>{t("Read only: prospects, calls, recaps, follow-ups, open questions.")}</div>
            <div>{t("Only what Claude sends to its AI leaves this Mac. Nothing passes through Apartee.")}</div>
          </>
        }
      >
        <ConnState on={s.connected} />
        {s.connected ? (
          <button className="btn" onClick={() => toggle(false)}>
            {t("Remove")}
          </button>
        ) : (
          <button className="btn primary" disabled={!s.installed} onClick={() => toggle(true)}>
            {t("Add to Claude")}
          </button>
        )}
      </Row>
      {(
        <>
          {msg && <p className="row-extra hint-text" role="status">{msg}</p>}
          <div className="row-extra">
            <span className="hint-text">{"Claude Code:"}</span>
            <div className="inline">
              <code className="claude-cmd">{s.claude_code_command}</code>
              <button
                className="btn small-btn"
                onClick={async () => {
                  await api.copyText(s.claude_code_command).catch(() => navigator.clipboard.writeText(s.claude_code_command));
                  markCopied();
                }}
              >
                {copied ? t("Copied") : t("Copy")}
              </button>
            </div>
          </div>
        </>
      )}
    </>
  );
}

/**
 * Settings → Answers → Answers you know: questions shown as a single line ("You know this ·
 * Show"), from "I know this" on a card or answered well on 3 calls; and the switch that makes
 * mastered ones quiet by themselves (off by default).
 */
/** Settings → Answers → During a call: what appears by itself. What the rep asks for always shows. */
function CopilotShowsRows() {
  const [s, setS] = useState<CopilotShows | null>(null);
  const [failed, setFailed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const helpShortcut = useHelpShortcut();
  const load = () => {
    setFailed(false);
    api.copilotShows().then(setS).catch(() => setFailed(true));
  };
  useEffect(load, []);
  if (!s) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const set = (key: CopilotShowsKey, on: boolean) => {
    setError(null);
    api
      .setCopilotShows(key, on)
      .then(setS)
      .catch((e) => setError(notSaved(e)));
  };
  return (
    <>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      <ChoiceRow<"auto" | "ask">
        label={t("Answers")}
        description={
          s.answers ? undefined : (
            <span className="keys-line">
              <kbd>{helpShortcut}</kbd> {t("Ask about the last minute")}
            </span>
          )
        }
        value={s.answers ? "auto" : "ask"}
        onChange={(v) => set("answers", v === "auto")}
        options={[
          { value: "auto", label: t("Automatic") },
          { value: "ask", label: t("When I ask") },
        ]}
      />
      <SwitchRow
        label={t("Show battlecards automatically")}
        on={s.battlecards}
        onChange={(on) => set("battlecards", on)}
      />
      {/* Off: a saved answer shows word for word only when short; on: in full, however long. */}
      <SwitchRow
        label={t("Show saved answers exactly as written")}
        on={s.exact}
        onChange={(on) => set("exact", on)}
      />
    </>
  );
}

/**
 * Settings → Answers → During a call → Only answers with a source (web app audit 1.9): every
 * line of an answer must point at your team's knowledge; one that points at nothing is left
 * out instead of shown as "No source". Fewer answers, none unbacked. From the next call.
 */
function StrictAnswersRow() {
  const [on, setOn] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.strictAnswers().then(setOn).catch(() => setOn(false));
  }, []);
  if (on === null) return null;
  return (
    <>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      <SwitchRow
        label={t("Only answers with a source")}
        description={on ? t("A line your knowledge doesn't back is left out. From the next call.") : t("Off: such a line shows, marked No source.")}
        on={on}
        onChange={(v) => {
          setError(null);
          setOn(v);
          api
            .setStrictAnswers(v)
            .then(setOn)
            .catch((e) => {
              setOn(!v);
              setError(notSaved(e));
            });
        }}
      />
    </>
  );
}

function KnownAnswersRows() {
  const [m, setM] = useState<MasteryView | null>(null);
  const [failed, setFailed] = useState(false);
  const load = () => {
    setFailed(false);
    api.masteryView().then(setM).catch(() => setFailed(true));
  };
  useEffect(load, []);
  if (!m) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const act = (action: "show_again" | "accept" | "decline" | "auto", id?: string, on?: boolean) =>
    api
      .setMastery(action, id, on)
      .then(setM)
      .catch(() => {});
  return (
    <>
      <SwitchRow
        label={t("Quiet answers for what I know")}
        description={
          m.auto
            ? t("One line after 3 good answers, except prices, security, roadmap and legal.")
            : t("Off: Apartee asks after a recap first.")
        }
        on={m.auto}
        onChange={(on) => act("auto", undefined, on)}
      />
      {m.proposals.map((q) => (
        <Row key={q.id} label={q.question} description={answeredWell(q.calls)}>
          <div className="inline">
            <button className="btn primary" onClick={() => act("accept", q.id)}>
              {t("Show as one line")}
            </button>
            <button className="btn" onClick={() => act("decline", q.id)}>
              {t("Not now")}
            </button>
          </div>
        </Row>
      ))}
      {m.quiet.length === 0 ? (
        <p className="row-extra hint-text">{t("None yet. Press “I know this” on an answer.")}</p>
      ) : (
        m.quiet.map((q) => (
          <Row key={q.id} label={q.question} description={q.known ? t("Marked as known.") : answeredWell(q.calls)}>
            <button className="btn" onClick={() => act("show_again", q.id)}>
              {t("Show again")}
            </button>
          </Row>
        ))
      )}
    </>
  );
}

const answeredWell = (n: number) => t("Answered well on {n} calls.", { n });

/** The copilot's answer text, in points, for each size (the same sizes as the copilot's own style sheet). */
const ANSWER_POINTS: Record<TextSize, number> = { small: 15, medium: 17, large: 20 };

/** Settings → Copilot → Look: text size, card timing, width, theme and the transcript line (build plan, cards 3.5 and 3.6). */
function CopilotLookRows() {
  // Follows changes from the copilot too (dragging its edge).
  const live = useCopilotPrefs();
  const [p, setP] = useState(readCopilotPrefs);
  useEffect(() => setP(live), [live]);
  const set = <K extends "textSize" | "timing" | "width" | "theme" | "transcript">(
    key: K,
    value: K extends "width" ? number : K extends "textSize" ? TextSize : K extends "theme" ? CopilotTheme : K extends "transcript" ? boolean : CardTiming,
  ) => {
    saveCopilotPref(key, value as never);
    setP(readCopilotPrefs());
  };
  const letter = (size: TextSize) => <span style={{ fontSize: ANSWER_POINTS[size] }}>A</span>;
  return (
    <>
      <ChoiceRow<TextSize>
        label={t("Answer text size")}
        tall
        value={p.textSize}
        onChange={(v) => set("textSize", v)}
        options={[
          { value: "small", label: <Art bare label={t("Small")}>{letter("small")}</Art> },
          { value: "medium", label: <Art bare label={t("Medium")}>{letter("medium")}</Art> },
          { value: "large", label: <Art bare label={t("Large")}>{letter("large")}</Art> },
        ]}
      />
      <ChoiceRow<CardTiming>
        label={t("Card timing")}
        description={p.timing === "keep" ? t("Or until the next answer, or 2 minutes.") : t("Hover an answer to keep it.")}
        value={p.timing}
        onChange={(v) => set("timing", v)}
        options={[
          { value: "keep", label: t("Until I close it") },
          { value: "auto", label: t("After reading time") },
        ]}
      />
      <Row label={t("Copilot width")}>
        <input
          type="range"
          className="width-slider"
          min={WIDTH.min}
          max={WIDTH.max}
          step={10}
          value={p.width}
          onChange={(e) => set("width", Number(e.target.value))}
          aria-label={t("Copilot width")}
        />
        <span className="row-value">{p.width}</span>
        {p.width !== WIDTH.default && (
          <button className="btn" onClick={() => set("width", WIDTH.default)}>
            {t("Reset")}
          </button>
        )}
      </Row>
      <ChoiceRow<CopilotTheme>
        label={t("Copilot theme")}
        value={p.theme}
        onChange={(v) => set("theme", v)}
        // The same order as Appearance's theme (audit F.8).
        options={themeOptions<CopilotTheme>()}
      />
      <SwitchRow label={t("Show the live transcript")} on={p.transcript} onChange={(on) => set("transcript", on)} />
    </>
  );
}

/** Settings → Copilot → Window: screen shares, placement, display and hiding, kept by the Mac side (cards 4.5–4.7). */
function CopilotWindowGroup() {
  const [win, setWin] = useState<CopilotWindowPrefs | null>(null);
  useEffect(() => {
    api
      .copilotWindowPrefs()
      .then(setWin)
      .catch(() => {});
  }, []);
  // A failed save is said, not lost (audit F.8).
  const [winError, setWinError] = useState<string | null>(null);
  const setWinPref = (key: "in_shares" | "hide_behind_main" | "show_on" | "placement" | "notes_close", value: boolean | string) => {
    setWinError(null);
    return api
      .setCopilotWindowPref(key, value)
      .then(setWin)
      .catch((e) => setWinError(notSaved(e)));
  };
  if (!win) return null;
  return (
    <Group title={t("Window")}>
      {winError && (
        <p className="error-text" role="alert">
          {winError}
        </p>
      )}
      <SwitchRow
        label={t("Show Apartee in screen shares")}
        description={t("Screenshots and recordings too.")}
        on={win.in_shares}
        onChange={(on) => setWinPref("in_shares", on)}
      />
      <ChoiceRow<CopilotWindowPrefs["placement"]>
        label={t("Where the copilot appears")}
        description={
          win.placement !== "notch" ? undefined : win.notch.has_notch ? t("Hover it to open.") : t("No notch here: it docks top centre.")
        }
        value={win.placement}
        onChange={(v) => setWinPref("placement", v)}
        options={[
          { value: "floating", label: <Art label={t("Floating window")}><ScreenArt /></Art> },
          { value: "notch", label: <Art label={t("In the notch")}><ScreenArt notch /></Art> },
        ]}
      />
      {win.placement !== "notch" && (
        <ChoiceRow<CopilotWindowPrefs["show_on"]>
          label={t("Show the copilot on")}
          description={
            <span className="keys-line">
              <Keys combo="⌃⌥⇧←↑↓→" /> {t("Move it")}
              <Keys combo="⌃⌥⇧0" /> {t("Back to the corner")}
            </span>
          }
          // The two long choices under the text, not squeezing it (audit F.8).
          stack
          value={win.show_on}
          onChange={(v) => setWinPref("show_on", v)}
          options={[
            { value: "this", label: t("Where I left it") },
            { value: "meeting", label: t("The meeting's display") },
          ]}
        />
      )}
      <SwitchRow label={t("Hide it behind the Apartee window")} on={win.hide_behind_main} onChange={(on) => setWinPref("hide_behind_main", on)} />
      <SwitchRow
        label={t("Close the notes after each note")}
        description={
          <span className="keys-line">
            <Keys combo="⌃⇧N" /> {t("Take notes")}
          </span>
        }
        on={win.notes_close}
        onChange={(on) => setWinPref("notes_close", on)}
      />
    </Group>
  );
}

/** Settings → Calls: what happens when a call starts, which calls, and the calendar (build plan, cards 6.1–6.5). */
function CallStartRows() {
  const [p, setP] = useState<CallPrefs | null>(null);
  const [asking, setAsking] = useState(false);
  // A development run started from another app: macOS asks that app, which may not declare calendar use.
  const [launchedFrom, setLaunchedFrom] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const load = () =>
    api
      .callPrefs()
      .then((x) => {
        setP(x);
        setFailed(false);
      })
      .catch(() => setFailed(true));
  useEffect(() => {
    load();
    // Back from System Settings: read the calendar state again.
    window.addEventListener("focus", load);
    const un = events.onCallPrefsChanged(load);
    return () => {
      window.removeEventListener("focus", load);
      un.then((f) => f());
    };
  }, []);
  if (!p) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const set = (key: "when" | "which" | "calendars" | "auto_prospects" | "forget_app" | "forget_meeting" | "forget_always", value: string | string[] | boolean | null) =>
    api
      .setCallPref(key, value)
      .then(setP)
      .catch(() => {});
  const chosen = p.chosen ?? p.calendars.map((c) => c.id);
  const calendarsLabel = t("Calendars that count");
  const remove = t("Remove");
  return (
    <>
      <ChoiceRow<CallPrefs["when"]>
        label={t("When a call starts")}
        description={t("Noticed when a meeting app or browser uses the microphone for 10 seconds. Apartee never reads your screen or other apps.")}
        value={p.when}
        onChange={(v) => set("when", v)}
        options={[
          { value: "ask", label: t("Ask me") },
          { value: "auto", label: t("Start automatically") },
          { value: "nothing", label: t("Do nothing") },
        ]}
      />
      {p.when === "auto" && <p className="row-extra hint-text">{t("Stops when the call ends.")}</p>}
      <ChoiceRow<CallPrefs["which"]>
        label={t("Which calls")}
        description={p.which === "external" ? fromInvite() : undefined}
        value={p.which}
        onChange={(v) => set("which", v)}
        options={[
          { value: "all", label: t("All") },
          { value: "external", label: t("Only outside my company") },
        ]}
      />
      <Row label={t("Calendar")} description={t("Read from the Mac's Calendar app. Nothing leaves your Mac.")}>
        <Status on={p.calendar === "granted"} warn={p.calendar !== "granted" && p.calendar !== "not_determined"} label={p.calendar === "granted" ? t("On") : t("Off")} />
        {p.calendar === "not_determined" && (
          <button
            className="btn"
            disabled={asking}
            onClick={async () => {
              setAsking(true);
              await api.calendarRequestAccess().catch(() => false);
              setAsking(false);
              const after = await api.callPrefs().catch(() => null);
              if (after?.calendar === "not_determined") setLaunchedFrom(await api.calendarLaunchedFrom().catch(() => null));
              load();
            }}
          >
            {asking ? t("Waiting for macOS…") : t("Allow calendar access")}
          </button>
        )}
        {p.calendar !== "not_determined" && p.calendar !== "granted" && (
          <button className="btn" onClick={() => api.openPrivacySettings("calendars").catch(() => {})}>
            {t("Open System Settings")}
          </button>
        )}
      </Row>
      {/* Only a development run can get here: the installed app is never "started from" another app. */}
      {import.meta.env.DEV && launchedFrom && p.calendar === "not_determined" && (
        // For developers only, so not translated.
        <p className="hint-text row-extra">{`Started from ${launchedFrom}: macOS asks ${launchedFrom} for the calendar, and it can't use it. The installed app prompts normally.`}</p>
      )}
      <SwitchRow
        label={t("Create prospects from my calendar")}
        description={t("Meetings today or tomorrow: acme.com becomes Acme. Free-mail guests don't count.")}
        on={p.auto_prospects}
        onChange={(on) => set("auto_prospects", on)}
      />
      {p.calendars.length > 1 && (
        <div className="row-extra calendar-pick" role="group" aria-label={calendarsLabel}>
          <span className="hint-text">{calendarsLabel}</span>
          {p.calendars.map((c) => (
            <label key={c.id} className="calendar-choice">
              <input
                type="checkbox"
                checked={chosen.includes(c.id)}
                onChange={(e) => {
                  const next = e.target.checked ? [...chosen, c.id] : chosen.filter((x) => x !== c.id);
                  set("calendars", next.length === p.calendars.length ? null : next);
                }}
              />{" "}
              {c.title}
              {c.account && <span className="hint-text"> · {c.account}</span>}
            </label>
          ))}
        </div>
      )}
      {/* What the call card's ✕ remembered, to undo (the card itself never asks again). */}
      {(p.ignored_apps?.length || p.ignored_meetings?.length || p.always_start?.length) ? (
        <Row label={t("Remembered from the call card")} stack>
          <ul className="remembered-list">
            {p.always_start?.map(([id, name]) => (
              <li key={`always-${id}`}>
                <span>{t("Always start for {name}", { name })}</span>
                <button className="link-btn" onClick={() => set("forget_always", id)}>
                  {remove}
                </button>
              </li>
            ))}
            {p.ignored_meetings?.map((m) => (
              <li key={`meeting-${m.id}`}>
                <span>{t("Never for “{title}”", { title: m.title || t("this meeting") })}</span>
                <button className="link-btn" onClick={() => set("forget_meeting", m.id)}>
                  {remove}
                </button>
              </li>
            ))}
            {p.ignored_apps?.map((a) => (
              <li key={`app-${a}`}>
                <span>{t("Never in {app}", { app: a })}</span>
                <button className="link-btn" onClick={() => set("forget_app", a)}>
                  {remove}
                </button>
              </li>
            ))}
          </ul>
        </Row>
      ) : null}
    </>
  );
}

/** Settings → Connections → Google Calendar: shown only where connecting a Google account is offered. */
function GoogleCalendarRows() {
  const [p, setP] = useState<CallPrefs | null>(null);
  useEffect(() => {
    const load = () =>
      api
        .callPrefs()
        .then(setP)
        .catch(() => {});
    load();
    window.addEventListener("focus", load);
    const un = events.onCallPrefsChanged(load);
    return () => {
      window.removeEventListener("focus", load);
      un.then((f) => f());
    };
  }, []);
  if (!p?.google.available) return null;
  return <GoogleCalendarRow g={p.google} onChange={setP} />;
}

/**
 * Settings → Connections → Google Calendar (build plan, card 14.1): for a Google account that isn't
 * in the Mac's Calendar app. Signed in with Google in the browser, read-only, read on this Mac.
 */
function GoogleCalendarRow({ g, onChange }: { g: GoogleCalendar; onChange: (p: CallPrefs) => void }) {
  const [refreshing, setRefreshing] = useState(false);
  const [busy, setBusy] = useState<"connecting" | "disconnecting" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const connect = async () => {
    setBusy("connecting");
    setError(null);
    try {
      onChange(await api.googleCalendarConnect());
    } catch (e) {
      const s = String(e);
      if (!/cancelled/.test(s))
        setError(
          /access_denied/.test(s)
            ? t("Access refused in the browser.")
            : /timed_out/.test(s)
              ? t("Sign-in timed out. Try again.")
              : t("Couldn't connect. Check your connection."),
        );
    }
    setBusy(null);
  };
  const connected = !!g.email && !g.needs_reconnect;
  return (
    <>
      <Row
        label={t("Google Calendar")}
        description={
          <>
              {busy === "connecting" ? (
                <div>{t("Finish in your browser.")}</div>
              ) : connected ? (
                <div>{g.email}</div>
              ) : g.needs_reconnect ? (
                <div>{t("Google stopped the connection for {email}.", { email: g.email ?? "" })}</div>
              ) : (
                <div>{t("For accounts not in the Mac's Calendar app.")}</div>
              )}
              <div>{t("Read-only, read on this Mac. Nothing goes through Apartee's servers.")}</div>
          </>
        }
      >
          <>
            <ConnState on={connected} warn={g.needs_reconnect} />
            {busy === "connecting" ? (
              <button className="btn" onClick={() => api.googleCalendarCancel().catch(() => {})}>
                {t("Cancel")}
              </button>
            ) : connected ? (
              <button
                className="btn"
                disabled={busy !== null}
                onClick={async () => {
                  setBusy("disconnecting");
                  setError(null);
                  await api
                    .googleCalendarDisconnect()
                    .then(onChange)
                    .catch(() => setError(t("Couldn't disconnect. Try again.")));
                  setBusy(null);
                }}
              >
                {busy === "disconnecting" ? t("Disconnecting…") : t("Disconnect")}
              </button>
            ) : (
              <button className="btn" onClick={connect}>
                {g.needs_reconnect ? t("Connect again") : t("Connect")}
              </button>
            )}
          </>
      </Row>
      {connected && busy === null && (
        <p className="row-extra hint-text">
          {t("Read every 5 minutes.")}{" "}
          {g.synced_at
            ? t("Last read: {when}.", { when: new Date(g.synced_at).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" }) })
            : t("Not read yet.")}{" "}
          {g.error && !g.synced_at && t("Google didn't answer.")}{" "}
          <button
            className="link-btn"
            disabled={refreshing}
            onClick={async () => {
              setRefreshing(true);
              await api
                .googleCalendarRefresh()
                .then(onChange)
                .catch(() => {});
              setRefreshing(false);
            }}
          >
            {refreshing ? t("Refreshing…") : t("Refresh now")}
          </button>
        </p>
      )}
      {error && (
        <p className="row-extra hint-text" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

/** Settings → General → Open at login (build plan, card 7.7). */
function LoginRow() {
  const [s, setS] = useState<string | null>(null);
  useEffect(() => {
    api
      .loginItemStatus()
      .then(setS)
      .catch(() => setS("unavailable"));
  }, []);
  if (!s || s === "unavailable") return null;
  return (
    <SwitchRow
      label={t("Open at login")}
      description={s === "needs_approval" ? t("Allow it in System Settings → Login Items.") : undefined}
      on={s === "on" || s === "needs_approval"}
      onChange={async (on) => setS(await api.setLoginItem(on).catch(() => s))}
    />
  );
}

/**
 * Settings → Coaching → Coaching nudges (build plan, card 8.2): each on or off, with its threshold
 * as a number and its unit. `options` gives the range (first to last) and the step.
 */
const beforeEnd = () => t("min before the end");
const NUDGE_ROWS: { kind: NudgeKind; label: () => string; unit?: () => string; desc?: () => string; options: number[] }[] = [
  { kind: "talk_ratio", label: () => t("Talk ratio"), unit: () => t("% of the last 10 min"), options: [50, 60, 70, 80, 90] },
  { kind: "monologue", label: () => t("Monologue"), unit: () => t("min"), options: [1, 2, 3, 4, 5] },
  { kind: "required_open", label: () => t("Required items still open"), unit: beforeEnd, options: [5, 10, 15, 20] },
  { kind: "dont_know", label: () => t("“I don't know”"), desc: () => t("Without an offer to follow up."), options: [] },
  { kind: "next_step", label: () => t("No next step"), unit: beforeEnd, options: [3, 5, 10, 15] },
];

function NudgeRows() {
  const [s, setS] = useState<NudgeSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const load = () => {
    setFailed(false);
    api
      .nudgeSettings()
      .then(setS)
      .catch(() => setFailed(true));
  };
  useEffect(load, []);
  if (!s) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const set = async (kind: NudgeKind | null, on: boolean, threshold: number) => {
    setError(null);
    try {
      setS(await api.setNudgeRule(kind, on, threshold));
    } catch (e) {
      setError(String(e));
    }
  };
  return (
    <>
      <Row label={t("Coaching nudges")} description={t("At most one every 3 minutes, worked out on this Mac.")}>
        {s.personal && (
          <button className="btn quiet" onClick={() => set(null, true, 0)}>
            {t("Reset")}
          </button>
        )}
      </Row>
      {NUDGE_ROWS.map((n) => {
        const r = s.rules[n.kind];
        const [min, max] = [n.options[0], n.options[n.options.length - 1]];
        return (
          <SwitchRow key={n.kind} label={n.label()} description={n.desc?.()} on={r.on} onChange={(on) => set(n.kind, on, r.threshold)}>
            {n.unit && r.on && (
              <label className="num-unit">
                <NumberField
                  value={r.threshold}
                  min={Math.min(min, r.threshold)}
                  max={Math.max(max, r.threshold)}
                  step={n.kind === "talk_ratio" ? 5 : 1}
                  label={t("{name} threshold", { name: n.label() })}
                  onCommit={(v) => set(n.kind, r.on, v)}
                />
                {n.unit()}
              </label>
            )}
          </SwitchRow>
        );
      })}
      {error && <p className="error-text row-extra">{error}</p>}
    </>
  );
}

/** Settings → Answers: how answers are worded (build plan, card 10.2). Never changes where answers come from. */
function AnswerStyleRows() {
  const [s, setS] = useState<AnswerStyle | null>(null);
  const [note, setNote] = useState("");
  const [voice, setVoice] = useState("");
  const [saved, setSaved] = useState(false);
  const [learning, setLearning] = useState(false);
  const [failed, setFailed] = useState(false);
  // Why "Learn from my calls" failed, said right under its button. What it learned shows in the text area.
  const [learnError, setLearnError] = useState<string | null>(null);
  const load = () => {
    setFailed(false);
    api
      .answerStyle()
      .then((x) => {
        setS(x);
        setNote(x.note);
        setVoice(x.voice);
      })
      .catch(() => setFailed(true));
  };
  useEffect(load, []);
  const [saveError, setSaveError] = useState<string | null>(null);
  if (!s) return failed ? <RowsError onRetry={load} /> : <RowsLoading />;
  const save = async (next: AnswerStyle) => {
    setSaveError(null);
    const r = await api.setAnswerStyle(next).catch((e) => {
      // Said, not lost (audit F.8).
      setSaveError(notSaved(e));
      return null;
    });
    if (r) {
      setS(r);
      setNote(r.note);
      setVoice(r.voice);
      announceAnswerStyle(r);
      setSaved(true);
      window.setTimeout(() => setSaved(false), 1500);
    }
  };
  const learn = async () => {
    setLearnError(null);
    setLearning(true);
    try {
      const r = await api.learnVoice();
      setS(r.style);
      setVoice(r.style.voice);
    } catch (e) {
      const few = /not_enough_calls:(\d+):(\d+)/.exec(String(e));
      setLearnError(
        few
          ? t("Not enough calls yet: {n} of {min}, listen-only excluded.", { n: few[1], min: few[2] })
          : t("Couldn't learn your voice: {error}", { error: String(e) }),
      );
    } finally {
      setLearning(false);
    }
  };
  return (
    <>
      {saveError && (
        <p className="error-text" role="alert">
          {saveError}
        </p>
      )}
      <ChoiceRow<AnswerStyle["view"]>
        label={t("Answer style")}
        value={s.view}
        onChange={(v) => save({ ...s, view: v })}
        options={[
          { value: "spoken", label: <Art label={t("Spoken")}><AnswerArt /></Art> },
          { value: "bullets", label: <Art label={t("Bullets")}><AnswerArt bullets /></Art> },
        ]}
      />
      <ChoiceRow<AnswerStyle["length"]>
        label={t("Answer length")}
        value={s.length}
        onChange={(v) => save({ ...s, length: v })}
        options={[
          { value: "normal", label: t("Normal") },
          { value: "short", label: t("Short") },
        ]}
      />
      <ChoiceRow<AnswerStyle["tone"]>
        label={t("Tone")}
        value={s.tone}
        onChange={(v) => save({ ...s, tone: v })}
        options={[
          { value: "plain", label: t("Plain") },
          { value: "friendly", label: t("Friendly") },
        ]}
      />
      <TextAreaRow
        label={t("A note for the copilot")}
        description={t("Wording only. Answers still come from your knowledge.")}
        rows={2}
        maxLength={200}
        value={note}
        placeholder={t("Say “we”, not the company name. Use metric units.")}
        onChange={(e) => setNote(e.target.value)}
        onBlur={() => note !== s.note && save({ ...s, note })}
      >
        {saved && <span className="hint-text">{t("Saved")}</span>}
      </TextAreaRow>
      <TextAreaRow
        label={t("How you talk")}
        description={t("Used for answers and follow-up emails. Kept on this Mac.")}
        above={
          learnError && (
            <p className="error-text" role="status">
              {learnError}
            </p>
          )
        }
        rows={5}
        maxLength={800}
        value={voice}
        placeholder={t("“Short sentences. Says we. Mixes in Hebrew terms.”")}
        onChange={(e) => setVoice(e.target.value)}
        onBlur={() => voice !== s.voice && save({ ...s, voice, voice_learned: true })}
      >
        <button className="btn" onClick={learn} disabled={learning}>
          {learning ? t("Listening to your calls…") : s.voice ? t("Learn again") : t("Learn from my calls")}
        </button>
      </TextAreaRow>
    </>
  );
}

/** Settings → General → Updates (card 12.2): check, download progress, "Install and restart". Never mid-call: it waits. */
function UpdatesRow() {
  const [s, setS] = useState<UpdateStatus>({ state: "idle" });
  useEffect(() => {
    api.updateStatus().then(setS).catch(() => {});
    const un = api.onUpdateStatus(setS);
    return () => {
      un.then((f) => f());
    };
  }, []);
  const check = () => api.checkForUpdate().then(setS).catch(() => setS({ state: "failed", error: "" }));
  const install = () => api.installUpdate().catch(() => {});
  const desc = (() => {
    switch (s.state) {
      case "available":
        return t("Apartee {version} is ready.", { version: s.version });
      case "downloading":
        return t("Downloading Apartee {version}…", { version: s.version });
      case "waiting_for_call":
        return t("Installs when your call ends.");
      case "installing":
        return t("Installing Apartee {version}…", { version: s.version });
      case "failed":
        return t("Couldn't check for updates. Check your connection.");
      default:
        return undefined;
    }
  })();
  // What's new: one line per item ("- " marks dropped), under the row, not beside the button.
  const notes =
    s.state === "available"
      ? s.notes
          .split("\n")
          .map((l) => l.replace(/^\s*[-•*]\s*/, "").trim())
          .filter(Boolean)
      : [];
  return (
    <>
      <Row label={t("Updates")} description={desc}>
        {s.state === "up_to_date" && (
          <span className="conn-state on">
            <IconCheck width={13} height={13} aria-hidden="true" />
            {t("Up to date")}
          </span>
        )}
        {s.state === "available" ? (
          <button className="btn primary" onClick={install}>
            {t("Install and restart")}
          </button>
        ) : s.state === "downloading" || s.state === "waiting_for_call" || s.state === "installing" ? null : (
          <button className="btn" disabled={s.state === "checking"} onClick={check}>
            {s.state === "checking" ? t("Checking…") : t("Check for updates")}
          </button>
        )}
        {s.state === "downloading" && (
          <div
            className="progress"
            role="progressbar"
            aria-label={t("Download progress")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={s.total ? Math.round((s.done / s.total) * 100) : undefined}
            style={{ width: 160 }}
          >
            <div style={{ width: s.total ? `${Math.min(100, (s.done / s.total) * 100)}%` : "8%" }} />
          </div>
        )}
      </Row>
      {notes.length > 0 && (
        <div className="row-extra update-notes">
          <div className="hint-text">{t("What's new")}</div>
          <ul>
            {notes.map((n, i) => (
              <li key={i}>{n}</li>
            ))}
          </ul>
        </div>
      )}
    </>
  );
}

/** Settings → General → Report a problem (card 11.2). */
function ContactSupportRow() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Row label={t("Report a problem")}>
        <button className="btn" onClick={() => setOpen(true)}>
          {t("Report…")}
        </button>
      </Row>
      {open && <SupportDialog onClose={() => setOpen(false)} />}
    </>
  );
}
