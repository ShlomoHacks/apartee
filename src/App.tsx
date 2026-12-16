import { useCallback, useEffect, useRef, useState } from "react";
import { api, events, prefs, savedCallLanguage, subscribe, ItemState, Mode, ProjectSummary, RecordingMeta, Started, Status, VaultStatus } from "./api";
import { formatDateTime } from "./format";
import { LiveView } from "./LiveView";
import { Home } from "./Home";
import { KnowledgeView } from "./Knowledge";
import { QuestionsView } from "./Questions";
import type { QuestionFocus } from "./Knowledge";
import { ProjectView } from "./ProjectView";
import { RecordingView } from "./RecordingView";
import { Setup } from "./Setup";
import { Sidebar } from "./Sidebar";
import { startError, t } from "./i18n";
import { SupportDialog, useSupportDialog } from "./Support";


type Route =
  | { name: "home" }
  | { name: "project"; projectId: string; prepare?: boolean }
  | { name: "recording"; projectId: string; recordingId: string; atMs?: number; recapPending?: boolean }
  | { name: "questions"; focus?: QuestionFocus }
  | { name: "knowledge" };

/** Start recording in a project with the settings last used. */
async function quickStart(projectId: string, title?: string): Promise<Started> {
  const mode = (prefs.get("mode") as Mode) ?? "call";
  return api.startListening({
    projectId,
    mode,
    mic: mode === "call" ? prefs.get("mic") || null : null,
    language: savedCallLanguage(),
    title: title?.trim() || formatDateTime(Date.now()),
    checklist: prefs.get(`checklist.${projectId}`) === "on" ? await api.getChecklist(projectId) : null,
  });
}

/** The main window (the others are chosen in main.tsx, audit C.5). */
export default function App() {
  return <MainWindow />;
}

function MainWindow() {
  // The menu bar's "Report a problem…" works on every screen, the welcome included.
  const [supportOpen, setSupportOpen] = useSupportDialog();
  const [status, setStatus] = useState<Status | null>(null);
  const [setupDone, setSetupDone] = useState(false);

  useEffect(() => {
    api.getStatus().then((s) => {
      setStatus(s);
      // Set-up is done once, even while the engine still downloads (card 7.1).
      // "0": the welcome asked for again from Settings.
      const done = prefs.get("setup.done");
      setSetupDone(done === "1" || (done === null && s.models_installed));
    });
  }, []);

  if (!status) return null;
  const screen = !setupDone ? (
      <Setup
        status={status}
        onReady={() =>
          api.getStatus().then((s) => {
            setStatus(s);
            setSetupDone(true);
          })
        }
      />
    ) : (
      <Shell initialStatus={status} />
    );
  return (
    <>
      {screen}
      {supportOpen && <SupportDialog onClose={() => setSupportOpen(false)} />}
    </>
  );
}

