import { memo, useEffect, useRef, useState, type ReactNode } from "react";
import {
  api,
  events,
  subscribe,
  CopilotStatus,
  ItemState,
  RecordingMeta,
  SpeakerNames,
  Suggestion,
  TranscriptLine,
} from "./api";
import { SpeakersPanel, voicesIn } from "./Speakers";
import { BattlecardList, useBattlecards } from "./Battlecard";
import { ChecklistPanel } from "./Checklist";
import { formatClock } from "./format";
import { StillThereDialog } from "./StillThere";
import { AudioDeviceSwitch } from "./AudioDevices";
import { IconAlert, IconCheck, IconMic, IconSpark, IconStop, IconBookmark, IconCopilot, IconMore, IconUsers } from "./icons";
import { SuggestionCard, pushSuggestion } from "./SuggestionCard";
import { useHelpShortcut, useBookmarkShortcut, useCopilotShortcut } from "./useHelpShortcut";
import { copilotMessage, languageName, t } from "./i18n";
import { Transcript, upsertLine } from "./Transcript";
import { attentionHelp, attentionLabel, useAttention } from "./Health";

/** Seconds of call audio silence before suggesting a permission check. */
const NO_CALL_AUDIO_MS = 20_000;

/** The recording in progress: transcript, suggestions, checklist, timer, controls. */
export function LiveView({
  recording,
  projectName,
  copilotActive,
  initialChecklist,
  initialPaused,
  onStopped,
}: {
  recording: RecordingMeta;
  projectName: string;
  copilotActive: boolean;
  initialChecklist: ItemState[];
  initialPaused: boolean;
  onStopped: (saved: RecordingMeta | null) => void;
}) {
  // The transcript's lines live in LiveTranscript, so a new word doesn't redraw this whole
  // screen; only what changes rarely comes up: the voices heard and whether the call was heard.
  const [voices, setVoices] = useState<number[]>([]);
  const [clientHeard, setClientHeard] = useState(false);
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  const [checklist, setChecklist] = useState<ItemState[]>(initialChecklist);
  // Four seconds in: a silent microphone then means it's blocked.
  const [settled, setSettled] = useState(false);
  const [paused, setPaused] = useState(initialPaused);
  const [pausedTotal, setPausedTotal] = useState(0);
  const pausedSince = useRef<number | null>(initialPaused ? Date.now() : null);
  const [stopping, setStopping] = useState(false);
  /** Stopping failed: said, with Stop to try again (audit E.4). */
  const [stopError, setStopError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [copilotError, setCopilotError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [showTranscript, setShowTranscript] = useState(true);
  // Only what the banners need, so the ~13 audio-health events a second don't redraw
  // the whole screen (audit A.6): whether the mic has signal, whether the call audio
  // has been silent too long, and whether it reported at all.
  const [micSignal, setMicSignal] = useState<boolean | null>(null);
  const [callSilentLong, setCallSilentLong] = useState(false);
  const [callReported, setCallReported] = useState(false);
  // The Mac fell behind and skipped audio, on either side (the backend keeps it up ~20 s).
  const busySides = useRef({ me: false, client: false });
  const [macBusy, setMacBusy] = useState(false);
  const lastMic = useRef<string | null>(null);
  const helpShortcut = useHelpShortcut();
  const bookmarkShortcut = useBookmarkShortcut();
  const copilotShortcut = useCopilotShortcut();
  const [bookmarks, setBookmarks] = useState<number[]>([]);
  const [nowShowing, setNowShowing] = useState("");
  const [sentTopic, setSentTopic] = useState("");
  const [micOn, setMicOn] = useState(recording.mode === "call");
  const [joining, setJoining] = useState(false);
  const [names, setNames] = useState<SpeakerNames>({});
  const [attendees, setAttendees] = useState<string[]>([]);
  const [focusVoice, setFocusVoice] = useState<number | null>(null);
  // A 1-on-1 call: voices aren't separated until someone else joins (the menu turns it on).
  const [oneOnOne, setOneOnOne] = useState(false);

  useEffect(() => {
    api.liveChecklist().then((c) => c.length && setChecklist(c)).catch(() => {});
    api.getStatus().then((s) => {
      setMicOn(s.mic_on);
      setOneOnOne(s.one_on_one);
    }).catch(() => {});
    api.liveSpeakers().then(setNames).catch(() => {});
    api.attendeeSuggestions(recording.project_id).then(setAttendees).catch(() => {});
    const settle = setTimeout(() => setSettled(true), 4_000);
    const un = subscribe([
      events.onSuggestion((s) => {
        setSuggestions((prev) => pushSuggestion(prev, s));
        if (s.on_demand) setAsking(false);
      }),
      events.onCopilotStatus((s: CopilotStatus) => {
        setAsking(false);
        if (s.ok) {
          setCopilotError(null);
          if (s.message === "no_recent_question") setNotice(copilotMessage(s.message));
        } else setCopilotError(s.message);
      }),
      events.onChecklist(setChecklist),
      events.onHelpRequested(() => setAsking(true)),
      events.onBookmarkAdded((b) => {
        setBookmarks((prev) => [...prev, b.at_ms]);
        setNotice(t("Bookmarked at {time}", { time: formatClock(b.at_ms) }));
      }),
      events.onPaused((p) => applyPaused(p)),
      events.onSpeakers(setNames),
      events.onMic(setMicOn),
      events.onAudioHealth((h) => {
        busySides.current[h.speaker] = !!h.busy;
        setMacBusy(busySides.current.me || busySides.current.client);
        // React skips the redraw when the value is unchanged.
        if (h.speaker === "me") setMicSignal(h.has_signal);
        else {
          setCallReported(true);
          setCallSilentLong(h.silent_ms > NO_CALL_AUDIO_MS);
        }
        if (h.speaker === "me" && h.device) {
          if (lastMic.current && lastMic.current !== h.device) setNotice(t("Microphone: {device}", { device: h.device }));
          lastMic.current = h.device;
        }
      }),
    ]);
    return () => {
      clearTimeout(settle);
      un();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(null), 6000);
    return () => clearTimeout(timer);
  }, [notice]);

  function applyPaused(p: boolean) {
    setPaused(p);
    if (p) pausedSince.current = Date.now();
    else if (pausedSince.current) {
      const since = pausedSince.current;
      setPausedTotal((total) => total + (Date.now() - since));
      pausedSince.current = null;
    }
  }

  const sendTopic = async () => {
    const topic = nowShowing.trim();
    if (topic === sentTopic) return;
    try {
      await api.setNowShowing(topic);
      setSentTopic(topic);
    } catch {
      /* copilot off */
    }
  };

  const togglePause = async () => {
    try {
      await api.setPaused(!paused);
      applyPaused(!paused);
    } catch {
      // Said, so the rep doesn't think a confidential moment is paused when it isn't.
      setNotice(paused ? t("Couldn't resume. Try again.") : t("Couldn't pause. Try again."));
    }
  };

  const stop = async () => {
    setStopping(true);
    setStopError(null);
    try {
      onStopped(await api.stopListening());
    } catch (e) {
      setStopError(String(e));
      setStopping(false);
    }
  };

  const toggleMic = async () => {
    setJoining(true);
    try {
      if (micOn) await api.leaveCall();
      else await api.joinCall(null);
      setMicOn(!micOn);
      setNotice(micOn ? t("Microphone off") : t("Microphone on"));
    } catch (e) {
      setNotice(micOn ? t("Couldn't turn the microphone off: {error}", { error: String(e) }) : t("Couldn't turn the microphone on: {error}", { error: String(e) }));
    } finally {
      setJoining(false);
    }
  };

  const help = async () => {
    setAsking(true);
    try {
      await api.helpNow();
    } catch (e) {
      setAsking(false);
      setNotice(copilotMessage(String(e)));
    }
  };


  const [current, ...earlier] = suggestions;
  const [battlecards, closeBattlecard] = useBattlecards();
  // One status colour language with the copilot and the menu bar (card 4.2).
  const attention = useAttention();
  const showSide = copilotActive || checklist.length > 0 || voices.length > 0 || battlecards.length > 0;

  // Permission problems show up in the audio itself.
  const micBlocked = micOn && micSignal === false && settled;
  const noCallAudio = callReported && !paused && callSilentLong && !clientHeard;

  return (
    <div className={`page live${showSide ? " with-copilot" : ""}`}>
      <StillThereDialog onStop={stop} />
      <header className="live-head">
        <div className="live-status">
          {/* The copilot's colours (card 4.2): red recording, blue answering, amber needs attention (audit F.5). */}
          <span
            className={`live-badge${paused ? " paused" : attention ? " warn" : asking || (suggestions[0] && !suggestions[0].done) ? " busy" : ""}`}
            role="status"
            title={attention ? attentionHelp(attention) : undefined}
          >
            <span className="live-badge-dot" aria-hidden="true" />
            {paused ? t("Paused") : attention ? attentionLabel(attention) : asking || (suggestions[0] && !suggestions[0].done) ? t("Answering…") : t("Listening")}
          </span>
          <LiveTimer startedAt={recording.started_at} pausedTotal={pausedTotal} pausedSince={paused ? pausedSince.current : null} />
          <div className="live-who">
            <div className="live-title">{projectName}</div>
            <div className="subtitle">
              {recording.mode === "call" ? t("Call") : micOn ? t("Listen only, mic on") : t("Listen only")} · {languageName(recording.language)}
            </div>
          </div>
        </div>
        <div className="live-actions">
          {copilotActive && (
            <button className="btn primary" onClick={help} disabled={asking || paused} title={t("Ask about the last minute")}>
              <IconSpark /> {asking ? t("Asking…") : t("Help me now")} <kbd>{helpShortcut}</kbd>
            </button>
          )}
          {bookmarks.length > 0 && (
            // The count stays in sight now that Bookmark is in the menu.
            <span className="live-bookmarks tabular" title={t("Bookmarks")}>
              <IconBookmark width={14} height={14} aria-label={t("Bookmarks")} /> {bookmarks.length}
            </span>
          )}
          <AudioDeviceSwitch onError={setNotice} />
          <LiveMoreMenu
            items={[
              ...(copilotActive
                ? [
                    {
                      key: "copilot",
                      icon: <IconCopilot width={16} height={16} />,
                      label: t("Copilot"),
                      shortcut: copilotShortcut,
                      title: t("Show the floating copilot"),
                      onSelect: () => {
                        api.showCopilot().catch(() => {});
                      },
                    },
                  ]
                : []),
              ...(recording.mode === "listen"
                ? [
                    {
                      key: "mic",
                      icon: <IconMic width={16} height={16} />,
                      label: joining ? "…" : micOn ? t("Turn mic off") : t("Turn mic on"),
                      disabled: joining,
                      onSelect: toggleMic,
                    },
                  ]
                : []),
              ...(oneOnOne
                ? [
                    {
                      key: "speakers",
                      icon: <IconUsers width={16} height={16} />,
                      label: t("Separate speakers"),
                      title: t("Someone else joined: tell their voices apart from now on"),
                      onSelect: () => {
                        setOneOnOne(false);
                        api.separateSpeakersNow().catch(() => setOneOnOne(true));
                      },
                    },
                  ]
                : []),
              {
                key: "bookmark",
                icon: <IconBookmark width={16} height={16} />,
                label: t("Bookmark"),
                shortcut: bookmarkShortcut,
                onSelect: () => {
                  api.addBookmark().catch(() => setNotice(t("Bookmark not saved. Try again.")));
                },
              },
            ]}
          />
          <div className="live-primary">
            <button className="btn" onClick={togglePause}>
              {paused ? t("Resume") : t("Pause")}
            </button>
            <button className="btn stop" onClick={stop} disabled={stopping}>
              <IconStop /> {stopping ? t("Saving…") : t("Stop")}
            </button>
          </div>
        </div>
      </header>

      {/* Needs attention: amber, like the badge (audit F.5). An icon, one sentence, its action. */}
      {micBlocked && (
        <div className="banner action warn" role="alert">
          <span className="banner-line">
            <IconAlert width={16} height={16} /> {t("Apartee can't hear your microphone.")}
          </span>
          <button className="btn" onClick={() => api.openPrivacySettings("microphone")}>
            {t("Open System Settings")}
          </button>
        </div>
      )}
      {noCallAudio && (
        <div className="banner action warn" role="alert">
          <span className="banner-line">
            <IconAlert width={16} height={16} /> {t("No call audio: allow Apartee under System Audio Recording.")}
          </span>
          <button className="btn" onClick={() => api.openPrivacySettings("audio")}>
            {t("Open System Settings")}
          </button>
        </div>
      )}
      {macBusy && !paused && (
        <div className="banner warn" role="status">
          <span className="banner-line">
            <IconAlert width={16} height={16} /> {t("Your Mac is busy and may miss words: close other apps.")}
          </span>
        </div>
      )}
      {stopError && (
        <div className="banner action" role="alert">
          <span className="banner-line">
            <IconAlert width={16} height={16} /> {t("Still recording: the call didn't stop ({error}).", { error: stopError })}
          </span>
          <button className="btn" onClick={stop} disabled={stopping}>
            {t("Try again")}
          </button>
        </div>
      )}
      {/* Worded once, without "Copilot: Copilot: …" or a vendor's name (audit E.3). */}
      {copilotError && (
        <div className="banner" role="status">
          <span className="banner-line">
            <IconAlert width={16} height={16} /> {t("Copilot: {error}", { error: copilotMessage(copilotError) })}
          </span>
        </div>
      )}
      {notice && <div className="toast" role="status">{notice}</div>}

      <div className={`live-body${showTranscript ? "" : " transcript-hidden"}`}>
        <section className="panel transcript-panel" aria-label={t("Transcript")}>
          <header className="transcript-head">
            <span className="group-title">{t("Transcript")}</span>
            <button className="btn quiet small-btn" onClick={() => setShowTranscript((v) => !v)} aria-expanded={showTranscript}>
              {showTranscript ? t("Hide") : t("Show")}
            </button>
          </header>
          {/* Always mounted: the lines keep coming in while the transcript is hidden. */}
          <LiveTranscript
            show={showTranscript}
            recording={recording}
            names={names}
            paused={paused}
            onPickVoice={setFocusVoice}
            onVoices={setVoices}
            onClientHeard={setClientHeard}
          />
        </section>

        {showSide && (
          <aside className="live-copilot" aria-label={t("Answers and checklist")}>
            {copilotActive && (
              <form
                className="now-showing"
                onSubmit={(e) => {
                  e.preventDefault();
                  sendTopic();
                }}
              >
                <label htmlFor="now-showing" className="group-title">
                  {t("Now showing")}
                </label>
                <input
                  id="now-showing"
                  className="field"
                  list="now-showing-steps"
                  placeholder={t("e.g. Single sign-on")}
                  value={nowShowing}
                  onChange={(e) => setNowShowing(e.target.value)}
                  onBlur={sendTopic}
                />
                <datalist id="now-showing-steps">
                  {checklist
                    .filter((c) => c.kind === "step")
                    .map((c) => (
                      <option key={c.id} value={c.text} />
                    ))}
                </datalist>
                {/* Sent: a tick, not a sentence. */}
                {sentTopic && sentTopic === nowShowing.trim() && (
                  <IconCheck className="now-showing-sent" width={14} height={14} aria-label={t("Answers are scoped to it")} />
                )}
              </form>
            )}
            <BattlecardList cards={battlecards} onClose={closeBattlecard} />
            {copilotActive && (
              <>
                <h2 className="group-title label-icon">
                  <IconSpark width={14} height={14} /> {t("Answers")}
                </h2>
                {current ? (
                  <SuggestionCard s={current} compact />
                ) : (
                  <div className="panel copilot-wait">
                    <p>{asking ? t("Answering…") : t("No question yet")}</p>
                  </div>
                )}
              </>
            )}
            <SpeakersPanel
              voices={voices}
              names={names}
              attendees={attendees}
              focus={focusVoice}
              onFocused={() => setFocusVoice(null)}
              check={(v, name) => api.checkSpeakerName(null, null, v, name)}
              onSave={async (v, info) => {
                try {
                  setNames(await api.setSpeaker(v, info.name, info.side));
                } catch {
                  /* recording ended */
                }
              }}
            />
            <ChecklistPanel
              items={checklist}
              onTurnOff={async () => {
                try {
                  await api.turnOffChecklist();
                  setChecklist([]);
                } catch {
                  /* recording ended */
                }
              }}
            />
            {earlier.length > 0 && (
              <div className="earlier">
                <h2 className="group-title">{t("Earlier")}</h2>
                {earlier.map((s) => (
                  <details key={s.id}>
                    <summary>{s.question}</summary>
                    {s.not_in_kb ? (
                      <p className="kb-tag">{t("Not in your knowledge")}</p>
                    ) : (
                      <ul>
                        {s.bullets.map((b, i) => (
                          <li key={i}>{b}</li>
                        ))}
                      </ul>
                    )}
                  </details>
                ))}
              </div>
            )}
          </aside>
        )}
      </div>
    </div>
  );
}

/**
 * The live transcript with its own lines: each word (several a second) redraws only this,
 * not the header, the answers or the panels. While the window is hidden, words are held and
 * drawn at once when it shows again.
 */
const LiveTranscript = memo(function LiveTranscript({
  show,
  recording,
  names,
  paused,
  onPickVoice,
  onVoices,
  onClientHeard,
}: {
  show: boolean;
  recording: RecordingMeta;
  names: SpeakerNames;
  paused: boolean;
  onPickVoice: (voice: number) => void;
  /** The voices heard so far, sent only when a new one appears. */
  onVoices: (voices: number[]) => void;
  onClientHeard: (heard: boolean) => void;
}) {
  const [lines, setLines] = useState<TranscriptLine[]>([]);
  useEffect(() => {
    // Latest version of each line, by id, while the window is hidden.
    const held = new Map<number, TranscriptLine>();
    const flush = () => {
      if (!held.size) return;
      const batch = [...held.values()];
      held.clear();
      setLines((prev) => batch.reduce(upsertLine, prev));
    };
    const shown = () => {
      if (!document.hidden) flush();
    };
    document.addEventListener("visibilitychange", shown);
    const un = subscribe([
      events.onTranscript((l) => {
        if (document.hidden) {
          held.delete(l.id);
          held.set(l.id, l);
          return;
        }
        flush();
        setLines((prev) => upsertLine(prev, l));
      }),
    ]);
    return () => {
      document.removeEventListener("visibilitychange", shown);
      un();
    };
  }, []);

  const lastVoices = useRef<number[]>([]);
  const lastHeard = useRef(false);
  useEffect(() => {
    const v = voicesIn(lines);
    const prev = lastVoices.current;
    if (v.length !== prev.length || v.some((x, i) => x !== prev[i])) {
      lastVoices.current = v;
      onVoices(v);
    }
    const heard = lines.some((l) => l.speaker === "client");
    if (heard !== lastHeard.current) {
      lastHeard.current = heard;
      onClientHeard(heard);
    }
  }, [lines, onVoices, onClientHeard]);

  if (!show) return null;
  return (
    <Transcript
      lines={lines}
      mode={recording.mode}
      names={names}
      onPickVoice={onPickVoice}
      onCorrect={async (lineId, heard, term) => {
        // The changed lines come back as transcript events too.
        const changed = await api.correctTranscript(recording.project_id, recording.id, lineId, heard, term);
        setLines((prev) => changed.reduce(upsertLine, prev));
      }}
      live
      empty={<p>{paused ? t("Paused") : t("Listening…")}</p>}
    />
  );
});

type LiveMenuItem = {
  key: string;
  icon: ReactNode;
  label: string;
  /** Shown on the right, as on the button it replaces. */
  shortcut?: string;
  title?: string;
  disabled?: boolean;
  onSelect: () => void;
};

/**
 * The header's "More" menu. MoreMenu (ui.tsx) takes text-only items, without an icon, a shortcut
 * or a title, so this is the same menu (same classes, same keys) with those three.
 */
function LiveMoreMenu({ items }: { items: LiveMenuItem[] }) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const entries = () => [...(wrap.current?.querySelectorAll<HTMLButtonElement>(".menu-item:not(:disabled)") ?? [])];
  useEffect(() => {
    if (!open) return;
    entries()[0]?.focus();
    const away = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };
  return (
    <div
      className="more-menu"
      ref={wrap}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.preventDefault();
          close();
        } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          const els = entries();
          const i = els.indexOf(document.activeElement as HTMLButtonElement);
          els[(i + (e.key === "ArrowDown" ? 1 : -1) + els.length) % els.length]?.focus();
        } else if (e.key === "Tab") setOpen(false);
      }}
    >
      <button ref={button} className="btn" aria-haspopup="menu" aria-expanded={open} title={t("More actions")} onClick={() => setOpen((o) => !o)}>
        <IconMore /> {t("More")}
      </button>
      {open && (
        <div className="menu" role="menu" aria-label={t("More actions")}>
          {items.map((it) => (
            <button
              key={it.key}
              role="menuitem"
              className="menu-item"
              title={it.title}
              disabled={it.disabled}
              onClick={() => {
                close();
                it.onSelect();
              }}
            >
              {it.icon}
              {it.label}
              {it.shortcut && <kbd>{it.shortcut}</kbd>}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** The call's elapsed time: its own one-second tick, so the rest of the screen doesn't redraw every second (audit A.6). */
function LiveTimer({ startedAt, pausedTotal, pausedSince }: { startedAt: number; pausedTotal: number; pausedSince: number | null }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(tick);
  }, []);
  const elapsed = now - startedAt - pausedTotal - (pausedSince ? now - pausedSince : 0);
  return (
    <span className="live-timer" aria-label={t("Elapsed time")}>
      {formatClock(elapsed)}
    </span>
  );
}
