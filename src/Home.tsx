import { FollowUpList } from "./FollowUps";
import { useEffect, useRef, useState } from "react";
import { api, CallPrefs, copilotReady, Overview, prefs, ProjectSummary, SearchHit, Settings, UpcomingCall } from "./api";
import { openUrl } from "@tauri-apps/plugin-opener";
import { formatClock, formatDate, formatDuration, formatRelative } from "./format";
import { IconChevron, IconInbox, IconLock, IconSearch } from "./icons";
import { askedSummary } from "./Questions";
import { copilotMessage, startError, t, tp } from "./i18n";
import { AskResult } from "./Ask";
import { DownloadBanner } from "./DownloadBanner";
import { CompanyWebsiteDialog } from "./Onboarding";
import type { AskAnswer } from "./api";
import { Meta } from "./ui";
import { nextCallFor, useUpcomingCalls, whenLabel } from "./upcoming";

/** Home: start a call fast, follow up on the last ones, and see what needs answers. */
export function Home({
  projects,
  asrReady,
  onCreate,
  onOpenRecording,
  onOpenQuestions,
  onOpenKnowledge,
  onOpenSettings,
  onPrepareProject,
  onOpenCalendarSettings,
  onQuickStart,
  focusSearch,
}: {
  projects: ProjectSummary[];
  asrReady: boolean;
  onCreate: (name: string) => Promise<string>;
  onOpenProject: (id: string) => void;
  onOpenRecording: (projectId: string, recordingId: string, atMs?: number) => void;
  /** The Questions inbox, on a question when given. */
  onOpenQuestions: (question?: string) => void;
  onOpenKnowledge: () => void;
  onOpenSettings: () => void;
  /** Open a prospect with its "Prepare next call" sheet. */
  onPrepareProject: (id: string) => void;
  /** Settings → Calls, where the calendars are connected. */
  onOpenCalendarSettings: () => void;
  /** Start recording in a project with its last settings (and the meeting's title, from "Coming up"). */
  onQuickStart: (projectId: string, title?: string) => Promise<void>;
  /** Counts Prospects → Search calls… in the menu: each one puts the cursor in the search box. */
  focusSearch?: number;
}) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [overview, setOverview] = useState<Overview | null>(null);
  const [query, setQuery] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (focusSearch) {
      searchInput.current?.focus();
      searchInput.current?.select();
    }
  }, [focusSearch]);
  // "Ask" across every call (build plan, card 5.5).
  const [answer, setAnswer] = useState<AskAnswer | null>(null);
  const [asking, setAsking] = useState(false);
  const [askError, setAskError] = useState<string | null>(null);
  const askAll = async () => {
    const q = query.trim();
    if (q.length < 3) return;
    setAsking(true);
    setAskError(null);
    try {
      setAnswer(await api.ask(q, "all"));
    } catch (e) {
      setAskError(copilotMessage(String(e)));
    } finally {
      setAsking(false);
    }
  };
  const searchTracked = useRef(false);
  const [hits, setHits] = useState<SearchHit[] | null>(null);

  // The calendars' state: "Coming up" shows only with one connected; without, it's a set-up step.
  const [callPrefs, setCallPrefs] = useState<CallPrefs | null>(null);
  /** The overview didn't load: said once, with a retry, where its panels would be. */
  const [overviewFailed, setOverviewFailed] = useState(false);
  const loadOverview = () => {
    setOverviewFailed(false);
    // The settings again too when they are missing: the status line and the set-up card need them.
    if (!settings) api.getSettings().then(setSettings).catch(() => {});
    api
      .getOverview()
      .then(setOverview)
      .catch(() => setOverviewFailed(true));
  };
  useEffect(() => {
    loadOverview();
    const loadCallPrefs = () => api.callPrefs().then(setCallPrefs).catch(() => {});
    loadCallPrefs();
    // Back from Settings or System Settings: read it again.
    window.addEventListener("focus", loadCallPrefs);
    return () => window.removeEventListener("focus", loadCallPrefs);
  }, []);
  const hasCalendar = !!callPrefs && (callPrefs.calendar === "granted" || (!!callPrefs.google.email && !callPrefs.google.needs_reconnect));

  // Search as you type (debounced).
  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) {
      setHits(null);
      return;
    }
    const t = setTimeout(() => {
      api.searchCalls(q).then(setHits).catch(() => setHits([]));
      // Usage: once per visit to Home, however many letters are typed.
      if (!searchTracked.current) {
        searchTracked.current = true;
      }
    }, 200);
    return () => clearTimeout(t);
  }, [query]);

  const [companyOpen, setCompanyOpen] = useState(false);
  const [companyDone, setCompanyDone] = useState(prefs.get("setup.company") === "1");
  const steps = [
    {
      id: "ai",
      done: !!settings?.has_api_key,
      title: t("Choose your AI"),
      go: onOpenSettings,
      cta: t("Choose"),
    },
    {
      id: "knowledge",
      done: (settings?.knowledge.files.length ?? 0) > 0,
      title: t("Add your knowledge"),
      go: onOpenKnowledge,
      cta: t("Open Knowledge"),
    },
    {
      id: "project",
      done: projects.length > 0,
      title: t("Add your first prospect"),
      // To the name field of "Next call" just above (audit F.1).
      go: () => (document.querySelector(".next-call-name-input") as HTMLInputElement | null)?.focus(),
      cta: t("Add"),
    },
    // The company website step (card 7.5).
    { id: "company", done: companyDone, title: t("Add your company's website"), go: () => setCompanyOpen(true), cta: t("Add") },
    // Without a calendar there is no "Coming up": connecting one is a step here (done until its state is known).
    {
      id: "calendar",
      done: !callPrefs || hasCalendar,
      title: t("Connect your calendar"),
      go: onOpenCalendarSettings,
      cta: t("Connect"),
    },
  ];
  const setupLeft = settings ? steps.filter((s) => !s.done).length : 0;
  // Once half of it is done, the card folds to one line until asked (Home leads with the next call).
  const [setupShown, setSetupShown] = useState(false);
  const setupFolded = (steps.length - setupLeft) * 2 >= steps.length && !setupShown;

  const copilotOn = copilotReady(settings);

  return (
    <div className="page wide dashboard">
      <DownloadBanner />
      <header className="dash-head">
        <div>
        <h1 className="title">{t("Home")}</h1>
        {/* "Loading speech model…" is said once, on the start button. */}
        {(asrReady || settings) && (
          <p className="status-line" role="status">
            {asrReady && (
              <>
                <span className="status-dot ok" aria-hidden="true" />
                {t("Ready")}
              </>
            )}
            {settings && (
              <>
                {asrReady && " · "}
                {copilotOn ? (
                  t("Copilot on")
                ) : (
                  <button className="link-btn" onClick={settings.has_api_key ? onOpenKnowledge : onOpenSettings}>
                    {settings.has_api_key ? t("Copilot off. Add your knowledge.") : t("Copilot off")}
                  </button>
                )}
              </>
            )}
          </p>
        )}
        </div>
        <label className="search-field big">
          <IconSearch width={18} height={18} />
          <input
            ref={searchInput}
            className="field"
            placeholder={t("Search or ask about your calls")}
            aria-label={t("Search or ask about your calls")}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setAnswer(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") setQuery("");
              // ↩ asks (3 characters or more); the search already ran as the text was typed.
              if (e.key === "Enter" && !e.nativeEvent.isComposing) askAll();
            }}
          />
          <button className="btn" onClick={askAll} disabled={asking || query.trim().length < 3}>
            {asking ? t("Asking…") : t("Ask Apartee")}
          </button>
        </label>
      </header>

      {(answer || askError) && (
        <section className="home-ask">
          {askError && (
            <p className="error-text" role="alert">
              {askError}
            </p>
          )}
          {answer && <AskResult answer={answer} showCall onOpenLine={(r) => onOpenRecording(r.project_id, r.recording_id, r.at_ms)} />}
        </section>
      )}

      {hits !== null ? (
        <SearchResults hits={hits} query={query.trim()} onOpen={onOpenRecording} />
      ) : (
        <>
          <NextCall
            projects={projects}
            asrReady={asrReady}
            onCreate={onCreate}
            onQuickStart={onQuickStart}
          />

          {hasCalendar && <ComingUp onPrepare={onPrepareProject} onCreate={onCreate} onRecord={onQuickStart} />}

          {setupLeft > 0 && (
            <section className="panel setup-card">
              <div className="setup-card-head">
                <div className="row-label setup-progress">
                  {t("Finish setting up")}
                  <div className="meter" aria-hidden="true">
                    <div style={{ width: `${((steps.length - setupLeft) / steps.length) * 100}%` }} />
                  </div>
                  <span className="hint-text">
                    {steps.length - setupLeft} / {steps.length}
                  </span>
                </div>
                <span className="inline">
                  {setupFolded && (
                    <button className="btn" onClick={() => setSetupShown(true)}>
                      {t("Show what's left")}
                    </button>
                  )}
                </span>
              </div>
              {/* Only what's left (the head counts what's done), in a grid that never leaves one alone on a row (audit F.1). */}
              {!setupFolded && <ol className="steps compact">
                {steps.map((s, i) => ({ s, n: i + 1 })).filter(({ s }) => !s.done).map(({ s, n }) => (
                  <li key={s.title} className="step">
                    <span className="step-mark" aria-hidden="true">
                      {n}
                    </span>
                    <div className="step-text">
                      <div className="row-label">{s.title}</div>
                    </div>
                    {s.go && (
                      <button className="btn" onClick={s.go}>
                        {s.cta}
                      </button>
                    )}
                  </li>
                ))}
              </ol>}
            </section>
          )}
          {companyOpen && <CompanyWebsiteDialog onClose={() => setCompanyOpen(false)} onSaved={() => setCompanyDone(true)} />}

          {overviewFailed ? (
            <section className="group">
              <div className="group-body">
                <div className="row">
                  <div className="row-text">
                    <div className="row-desc error-text" role="alert">
                      {t("Home couldn't be loaded.")}
                    </div>
                  </div>
                  <div className="row-control">
                    <button className="btn" onClick={loadOverview}>
                      {t("Try again")}
                    </button>
                  </div>
                </div>
              </div>
            </section>
          ) : (
          <div className="dash-cols">
            {/* One name with the Questions page's "To answer" tab (audit F.7). */}
            <section className="col-panel" aria-label={t("Questions to answer")}>
              <div className="col-head">
                <h2 className="group-title">{t("Questions to answer")}</h2>
                {overview && overview.open_questions > 0 && <span className="col-count accent">{overview.open_questions}</span>}
              </div>
              {!overview ? null : overview.top_open.length === 0 ? (
                <p className="col-empty">
                  <IconInbox width={18} height={18} />{" "}
                  {t("No open questions")}
                </p>
              ) : (
                <>
                  {overview.top_open.slice(0, 3).map((q) => (
                    <button key={q.key} className="col-item" onClick={() => onOpenQuestions(q.question)}>
                      <span className="col-item-text clamp-2">{q.question}</span>
                      <span className="col-item-meta">{askedSummary(q)}</span>
                    </button>
                  ))}
                  <button className="link-btn col-more" onClick={() => onOpenQuestions()}>
                    {t("Answer them once")} →
                  </button>
                </>
              )}
            </section>

            <section className="col-panel" aria-label={t("Recent calls")}>
              <div className="col-head">
                <h2 className="group-title">{t("Recent calls")}</h2>
              </div>
              {!overview ? null : overview.recent.length === 0 ? (
                <p className="col-empty">{t("No calls yet")}</p>
              ) : (
                overview.recent.slice(0, 4).map((r) => (
                  <button key={r.id} className="col-row" onClick={() => onOpenRecording(r.project_id, r.id)}>
                    <span className="col-row-main">
                      {/* The prospect on its own line, the call's title with the details (audit F.1). */}
                      <span className="col-row-title" title={r.project_name}>
                        {r.project_name}
                      </span>
                      <span className="col-item-meta">
                        <Meta
                          parts={[
                            r.title,
                            formatRelative(r.started_at),
                            r.ended_at ? formatDuration(r.ended_at - r.started_at) : t("Interrupted"),
                            r.suggestion_count > 0 && tp(r.suggestion_count, "{n} answer", "{n} answers"),
                          ]}
                        />
                      </span>
                    </span>
                    {r.open_questions > 0 && (
                      <span className="col-flag">
                        {t("{n} to answer", { n: r.open_questions })}
                      </span>
                    )}
                  </button>
                ))
              )}
            </section>
          </div>
          )}


          <FollowUpList limit={5} onOpenRecording={(p, r) => onOpenRecording(p, r)} />
        </>
      )}
    </div>
  );
}