function Shell({ initialStatus }: { initialStatus: Status }) {
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  // Every day starts on Home.
  const [route, setRoute] = useState<Route>({ name: "home" });
  const [openQuestions, setOpenQuestions] = useState(0);
  // Prospects → New prospect… and Search calls… in the menu (app_menu.rs): a count each
  // window watches, so the same choice twice works twice.
  const [newProspectAsk, setNewProspectAsk] = useState(0);
  const [searchAsk, setSearchAsk] = useState(0);
  /** The open prospect changed from the menu ("Don't record calls with…"): read it again. */
  const [projectVersion, setProjectVersion] = useState(0);
  const refreshQuestions = useCallback(() => {
    api
      .getOverview()
      .then((o) => setOpenQuestions(o.open_questions))
      .catch(() => {});
  }, []);
  const [asrReady, setAsrReady] = useState(initialStatus.asr_ready);
  const [asrError, setAsrError] = useState<string | null>(null);
  /** Saved files that can't be decrypted (the Keychain key): said once, nothing deleted. */
  const [vaultProblem, setVaultProblem] = useState(false);
  useEffect(() => {
    const show = (s: VaultStatus) => (s.key_error || s.unreadable > 0) && setVaultProblem(true);
    api.vaultStatus().then(show).catch(() => {});
    return subscribe([events.onVaultProblem(show)]);
  }, []);
  // The "asr-ready" event can fire before this window listens (the model loads
  // in ~2 s): ask again until it is ready.
  // Not after it failed to load, and every 5 s once the first 30 s have passed (a first
  // download takes minutes) (audit C.7).
  useEffect(() => {
    if (asrReady || asrError) return;
    let tries = 0;
    let timer: ReturnType<typeof setTimeout>;
    const ask = () => {
      tries += 1;
      api
        .getStatus()
        .then((s) => s.asr_ready && setAsrReady(true))
        .catch(() => {});
      timer = setTimeout(ask, tries < 30 ? 1000 : 5000);
    };
    timer = setTimeout(ask, 1000);
    return () => clearTimeout(timer);
  }, [asrReady, asrError]);
  type Live = { recording: RecordingMeta; copilotActive: boolean; checklist: ItemState[]; paused: boolean };
  const [live, setLive] = useState<Live | null>(
    initialStatus.recording
      ? { recording: initialStatus.recording, copilotActive: initialStatus.copilot_active, checklist: [], paused: initialStatus.paused }
      : null,
  );
  const [trayError, setTrayError] = useState<string | null>(null);
  /** The recording stopped because nobody answered "Are you still there?": a note over it. */
  const [stoppedIdle, setStoppedIdle] = useState<string | null>(null);
  const idleStop = useRef(false);
  const routeRef = useRef(route);
  routeRef.current = route;
  const liveRef = useRef(live);
  liveRef.current = live;
  const onStartedLive = (s: Started) => setLive({ recording: s.recording, copilotActive: s.copilot_active, checklist: s.checklist, paused: false });

  const refreshProjects = useCallback(
    () =>
      api.listProjects().then((ps) => {
        setProjects(ps);
        return ps;
      }),
    [],
  );

  useEffect(() => {
    refreshProjects().then((ps) => {
      // The remembered project may have been deleted.
      setRoute((r) => (r.name === "project" && !ps.some((p) => p.id === r.projectId) ? { name: "home" } : r));
    });
    return subscribe([
      events.onAsrReady(() => setAsrReady(true)),
      events.onAsrError((m) => setAsrError(m)),
      events.onInactivityEnded(() => (idleStop.current = true)),
      // Stopped from the menu bar: show the saved recording.
      events.onRecordingStopped((m) => {
        if (!liveRef.current) return;
        // Every call with something said gets its recap, written in the background.
        const recapPending = m.line_count > 0;
        setStoppedIdle(idleStop.current ? m.id : null);
        idleStop.current = false;
        setLive(null);
        refreshProjects();
        setRoute({ name: "recording", projectId: m.project_id, recordingId: m.id, recapPending });
      }),
      // A call was detected and "Start automatically" is on (card 6.2): its prospect, else the last one.
      events.onAutoStart(async (prospect) => {
        if (liveRef.current) return;
        const r = routeRef.current;
        const projectId = prospect ?? (r.name === "project" || r.name === "recording" ? r.projectId : prefs.get("project"));
        if (!projectId) {
          // "Start automatically" with no known prospect: ask in the card instead of doing nothing (audit A.13).
          api.startFailed(t("Which prospect is this call with? Choose one, then start.")).catch(() => {});
          return;
        }
        try {
          onStartedLive(await quickStart(projectId));
          setTrayError(null);
        } catch (e) {
          setTrayError(startError(e));
          // Started from the call card or automatically: say why there, not only in this
          // window, which is often hidden (audit A.13).
          api.startFailed(startError(e)).catch(() => {});
        }
      }),
      // The menus at the top of the screen. While recording only the live call shows (the
      // menu greys these out too).
      events.onMenu((m) => {
        if (liveRef.current) return;
        switch (m.action) {
          // Settings has its own window (⌘,).
          case "settings":
            api.openSettings(m.section).catch(() => {});
            break;
          case "knowledge":
            setRoute({ name: "knowledge" });
            break;
          case "questions":
            setRoute({ name: "questions" });
            break;
          case "project":
            if (m.id) {
              prefs.set("project", m.id);
              setRoute({ name: "project", projectId: m.id });
            }
            break;
          case "prepare":
            if (m.id) {
              prefs.set("project", m.id);
              setRoute({ name: "project", projectId: m.id, prepare: true });
            }
            break;
          case "new_prospect":
            setNewProspectAsk((n) => n + 1);
            break;
          case "search":
            setRoute({ name: "home" });
            setSearchAsk((n) => n + 1);
            break;
          case "welcome":
            prefs.set("setup.done", "0");
            prefs.set("setup.step", "signin");
            window.location.reload();
            break;
          // Prospects created from the calendar: show them in the list.
          case "projects_changed":
            refreshProjects();
            break;
          case "project_changed":
            if (m.id && routeRef.current.name === "project" && routeRef.current.projectId === m.id) setProjectVersion((n) => n + 1);
            break;
        }
      }),
      // "Start recording" in the menu bar: the open project, last settings.
      events.onTrayStart(async () => {
        if (liveRef.current) return;
        const r = routeRef.current;
        const projectId = r.name === "project" || r.name === "recording" ? r.projectId : prefs.get("project");
        if (!projectId) {
          setTrayError(t("Open or add a prospect first, then start recording."));
          setRoute({ name: "home" });
          return;
        }
        try {
          const started = await quickStart(projectId);
          setTrayError(null);
          onStartedLive(started);
        } catch (e) {
          setTrayError(startError(e));
        }
      }),
    ]);
  }, [refreshProjects]);

  useEffect(() => {
    if (!live) refreshQuestions();
  }, [route, live, refreshQuestions]);

  const openRecording = (projectId: string, recordingId: string, atMs?: number) => setRoute({ name: "recording", projectId, recordingId, atMs });

  const openProject = (projectId: string) => {
    prefs.set("project", projectId);
    setRoute({ name: "project", projectId });
  };

  const createProject = async (name: string) => {
    const p = await api.createProject(name);
    await refreshProjects();
    openProject(p.id);
  };

  /** From Home's "Start a call": create it and stay, with it selected. */
  const createProjectHere = async (name: string) => {
    const p = await api.createProject(name);
    prefs.set("project", p.id);
    await refreshProjects();
    return p.id;
  };

  const projectName = (id: string) => projects.find((p) => p.id === id)?.name ?? "";
  const selectedId = route.name === "project" || route.name === "recording" ? route.projectId : null;
  // The menus' "Prepare next call" and "Don't record calls with…" follow the open prospect.
  useEffect(() => {
    api.setMenuContext(selectedId).catch(() => {});
  }, [selectedId]);

  let main;
  if (live) {
    main = (
      <LiveView
        recording={live.recording}
        projectName={projectName(live.recording.project_id)}
        copilotActive={live.copilotActive}
        initialChecklist={live.checklist}
        initialPaused={live.paused}
        onStopped={(saved) => {
          const projectId = live.recording.project_id;
          setLive(null);
          refreshProjects();
          setRoute(
            saved ? { name: "recording", projectId, recordingId: saved.id, recapPending: saved.line_count > 0 } : { name: "project", projectId },
          );
        }}
      />
    );
  } else if (route.name === "questions") {
    main = <QuestionsView key={route.focus?.question ?? ""} focus={route.focus} onOpenRecording={openRecording} onChanged={refreshQuestions} />;
  } else if (route.name === "knowledge") {
    main = <KnowledgeView />;
  } else if (route.name === "project") {
    main = (
      <ProjectView
        key={`${route.projectId}-${projectVersion}`}
        projectId={route.projectId}
        prepareOnOpen={route.prepare}
        asrReady={asrReady}
        onStarted={onStartedLive}
        onOpenRecording={(r) => setRoute({ name: "recording", projectId: r.project_id, recordingId: r.id })}
        onDeleted={() => {
          refreshProjects();
          setRoute({ name: "home" });
        }}
        onChanged={refreshProjects}
        onOpenKnowledge={() => setRoute({ name: "knowledge" })}
        onHome={() => setRoute({ name: "home" })}
      />
    );
  } else if (route.name === "recording") {
    main = (
      <RecordingView
        key={`${route.recordingId}-${route.atMs ?? ""}`}
        onOpenQuestion={(focus) => setRoute({ name: "questions", focus })}
        projectId={route.projectId}
        recordingId={route.recordingId}
        atMs={route.atMs}
        recapPending={route.recapPending}
        projectName={projectName(route.projectId)}
        onBack={() => {
          refreshProjects();
          openProject(route.projectId);
        }}
        onHome={() => setRoute({ name: "home" })}
      />
    );
  } else {
    main = (
      <Home
        projects={projects}
        asrReady={asrReady}
        onCreate={createProjectHere}
        onOpenProject={openProject}
        onOpenRecording={openRecording}
        onOpenQuestions={(question) => setRoute({ name: "questions", focus: question ? { question } : undefined })}
        onOpenKnowledge={() => setRoute({ name: "knowledge" })}
        onOpenSettings={() => api.openSettings("ai").catch(() => {})}
        onPrepareProject={(id) => setRoute({ name: "project", projectId: id, prepare: true })}
        onOpenCalendarSettings={() => api.openSettings("calls", "Calendar").catch(() => {})}
        focusSearch={searchAsk}
        onQuickStart={async (projectId, title) => {
          prefs.set("project", projectId);
          onStartedLive(await quickStart(projectId, title));
        }}
      />
    );
  }

  return (
    <div className={`shell${live ? " live-mode" : ""}`}>
      <Sidebar
        projects={projects}
        selectedId={live ? live.recording.project_id : selectedId}
        recordingProjectId={live?.recording.project_id ?? null}
        page={live ? null : route.name}
        openQuestions={openQuestions}
        onNavigate={(name, section) => (name === "settings" ? api.openSettings(section).catch(() => {}) : setRoute({ name } as Route))}
        locked={!!live}
        onSelect={openProject}
        onCreate={createProject}
        createAsk={newProspectAsk}
      />
      <main className="main">
        {asrError && <div className="banner" role="alert">{t("The speech model failed to load: {error}", { error: asrError })}</div>}
        {vaultProblem && (
          <div className="banner" role="alert">
            <span>{t("Some saved calls or knowledge can't be opened: Apartee can't read its key in the Keychain. Nothing was deleted.")}</span>
            <button className="btn quiet" onClick={() => setVaultProblem(false)}>
              {t("Dismiss")}
            </button>
          </div>
        )}
        {stoppedIdle && !live && route.name === "recording" && route.recordingId === stoppedIdle && (
          <div className="banner" role="status">
            {t("Call stopped and saved after 10 silent minutes.")}{" "}
            <button className="link-btn" onClick={() => setStoppedIdle(null)}>
              {t("Dismiss")}
            </button>
          </div>
        )}
        {trayError && !live && (
          <div className="banner" role="alert">
            <span>{trayError}</span>
            {/* It can be closed (audit F.2). */}
            <button className="btn quiet" onClick={() => setTrayError(null)}>
              {t("Dismiss")}
            </button>
          </div>
        )}
        {main}
      </main>
    </div>
  );
}
