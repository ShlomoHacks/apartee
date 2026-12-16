import { PrepPanel } from "./Prepare";
import { nextCallFor, useUpcomingCalls, whenLabel } from "./upcoming";
import { FollowUpList } from "./FollowUps";
import { ProspectNotes } from "./Notes";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, CALL_LANGUAGES, savedCallLanguage, ChecklistItem, copilotReady, FileInfo, Language, Mode, prefs, Profile, Project, RecordingMeta, Settings, Started } from "./api";
import { formatDate, formatDateTime, formatDuration, formatRelative } from "./format";
import { IconChat, IconCheck, IconChevron, IconFile, IconGlobe, IconHeadphones, IconLock, IconMic, IconUpload, IconUser, IconUsers, IconX } from "./icons";
import { ChecklistEditor } from "./Checklist";
import { ProfilePanel } from "./Profile";
import { PROSPECT_TEMPLATE } from "./templates";
import { Breadcrumbs, Confirm, DialogFrame, DropZone, EditableText, Meta, MoreMenu, RowsLoading, Segmented, Switch, TemplateHint, pickFile } from "./ui";
import { startError, t, tp, languageName } from "./i18n";

export function ProjectView({
  projectId,
  asrReady,
  onStarted,
  onOpenRecording,
  onDeleted,
  onChanged,
  onOpenKnowledge,
  onHome,
  prepareOnOpen,
}: {
  projectId: string;
  /** Opened from "Prepare" (Home, the menu): the prep panel opens at once. */
  prepareOnOpen?: boolean;
  asrReady: boolean;
  onStarted: (s: Started) => void;
  onOpenRecording: (r: RecordingMeta) => void;
  onDeleted: () => void;
  /** Name or prospect brief changed (refresh the sidebar). */
  onChanged: () => void;
  /** "Add knowledge files" goes to Knowledge, not Settings (audit E.4). */
  onOpenKnowledge: () => void;
  onHome: () => void;
}) {
  // The prep panel: open when asked, else by itself when a call with them is on the calendar
  // (today or tomorrow), until the person opens or closes it.
  const upcoming = useUpcomingCalls();
  const next = nextCallFor(upcoming, projectId);
  const [prepChoice, setPrepChoice] = useState<boolean | null>(prepareOnOpen ? true : null);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [project, setProject] = useState<Project | null>(null);
  const [prospect, setProspect] = useState<FileInfo | null>(null);
  const [profile, setProfile] = useState<Profile | null>(null);
  const [callsWithoutRecap, setCallsWithoutRecap] = useState(0);
  const [recordings, setRecordings] = useState<RecordingMeta[]>([]);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [mics, setMics] = useState<string[]>([]);
  const [mode, setMode] = useState<Mode>((prefs.get("mode") as Mode) ?? "call");
  const [language, setLanguage] = useState<Language>(savedCallLanguage);
  const [mic, setMic] = useState(prefs.get("mic") ?? "");
  const [useChecklist, setUseChecklist] = useState(prefs.get(`checklist.${projectId}`) === "on");
  // 1-on-1 (you and one other person): no speaker separation, much less memory. Null until
  // chosen here: the calendar invitation decides at Start.
  const [oneOnOne, setOneOnOne] = useState<boolean | null>(null);
  const [oneOnOneInfo, setOneOnOneInfo] = useState<{ available: boolean; calendar: boolean | null }>({ available: false, calendar: null });
  useEffect(() => {
    const look = () => api.oneOnOneDefault().then(setOneOnOneInfo).catch(() => {});
    look();
    const every = setInterval(look, 60_000);
    return () => clearInterval(every);
  }, []);
  const isOneOnOne = oneOnOne ?? oneOnOneInfo.calendar ?? false;
  const checklistItems = useRef<ChecklistItem[]>([]);
  const onChecklistItems = useCallback((items: ChecklistItem[]) => {
    checklistItems.current = items;
  }, []);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const [briefOpen, setBriefOpen] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [confirmRemoveBrief, setConfirmRemoveBrief] = useState(false);
  /** Loading the prospect failed: said, with a retry, instead of a blank page (audit F.3). */
  const [loadError, setLoadError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  /** The calls didn't load: said, with a retry, not shown as a prospect with no calls. */
  const [callsFailed, setCallsFailed] = useState(false);
  const loadRecordings = () => {
    setCallsFailed(false);
    api
      .listRecordings(projectId)
      .then(setRecordings)
      .catch(() => {
        setRecordings([]);
        setCallsFailed(true);
      });
  };

  useEffect(() => {
    setError(null);
    setLoadError(null);
    api
      .getProject(projectId)
      .then((d) => {
        setProject(d.project);
        setProspect(d.prospect);
        setProfile(d.profile);
        setCallsWithoutRecap(d.calls_without_recap);
      })
      .catch((e) => {
        setProject(null);
        setLoadError(String(e));
      });
    loadRecordings();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, reload]);

  useEffect(() => {
    api.getSettings().then(setSettings).catch(() => {});
    api.listMicrophones().then(setMics).catch(() => setMics([]));
  }, []);


  const start = async () => {
    setError(null);
    setStarting(true);
    try {
      const started = await api.startListening({
        projectId,
        mode,
        mic: mode === "call" ? mic || null : null,
        language,
        title: formatDateTime(Date.now()),
        checklist: useChecklist ? checklistItems.current : null,
        oneOnOne,
      });
      onStarted(started);
    } catch (e) {
      setError(startError(e));
    } finally {
      setStarting(false);
    }
  };

  const saveProspect = async (name: string, text: string) => {
    setFileError(null);
    try {
      setProspect(await api.saveProspectFile(projectId, name, text));
      onChanged();
    } catch {
      setFileError(t("The prospect brief couldn't be saved. Try again."));
    }
  };

  if (!project)
    return (
      <div className="page" aria-busy={!loadError}>
        {!loadError && (
          <section className="group">
            <div className="group-body">
              <RowsLoading />
            </div>
          </section>
        )}
        {loadError && (
          <div className="banner" role="alert">
            <span>{t("This prospect couldn't be opened ({error}).", { error: loadError })}</span>
            <button className="btn" onClick={() => setReload((n) => n + 1)}>
              {t("Try again")}
            </button>
            <button className="btn quiet" onClick={onHome}>
              {t("Home")}
            </button>
          </div>
        )}
      </div>
    );

  const knowledge = settings?.knowledge;
  const hasKnowledge = (knowledge?.files.length ?? 0) > 0 || (knowledge?.learned ?? 0) > 0;
  const copilotOn = copilotReady(settings);

  const canPrep = recordings.length > 0 || !!next;
  const prepOpen = canPrep && (prepChoice ?? !!next);

  // Recordings grouped by day label.
  const groups: { label: string; items: RecordingMeta[] }[] = [];
  for (const r of recordings) {
    const label = formatRelative(r.started_at);
    const g = groups[groups.length - 1];
    if (g && g.label === label) g.items.push(r);
    else groups.push({ label, items: [r] });
  }

  return (
    <div className={`page wide${prepOpen ? " with-prep" : ""}`}>
      <Breadcrumbs items={[{ label: t("Home"), onClick: onHome }, { label: project.name }]} />
      <header className="page-head">
        <div>
          <EditableText
            className="title"
            label={t("prospect name")}
            value={project.name}
            onSave={async (name) => {
              setProject(await api.renameProject(project.id, name));
              onChanged();
            }}
          />
          <p className="subtitle">{t("Created {date}", { date: formatDate(project.created_at) })}</p>
        </div>
        <div className="inline">
          <button className={`btn${prospect ? "" : " brief-missing"}`} onClick={() => setBriefOpen(true)} title={prospect?.file_name}>
            <IconFile width={15} height={15} /> {prospect ? t("Prospect brief") : t("Add prospect brief")}
            {prospect && <span className="ok-dot" aria-hidden="true" />}
          </button>
          {canPrep && (
            <button className={`btn${prepOpen ? " pressed" : ""}`} aria-pressed={prepOpen} onClick={() => setPrepChoice(!prepOpen)}>
              {t("Prepare next call")}
            </button>
          )}
          {/* Rare actions, out of the way of the main ones (Option A). */}
          <MoreMenu
            label={t("More actions")}
            items={[
              {
                label: t("Don't record calls with this prospect"),
                checked: !!project.do_not_record,
                onSelect: async () => {
                  setError(null);
                  try {
                    setProject(await api.setDoNotRecord(project.id, !project.do_not_record));
                    onChanged();
                  } catch {
                    setError(t("This setting couldn't be changed. Try again."));
                  }
                },
              },
              { label: t("Delete prospect"), danger: true, onSelect: () => setConfirmDelete(true) },
            ]}
          />
        </div>
      </header>
      {briefOpen && (
        <DialogFrame onClose={() => setBriefOpen(false)} className="brief-dialog" label={t("Prospect brief")}>
            <div className="prep-head">
              <h2>{t("Prospect brief")}</h2>
              <button className="btn quiet icon-sm" onClick={() => setBriefOpen(false)} aria-label={t("Close")}>
                <IconX width={16} height={16} />
              </button>
            </div>
            <DropZone label={t("Choose a prospect brief")} onFile={saveProspect} className={prospect ? "filled" : ""}>
              {prospect ? (
                <div className="file-card">
                  <div className="file-icon" aria-hidden="true">
                    <IconFile />
                  </div>
                  <div className="file-text">
                    <div className="row-label">{prospect.file_name}</div>
                    <div className="row-desc">{tp(prospect.sections, "{n} section", "{n} sections")}</div>
                    {prospect.headings.length > 0 && (
                      <div className="heading-chips">
                        {prospect.headings.slice(1, 8).map((h) => (
                          <span key={h} className="heading-chip">
                            {h}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                  <div className="inline">
                    <button className="btn" onClick={pickFile}>
                      {t("Replace")}
                    </button>
                    <button className="btn quiet" onClick={() => setConfirmRemoveBrief(true)}>
                      {t("Remove")}
                    </button>
                  </div>
                </div>
              ) : (
                <div className="drop-empty">
                  <div className="drop-icon" aria-hidden="true">
                    <IconUpload />
                  </div>
                  <div className="row-label">{t("Add what you know about {name}", { name: project.name })}</div>
                  <div className="inline">
                    <button className="btn primary" onClick={pickFile}>
                      {t("Choose a file")}
                    </button>
                    <span className="hint-text">{t("Markdown (.md)")}</span>
                  </div>
                  <TemplateHint summary={t("What to put in it")} template={PROSPECT_TEMPLATE} />
                </div>
              )}
            </DropZone>
            {fileError && (
              <p className="error-text" role="alert">
                {fileError}
              </p>
            )}
        </DialogFrame>
      )}


      <div className="project-body">
      <div className="project-main">
      {/* Start, with what the call will use as one line; the choices open under "Options" (Option A). */}
      <section className="record-card" aria-label={t("New call")}>
        <div className="record-main">
          <div className="record-text">
            {/* What the call will use, as chips: the icon says which setting, the word its value. */}
            <div className="record-chips">
              <span className="chip" title={t("Recording mode")}>
                {mode === "call" ? <IconChat width={14} height={14} /> : <IconHeadphones width={14} height={14} />}
                {mode === "call" ? t("Call") : t("Listen only")}
              </span>
              <span className="chip" title={t("Call language")}>
                <IconGlobe width={14} height={14} />
                {languageName(language)}
              </span>
              <span className={`chip${useChecklist ? " on" : " off"}`}>
                {useChecklist && <IconCheck width={14} height={14} />}
                {useChecklist ? t("Checklist") : t("No checklist")}
              </span>
              {oneOnOneInfo.available && (
                <span className="chip" title={t("People on the call")}>
                  {isOneOnOne ? <IconUser width={14} height={14} /> : <IconUsers width={14} height={14} />}
                  {isOneOnOne ? t("1-on-1") : t("Group")}
                </span>
              )}
              {mode === "call" && (
                <span className="chip record-mic" title={t("Microphone")}>
                  <IconMic width={14} height={14} />
                  <span className="record-mic-name">{mic || t("Default microphone")}</span>
                </span>
              )}
            </div>
            <p className="row-desc record-status-line">
              <span className="record-state">
                <span className={`status-dot${copilotOn ? " ok" : ""}`} aria-hidden="true" />
                {copilotOn ? t("Copilot on") : t("Copilot off")}
              </span>
              {/* Only what's missing is a link (Option A). Once settings are known (audit F.3). */}
              {settings && !(hasKnowledge && knowledge) && (
                <button className="link-btn" onClick={onOpenKnowledge}>
                  {t("Add knowledge files")}
                </button>
              )}
            </p>
          </div>
          <div className="record-actions">
            <button className="btn large" aria-expanded={optionsOpen} onClick={() => setOptionsOpen((o) => !o)}>
              {t("Options")} <IconChevron className={`chev ${optionsOpen ? "up" : "down"}`} width={14} height={14} />
            </button>
            {project.do_not_record ? (
              <span className="record-off" title={t("Apartee won't record calls with this prospect, from the app or the menu bar.")}>
                <IconLock width={15} height={15} /> {t("Not recorded")}
              </span>
            ) : (
              <button className="btn record large" onClick={start} disabled={!asrReady || starting}>
                <span className="rec-dot" aria-hidden="true" />
                {!asrReady ? t("Loading speech model…") : starting ? t("Starting…") : t("Start recording")}
              </button>
            )}
          </div>
        </div>
        {/* Right under Start, not below the checklist where it can be off screen. */}
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
        {optionsOpen && (
        <div className="record-options labelled">
          <div className="record-option">
            <span className="record-option-label">{t("Recording mode")}</span>
            <Segmented
              label={t("Recording mode")}
              value={mode}
              onChange={(m) => {
                setMode(m);
                prefs.set("mode", m);
              }}
              options={[
                {
                  value: "call",
                  label: (
                    <span className="label-icon">
                      <IconMic /> {t("Call")}
                    </span>
                  ),
                },
                {
                  value: "listen",
                  label: (
                    <span className="label-icon">
                      <IconHeadphones /> {t("Listen only")}
                    </span>
                  ),
                },
              ]}
            />
          </div>
          {/* The call language: a menu, not a switch. */}
          <label className="record-option">
            <span className="record-option-label">{t("Call language")}</span>
            <select
              className="field call-language"
              value={language}
              onChange={(e) => {
                const l = e.target.value as Language;
                setLanguage(l);
                prefs.set("language", l);
              }}
            >
              {CALL_LANGUAGES.map((l) => (
                <option key={l.value} value={l.value}>
                  {l.label}
                </option>
              ))}
            </select>
          </label>
          {mode === "call" && (
            <label className="record-option">
              <span className="record-option-label">{t("Microphone")}</span>
              <select
                className="field"
                value={mic}
                onChange={(e) => {
                  setMic(e.target.value);
                  prefs.set("mic", e.target.value);
                }}
              >
                <option value="">{t("Default microphone")}</option>
                {mics.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          )}
          {oneOnOneInfo.available && (
            <div className="record-option">
              <span className="record-option-label">{t("People on the call")}</span>
              <Segmented
                label={t("People on the call")}
                value={isOneOnOne ? "one" : "group"}
                onChange={(v) => setOneOnOne(v === "one")}
                options={[
                  {
                    value: "one",
                    label: (
                      <span className="label-icon" title={t("You and one other person: lighter on your Mac")}>
                        <IconUser /> {t("1-on-1")}
                      </span>
                    ),
                  },
                  {
                    value: "group",
                    label: (
                      <span className="label-icon">
                        <IconUsers /> {t("Group")}
                      </span>
                    ),
                  },
                ]}
              />
            </div>
          )}
          <div className="record-option">
            <span className="record-option-label">{t("Checklist")}</span>
            <Switch
              label={t("Checklist")}
              value={useChecklist ? "on" : "off"}
              onChange={(v) => {
                setUseChecklist(v === "on");
                prefs.set(`checklist.${projectId}`, v);
              }}
              options={[
                { value: "on", label: t("Checklist") },
                { value: "off", label: t("No checklist") },
              ]}
            />
          </div>
        </div>
        )}
        {useChecklist && (
          <div className="record-checklist">
            <div className="group-head">
              <h3 className="group-title">{t("Checklist for this call")}</h3>
            </div>
            <ChecklistEditor projectId={projectId} onItems={onChecklistItems} />
          </div>
        )}
      </section>

      <ProfilePanel
        projectId={projectId}
        initial={profile}
        callsWithoutRecap={callsWithoutRecap}
        recordingCount={recordings.length}
        onOpenRecording={(id) => {
          const r = recordings.find((x) => x.id === id);
          if (r) onOpenRecording(r);
        }}
      />
      {/* The rep's notes about this prospect, from the notes window during calls; editable here. */}
      <ProspectNotes projectId={projectId} />
      {recordings.length > 0 && (
        <FollowUpList
          projectId={projectId}
          showProspect={false}
          limit={5}
          onOpenRecording={(_, id) => {
            const r = recordings.find((x) => x.id === id);
            if (r) onOpenRecording(r);
          }}
        />
      )}

      {/* Open when there are recordings: they're what people come back here for (audit E.4). */}
      <details className="group past-recordings" open={recordings.length > 0 || callsFailed || undefined}>
        <summary className="group-head">
          <IconChevron className="summary-chev" width={14} height={14} />
          <h2 className="group-title">{tp(recordings.length, "Past call ({n})", "Past calls ({n})")}</h2>
        </summary>
        {callsFailed ? (
          <div className="group-body">
            <div className="row">
              <div className="row-text">
                <div className="row-desc error-text" role="alert">
                  {t("Calls couldn't be loaded.")}
                </div>
              </div>
              <div className="row-control">
                <button className="btn" onClick={loadRecordings}>
                  {t("Try again")}
                </button>
              </div>
            </div>
          </div>
        ) : recordings.length === 0 ? (
          <div className="group-body">
            <p className="empty-row">{t("No calls yet.")}</p>
          </div>
        ) : (
          groups.map((g) => (
            <div key={g.label} className="day-group">
              <div className="day-label">{g.label}</div>
              <div className="group-body">
                {g.items.map((r) => (
                  <button key={r.id} className="row clickable" onClick={() => onOpenRecording(r)}>
                    <span className={`mode-icon ${r.mode}`} title={r.mode === "call" ? t("Call") : t("Listen only")}>
                      {r.mode === "call" ? <IconMic /> : <IconHeadphones />}
                    </span>
                    <div className="row-text">
                      <div className="row-label">{r.title}</div>
                      <div className="row-desc">
                        <Meta
                          parts={[
                            r.ended_at ? formatDuration(r.ended_at - r.started_at) : t("Interrupted"),
                            languageName(r.language),
                            r.suggestion_count > 0 && tp(r.suggestion_count, "{n} answer", "{n} answers"),
                            r.checklist?.total > 0 && t("checklist {done}/{total}", { done: r.checklist.done, total: r.checklist.total }),
                          ]}
                        />
                      </div>
                      {r.checklist?.required_missed > 0 && (
                        <span className="missed-badge small">{tp(r.checklist.required_missed, "{n} required missed", "{n} required missed")}</span>
                      )}
                    </div>
                    <IconChevron className="chevron" />
                  </button>
                ))}
              </div>
            </div>
          ))
        )}
      </details>
      </div>
      {prepOpen && <PrepPanel projectId={projectId} when={next ? whenLabel(next) : null} onClose={() => setPrepChoice(false)} />}
      </div>


      {confirmRemoveBrief && (
        <Confirm
          title={t("Remove the prospect brief?")}
          body={t("Your calls and their recaps stay.")}
          confirmLabel={t("Remove")}
          onCancel={() => setConfirmRemoveBrief(false)}
          onConfirm={async () => {
            setConfirmRemoveBrief(false);
            try {
              await api.removeProspectFile(projectId);
              setProspect(null);
              onChanged();
            } catch {
              setFileError(t("The prospect brief couldn't be removed. Try again."));
            }
          }}
        />
      )}
      {confirmDelete && (
        <Confirm
          title={t("Delete {name}?", { name: project.name })}
          body={t("This deletes the prospect, its brief and its calls from your Mac. This can't be undone.")}
          confirmLabel={t("Delete prospect")}
          onCancel={() => setConfirmDelete(false)}
          onConfirm={async () => {
            setConfirmDelete(false);
            try {
              await api.deleteProject(project.id);
              onDeleted();
            } catch {
              setError(t("The prospect couldn't be deleted. Try again."));
            }
          }}
        />
      )}
    </div>
  );
}