const LINK_NAMES: Record<string, string> = {
  zoom: "Zoom",
  meet: "Google Meet",
  teams: "Microsoft Teams",
  webex: "Webex",
  goto: "GoTo Meeting",
  skype: "Skype",
  ringcentral: "RingCentral",
  chime: "Amazon Chime",
  around: "Around",
};

/**
 * "Coming up" (shown only with a calendar connected): meetings going on now, today and tomorrow, from the Mac's Calendar app and
 * Google Calendar, with the prospect each one is for when the guests' email domains say so.
 * Read again every minute, and from Google when the window comes back to the front.
 */
function ComingUp({
  onPrepare,
  onCreate,
  onRecord,
}: {
  onPrepare: (projectId: string) => void;
  onCreate: (name: string) => Promise<string>;
  onRecord: (projectId: string, title?: string) => Promise<void>;
}) {
  const [list, setList] = useState<UpcomingCall[] | null>(null);
  const [joinError, setJoinError] = useState<string | null>(null);
  // Join: the meeting opens, and Apartee starts recording it for its prospect. A meeting no
  // prospect matches (only free-mail guests) gets one named after the meeting.
  // The meeting being joined: its row says "Starting…" and no Join can be pressed again
  // (a second press opened the meeting twice and could create the prospect twice).
  const [joining, setJoining] = useState<string | null>(null);
  const join = async (u: UpcomingCall) => {
    if (joining) return;
    setJoining(u.event.id);
    setJoinError(null);
    if (u.event.link) openUrl(u.event.link).catch(() => {});
    try {
      const projectId = u.project_id ?? (await onCreate(u.event.title.trim() || t("Meeting {when}", { when: new Date(u.event.start_ms).toLocaleDateString() })));
      await onRecord(projectId, u.event.title);
    } catch (e) {
      // Already recording: the meeting still opens.
      if (!/already recording/.test(String(e))) setJoinError(startError(e));
    } finally {
      setJoining(null);
    }
  };
  const [refreshing, setRefreshing] = useState(false);
  const [now, setNow] = useState(Date.now());
  const load = (refresh: boolean) =>
    api
      .upcomingCalls(refresh)
      .then((l) => {
        setList(l);
        setNow(Date.now());
      })
      .catch(() => setList([]));
  useEffect(() => {
    load(false).then(() => load(true));
    const every = setInterval(() => load(false), 60_000);
    let lastGoogle = Date.now();
    const onFocus = () => {
      const google = Date.now() - lastGoogle > 60_000;
      if (google) lastGoogle = Date.now();
      load(google);
    };
    window.addEventListener("focus", onFocus);
    return () => {
      clearInterval(every);
      window.removeEventListener("focus", onFocus);
    };
  }, []);
  if (!list) return null;
  const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const when = (e: UpcomingCall["event"]) => {
    if (e.start_ms <= now && e.end_ms > now) return t("Now");
    const d = new Date(e.start_ms);
    const today = new Date(now);
    return d.toDateString() === today.toDateString() ? time(e.start_ms) : `${t("Tomorrow")} ${time(e.start_ms)}`;
  };
  const refresh = async () => {
    setRefreshing(true);
    await load(true);
    setRefreshing(false);
  };
  return (
    <section className="panel coming-up" aria-label={t("Coming up")}>
      <div className="col-head">
        <h2 className="group-title">{t("Coming up")}</h2>
        <button className="link-btn" onClick={refresh} disabled={refreshing}>
          {refreshing ? t("Refreshing…") : t("Refresh")}
        </button>
      </div>
      {joinError && (
        <p className="error-text" role="alert">
          {joinError}
        </p>
      )}
      {list.length === 0 ? (
        <p className="col-empty">{t("No calls today or tomorrow.")}</p>
      ) : (
        <ul className="coming-list">
          {list.slice(0, 6).map((u) => {
            const guests = u.event.attendees.filter((a) => !a.me).length;
            const live = u.event.start_ms <= now && u.event.end_ms > now;
            return (
              <li key={u.event.id} className={`coming-row${live ? " live" : ""}`}>
                <span className="coming-when">{when(u.event)}</span>
                <span className="coming-main">
                  <span className="col-row-title" title={u.event.title}>
                    {u.event.title || t("Untitled")}
                  </span>
                  <span className="col-item-meta">
                    <Meta
                      parts={[
                        u.project_name ? t("Prospect: {name}", { name: u.project_name }) : null,
                        guests > 0 && tp(guests, "{n} guest", "{n} guests"),
                        u.event.link_kind && LINK_NAMES[u.event.link_kind],
                      ]}
                    />
                  </span>
                </span>
                <span className="coming-actions">
                  {u.event.link && (
                    <button className="btn quiet" onClick={() => join(u)} disabled={joining !== null}>
                      {joining === u.event.id ? t("Starting…") : t("Join and record")}
                    </button>
                  )}
                  {u.project_id && (
                    <button className="btn" onClick={() => onPrepare(u.project_id!)}>
                      {t("Prepare")}
                    </button>
                  )}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** The next call, ready to start in one click: pick the prospect (or type a new one). */
function NextCall({
  projects,
  asrReady,
  onCreate,
  onQuickStart,
}: {
  projects: ProjectSummary[];
  asrReady: boolean;
  onCreate: (name: string) => Promise<string>;
  onQuickStart: (projectId: string) => Promise<void>;
}) {
  const [projectId, setProjectId] = useState(() => prefs.get("project") || projects[0]?.id || "");
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // A deleted prospect falls back to the first one ("__new" is the create option, keep it).
    if (projectId !== "__new" && !projects.some((p) => p.id === projectId) && projects[0]) setProjectId(projects[0].id);
  }, [projects, projectId]);

  const creating = projectId === "__new" || projects.length === 0;

  const start = async () => {
    setError(null);
    setBusy(true);
    try {
      await onQuickStart(projectId);
    } catch (e) {
      setError(startError(e));
    } finally {
      setBusy(false);
    }
  };

  const upcoming = useUpcomingCalls();
  const next = creating ? null : nextCallFor(upcoming, projectId);
  return (
    <form
      className="next-call"
      aria-label={t("Next call")}
      onSubmit={async (e) => {
        e.preventDefault();
        if (creating) {
          if (!newName.trim()) return nameInput.current?.focus();
          try {
            setProjectId(await onCreate(newName));
            setNewName("");
          } catch (err) {
            setError(String(err));
          }
        } else start();
      }}
    >
      <div className="next-call-text">
        <span className="next-call-label">{next ? t("Next call · {when}", { when: whenLabel(next) }) : t("Next call")}</span>
        {creating ? (
          <input
            ref={nameInput}
            autoFocus={projects.length > 0}
            className="next-call-name-input"
            placeholder={t("Prospect name, e.g. Northwind")}
            aria-label={t("New prospect name")}
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
          />
        ) : (
          <label className="next-call-pick">
            {/* The name as text with its arrow right after it; the real menu lies over both. */}
            <span className="next-call-name" aria-hidden="true">
              {projects.find((p) => p.id === projectId)?.name ?? ""}
            </span>
            <select aria-label={t("Prospect")} value={projectId} onChange={(e) => setProjectId(e.target.value)}>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                  {p.do_not_record ? ` · ${t("not recorded")}` : ""}
                </option>
              ))}
              <option value="__new">{t("+ New prospect…")}</option>
            </select>
            <IconChevron className="chev down" width={18} height={18} />
          </label>
        )}
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
      </div>
      {creating ? (
        <button className="btn primary large" type="submit" disabled={!newName.trim()}>
          {t("Create")}
        </button>
      ) : projects.find((p) => p.id === projectId)?.do_not_record ? (
        // Like the prospect page: no Start to press and be refused.
        <span className="record-off">
          <IconLock width={15} height={15} /> {t("Not recorded")}
        </span>
      ) : (
        // The same Start as on the prospect page: one shape and one colour for "this records".
        <button className="btn record large" type="submit" disabled={!asrReady || busy}>
          <span className="rec-dot" aria-hidden="true" />
          {!asrReady ? t("Loading speech model…") : busy ? t("Starting…") : t("Start recording")}
        </button>
      )}
    </form>
  );
}

function SearchResults({
  hits,
  query,
  onOpen,
}: {
  hits: SearchHit[];
  query: string;
  onOpen: (projectId: string, recordingId: string, atMs?: number) => void;
}) {
  if (hits.length === 0) return <p className="empty-row panel">{t('Nothing in your calls matches "{query}".', { query })}</p>;
  const terms = query.toLowerCase().split(/\s+/).filter((t) => t.length >= 2);
  const mark = (text: string) => {
    const re = new RegExp(`(${terms.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`, "gi");
    return text.split(re).map((part, i) => (terms.includes(part.toLowerCase()) ? <mark key={i}>{part}</mark> : part));
  };
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">
          {tp(hits.length, "{n}{plus} match", "{n}{plus} matches", { plus: hits.length >= 60 ? "+" : "" })}
        </h2>
      </div>
      <div className="group-body">
        {hits.map((h, i) => (
          <button
            key={i}
            className="row clickable"
            onClick={() => onOpen(h.project_id, h.recording_id, h.kind === "transcript" ? h.at_ms : undefined)}
          >
            <div className="row-text">
              <div className="row-desc">
                {h.project_name} · {h.recording_title} · {formatDate(h.started_at)}
                {h.kind === "transcript" ? ` · ${formatClock(h.at_ms)}` : ` · ${t("question to the copilot")}`}
              </div>
              <div className="search-text">{mark(h.text)}</div>
            </div>
            <IconChevron className="chevron" />
          </button>
        ))}
      </div>
    </section>
  );
}
