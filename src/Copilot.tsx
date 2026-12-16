import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, events, subscribe, CopilotShows, CopilotStatus, ItemState, Suggestion } from "./api";
import { IconChevron, IconPencil, IconScreenShare, IconSettings, IconSpark, IconStop, IconX } from "./icons";
import { SuggestionCard, pushSuggestion } from "./SuggestionCard";
import { BattlecardList, useBattlecards } from "./Battlecard";
import { useCopilotShortcut, useHelpShortcut } from "./useHelpShortcut";
import { copilotMessage, t } from "./i18n";
import { StillThereBanner } from "./StillThere";
import { ConsentReminder, useConsentCard } from "./Consent";
import { readingTimeMs, saveCopilotPref, useCopilotPrefs, WIDTH } from "./copilotPrefs";
import { attentionHelp, attentionLabel, LiveLevels, useAttention } from "./Health";
import { CopilotChecklist } from "./Checklist";
import { TranscriptStrip } from "./TranscriptStrip";
import { CopilotAsk } from "./Ask";
import { NudgeLine, NudgePip, useNudge } from "./Nudge";

/** A finished answer is marked done by itself after this long (any card timing). */
const ANSWER_DONE_AFTER_MS = 2 * 60_000;

/** Width of the folded pill (points). The unfolded panel's is a setting (card 3.6); height follows the content. */
const PILL_WIDTH = 248;
/** Notch mode (list 9): each side of the notch, for the status dot and the audio bars. */
const WING = 86;

/**
 * The floating copilot: a dark heads-up panel over the presenter's desktop,
 * hidden from screen sharing. It sits as a slim pill while nothing needs
 * answering, unfolds by itself when a question, battlecard or error comes in,
 * and folds back once the answer is closed.
 */
export function CopilotWindow() {
  const [listening, setListening] = useState(false);
  const [paused, setPaused] = useState(false);
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  const [dismissed, setDismissed] = useState<number | null>(null);
  const [status, setStatus] = useState<CopilotStatus | null>(null);
  const [asking, setAsking] = useState(false);
  // Ending the call from the copilot takes two presses: the first arms the button for a few seconds.
  const [ending, setEnding] = useState<"no" | "armed" | "saving">("no");
  const endTimer = useRef(0);
  const [collapsed, setCollapsed] = useState(false);
  const helpShortcut = useHelpShortcut();
  // Answers on request (Settings → Answers): the idle line says so, or a silent copilot looks broken.
  const [shows, setShows] = useState<CopilotShows>({ answers: true, battlecards: true, exact: false });
  useEffect(() => {
    api.copilotShows().then(setShows).catch(() => {});
    const off = api.onCopilotShows(setShows);
    return () => {
      off.then((f) => f()).catch(() => {});
    };
  }, []);
  const copilotShortcut = useCopilotShortcut();
  const [battlecards, closeBattlecard] = useBattlecards();
  const seen = useRef(new Set<number>());
  const consent = useConsentCard();
  const consentOpen = useRef(false);
  consentOpen.current = consent !== null;
  const look = useCopilotPrefs();
  // Call-audio health and the checklist (cards 4.1–4.3).
  const attention = useAttention();
  const [nudge, clearNudge] = useNudge();
  const [listenOnly, setListenOnly] = useState(false);
  const [checklist, setChecklist] = useState<ItemState[]>([]);
  // Visible in screen shares (card 4.5): a tag on the panel so nobody forgets.
  const [inShares, setInShares] = useState(false);
  // Theme (card 4.8): "system" follows macOS.
  const [systemDark, setSystemDark] = useState(() => window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true);
  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
    if (!mq) return;
    const on = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  const light = look.theme === "light" || (look.theme === "system" && !systemDark);
  const [width, setWidth] = useState(look.width);
  useEffect(() => setWidth(look.width), [look.width]);
  // Which answer is shown: 0 is the newest (card 3.4).
  const [pos, setPos] = useState(0);
  const count = useRef(0);
  count.current = suggestions.length;

  // Notch mode (list 9): docked at the top centre, folded into a band around the notch.
  const [placement, setPlacement] = useState<"floating" | "notch">("floating");
  const [notch, setNotch] = useState({ has_notch: false, width: 180, height: 32 });
  const inNotch = placement === "notch";
  const bandWidth = notch.width + 2 * WING;
  // Opened by hovering the band (not by an answer): folds again when the pointer leaves.
  const hoverOpened = useRef(false);
  const leaveTimer = useRef<number | undefined>(undefined);

  const expand = () => {
    hoverOpened.current = false;
    api.setCopilotCollapsed(false).catch(() => {});
  };
  const collapse = () => api.setCopilotCollapsed(true).catch(() => {});

  useEffect(() => {
    document.documentElement.classList.add("hud-window");
    api.copilotCollapsed().then(setCollapsed).catch(() => {});
    api
      .getStatus()
      .then((s) => {
        setListening(s.listening);
        setPaused(s.paused);
        setListenOnly(s.recording?.mode === "listen");
      })
      .catch(() => {});
    api
      .liveChecklist()
      .then(setChecklist)
      .catch(() => {});
    const loadWin = () =>
      api
        .copilotWindowPrefs()
        .then((p) => {
          setInShares(p.in_shares);
          setPlacement(p.placement ?? "floating");
          if (p.notch) setNotch(p.notch);
        })
        .catch(() => {});
    loadWin();
    return subscribe([
      events.onListening((on) => {
        setListening(on);
        if (on) {
          // Answer numbers start again with each call: forget the last call's.
          seen.current.clear();
          setSuggestions([]);
          setDismissed(null);
          setStatus(null);
          api
            .getStatus()
            .then((s) => setListenOnly(s.recording?.mode === "listen"))
            .catch(() => {});
        } else {
          setChecklist([]);
        }
      }),
      events.onPaused(setPaused),
      // Listen mode, then "Turn mic on": both levels from now on (audit B.11).
      events.onMic((on) => setListenOnly(!on)),
      events.onSuggestion((s) => {
        setSuggestions((prev) => pushSuggestion(prev, s));
        if (s.on_demand) setAsking(false);
        // A new question (not the next streamed chunk of the same one): unfold.
        if (!seen.current.has(s.id)) {
          seen.current.add(s.id);
          setPos(0);
          expand();
          // The first answer makes room: the consent reminder closes by itself.
          if (consentOpen.current) api.consentAction("auto").catch(() => {});
        }
      }),
      events.onHelpRequested(() => {
        setAsking(true);
        expand();
      }),
      events.onCopilotStatus((st) => {
        setAsking(false);
        const shown = st.ok && st.message !== "no_recent_question" ? null : st;
        setStatus(shown);
        if (shown && !shown.ok) expand();
      }),
      events.onCopilotCollapsed(setCollapsed),
      events.onChecklist(setChecklist),
      events.onCopilotInShares(setInShares),
      events.onCopilotPlacement(() => loadWin()),
      events.onAnswerNav((dir) => {
        setPos((p) => (dir === "older" ? Math.min(p + 1, Math.max(0, count.current - 1)) : Math.max(0, p - 1)));
        if (dir === "newer") setDismissed(null);
        expand();
      }),
    ]);
  }, []);

  // Something needs attention (no call audio, mic silent): unfold to say so.
  useEffect(() => {
    if (attention) expand();
  }, [attention]);

  // The consent reminder unfolds the panel when a recording starts.
  useEffect(() => {
    if (consent) expand();
  }, [consent]);

  // A new battlecard unfolds the panel too.
  const cardCount = useRef(0);
  useEffect(() => {
    if (battlecards.length > cardCount.current) expand();
    cardCount.current = battlecards.length;
  }, [battlecards.length]);

  // Size the window to the content: the bar alone when folded, bar + content otherwise.
  const barRef = useRef<HTMLElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  // The last size sent: a streamed answer resizes the content at every chunk, and an
  // unchanged size isn't sent again; changes are sent at most once a frame.
  const lastFit = useRef<string>("");
  useLayoutEffect(() => {
    const fit = (w: number, h: number) => {
      const key = `${w}x${h}`;
      if (key === lastFit.current) return;
      lastFit.current = key;
      api.fitCopilot(w, h).catch(() => {
        lastFit.current = "";
      });
    };
    const measure = () => {
      if (inNotch && collapsed) {
        fit(bandWidth, notch.height);
        return;
      }
      const band = inNotch ? notch.height : 0;
      const bar = barRef.current?.offsetHeight ?? 44;
      const content = collapsed ? 0 : (contentRef.current?.offsetHeight ?? 0) + 1; // + divider
      fit(inNotch ? Math.max(width, bandWidth) : collapsed ? PILL_WIDTH : width, band + bar + content);
    };
    measure();
    let frame = 0;
    const ro = new ResizeObserver(() => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        measure();
      });
    });
    if (barRef.current) ro.observe(barRef.current);
    if (contentRef.current) ro.observe(contentRef.current);
    return () => {
      ro.disconnect();
      if (frame) cancelAnimationFrame(frame);
    };
  }, [collapsed, width, inNotch, bandWidth, notch.height]);

  // The newest answer unless dismissed; an earlier one when the rep steps back (card 3.4).
  const shownIndex = Math.min(pos, Math.max(0, suggestions.length - 1));
  const candidate = suggestions[shownIndex];
  const current = candidate && (shownIndex > 0 || candidate.id !== dismissed) ? candidate : null;
  const nav = {
    position: shownIndex + 1,
    total: suggestions.length,
    older: () => setPos((p) => Math.min(p + 1, suggestions.length - 1)),
    newer: () => {
      setDismissed(null);
      setPos((p) => Math.max(0, p - 1));
    },
  };
  const done = () => {
    if (!current) return;
    if (shownIndex === 0) setDismissed(current.id);
    setPos(0);
    // Answer dealt with and nothing else to show: get out of the way.
    if (battlecards.length === 0 && !consent) collapse();
  };

  // Card timing (card 3.5): "auto" hides a finished answer after its reading time, not while hovered.
  const [hovering, setHovering] = useState(false);
  const doneRef = useRef(done);
  doneRef.current = done;
  useEffect(() => {
    if (look.timing !== "auto" || !current?.done || hovering) return;
    const words = [current.question, ...current.bullets, current.code ?? ""].join(" ");
    const timer = window.setTimeout(() => doneRef.current(), readingTimeMs(words));
    return () => window.clearTimeout(timer);
  }, [look.timing, current?.id, current?.done, hovering]);

  // Whatever the card timing: a finished answer is marked done 2 minutes after it's complete,
  // unless the rep is pointing at it or reading an earlier one.
  useEffect(() => {
    if (!current?.done || hovering || shownIndex !== 0) return;
    const timer = window.setTimeout(() => doneRef.current(), ANSWER_DONE_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [current?.id, current?.done, hovering, shownIndex]);

  // Drag the right edge to make the panel wider (card 3.6); remembered.
  const startResize = (e: React.PointerEvent<HTMLDivElement>) => {
    const startX = e.screenX;
    const startW = width;
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    let w = startW;
    const move = (ev: PointerEvent) => {
      w = Math.round(Math.min(WIDTH.max, Math.max(WIDTH.min, startW + ev.screenX - startX)));
      setWidth(w);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      saveCopilotPref("width", w);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };
  const answering = asking || (current !== null && !current.done);

  /** Stop and save the call from here: the main window opens it, as when stopped there. */
  const endCall = async () => {
    window.clearTimeout(endTimer.current);
    if (ending === "no") {
      setEnding("armed");
      endTimer.current = window.setTimeout(() => setEnding("no"), 4000);
      return;
    }
    setEnding("saving");
    try {
      await api.stopListening();
    } catch (e) {
      setStatus({ ok: false, message: String(e) });
    }
    setEnding("no");
  };

  const ask = async () => {
    setAsking(true);
    try {
      await api.helpNow();
    } catch {
      setAsking(false);
    }
  };

  // One colour language (card 4.2): red recording, blue answering, amber needs attention.
  const state = !listening ? "off" : paused ? "paused" : attention ? "warn" : answering ? "busy" : "on";
  // Notch mode: the panel stays docked, so nothing in it drags the window.
  const drag = inNotch ? {} : { "data-tauri-drag-region": true };
  const stateText = {
    off: t("No call"),
    paused: t("Paused"),
    warn: attention ? attentionLabel(attention) : "",
    busy: t("Answering…"),
    on: t("Listening"),
  }[state];

  const foldLabel = collapsed ? t("Expand the copilot") : t("Collapse the copilot");

  return (
    <div
      className={`hud text-${look.textSize}${light && !inNotch ? " light" : ""}${collapsed ? " folded" : ""}${inNotch ? ` notch ${state === "warn" ? "edge-warn" : listening && !paused ? "edge-rec" : ""}` : ""}`}
      onMouseEnter={() => window.clearTimeout(leaveTimer.current)}
      onMouseLeave={() => {
        if (!inNotch || !hoverOpened.current) return;
        leaveTimer.current = window.setTimeout(() => {
          hoverOpened.current = false;
          collapse();
        }, 700);
      }}
    >
      {inNotch && (
        // The band around the notch (card 9.1): the status dot left, the audio bars right; hover to open.
        <div
          className="notch-band"
          style={{ height: notch.height }}
          onMouseEnter={() => {
            if (!collapsed) return;
            hoverOpened.current = true;
            api.setCopilotCollapsed(false).catch(() => {});
          }}
        >
          <span className="notch-wing left">
            <span className={`hud-status ${state}`} title={stateText}>
              <span className="hud-dot" aria-hidden="true" />
            </span>
            {collapsed && listening && nudge && <NudgePip nudge={nudge} onOpen={expand} />}
          </span>
          <span className="notch-gap" style={{ width: notch.width }} aria-hidden="true" />
          <span className="notch-wing right">
            {listening && !paused && <LiveLevels listenOnly={listenOnly} warn={attention === "no_call_audio"} />}
          </span>
        </div>
      )}
      {(!inNotch || !collapsed) && (
      <header
        ref={barRef}
        className="hud-bar"
        {...drag}
        // Double-click anywhere on the bar but its buttons: fold (or unfold) the copilot. Caught
        // before the window's drag handler, which would otherwise take it as "maximize".
        onMouseDown={(e) => {
          if (e.detail !== 2 || e.button !== 0 || (e.target as HTMLElement).closest("button, a, input, textarea")) return;
          e.preventDefault();
          e.nativeEvent.stopImmediatePropagation();
          if (collapsed) expand();
          else collapse();
        }}
        // On macOS the drag handler maximizes on the double-click's mouse-up: stop that too.
        onMouseUp={(e) => {
          if (e.detail === 2 && e.button === 0 && !(e.target as HTMLElement).closest("button, a, input, textarea")) e.nativeEvent.stopImmediatePropagation();
        }}
      >
        <img
          className="hud-mark"
          src="/brand/apartee-symbol-small-reversed.svg"
          width={18}
          height={18}
          alt=""
          draggable={false}
          {...drag}
        />
        <span className={`hud-status ${state}`} role="status" {...drag}>
          <span className="hud-dot" aria-hidden="true" {...drag} />
          {/* Shrinks with "…" so the buttons on the right always fit (audit E.5). */}
          <span className="hud-status-text" title={stateText} {...drag}>
            {stateText}
          </span>
        </span>
        {/* In the notch the band above already shows the levels: mounted once (one subscription). */}
        {!inNotch && listening && !paused && <LiveLevels listenOnly={listenOnly} warn={attention === "no_call_audio"} />}
        <span className="spacer" {...drag} />
        {collapsed && listening && nudge && <NudgePip nudge={nudge} onOpen={expand} />}
        {inShares && (
          <button
            className="hud-shares-tag"
            onClick={() => api.openSettings("copilot", "Show Apartee in screen shares").catch(() => {})}
            aria-label={t("Visible in shares")}
            title={t("Visible in screen shares and recordings")}
          >
            <IconScreenShare width={14} height={14} />
          </button>
        )}
        {listening && (
          <button
            className={`hud-icon hud-end${ending === "no" ? "" : " armed"}`}
            onClick={endCall}
            disabled={ending === "saving"}
            title={ending === "armed" ? t("Press again to end the call") : t("End the call")}
            aria-label={ending === "armed" ? t("Press again to end the call") : t("End the call")}
          >
            <IconStop width={12} height={12} />
            {ending !== "no" && <span>{ending === "saving" ? t("Saving…") : t("End")}</span>}
          </button>
        )}
        {listening && (
          <button className="hud-icon" onClick={() => api.openNotesWindow().catch(() => {})} title={`${t("Take notes")} (⌃⇧N)`} aria-label={t("Take notes")}>
            <IconPencil width={15} height={15} />
          </button>
        )}
        {listening && (
          <button
            className="hud-icon"
            onClick={ask}
            disabled={asking || paused}
            title={t("Ask about the last minute ({shortcut})", { shortcut: helpShortcut })}
            aria-label={t("Help me now")}
          >
            <IconSpark width={16} height={16} />
          </button>
        )}
        {!collapsed && (
          <button
            className="hud-icon"
            onClick={() => api.openSettings("copilot").catch(() => {})}
            title={t("Copilot settings")}
            aria-label={t("Copilot settings")}
          >
            <IconSettings width={15} height={15} />
          </button>
        )}
        <button
          className="hud-icon"
          onClick={collapsed ? expand : collapse}
          title={`${foldLabel} (${copilotShortcut})`}
          aria-label={foldLabel}
          aria-expanded={!collapsed}
        >
          <IconChevron width={16} height={16} className={`chev ${collapsed ? "down" : "up"}`} />
        </button>
        {!collapsed && (
          <button
            className="hud-icon"
            onClick={() => api.hideCopilot().catch(() => {})}
            title={`${t("Hide the copilot")} (${copilotShortcut})`}
            aria-label={t("Hide the copilot")}
          >
            <IconX width={15} height={15} />
          </button>
        )}
      </header>
      )}

      {!collapsed && !inNotch && (
        <div className="hud-resize" onPointerDown={startResize} role="separator" aria-orientation="vertical" aria-label={t("Copilot width")} />
      )}
      {!collapsed && (
        <div className="hud-scroll">
          <div ref={contentRef} className="hud-content" onMouseEnter={() => setHovering(true)} onMouseLeave={() => setHovering(false)}>
            <StillThereBanner />
            {consent && <ConsentReminder card={consent} />}
            {attention && <div className="hud-banner warn" role="status">{attentionHelp(attention)}</div>}
            {status && (
              <div className={`hud-banner${status.ok ? "" : " error"}`} role={status.ok ? "status" : "alert"}>
                {copilotMessage(status.message)}
              </div>
            )}
            <BattlecardList cards={battlecards} onClose={closeBattlecard} />
            {current ? (
              <SuggestionCard key={current.id} s={current} dismissText={t("Done")} onDismiss={done} nav={nav} glance />
            ) : (
              battlecards.length === 0 &&
              !consent && (
                <div className="hud-empty">
                  {/* At most four words; the shortcut as keycaps. */}
                  <p>
                    {!listening
                      ? t("Start a call first")
                      : asking
                        ? t("Answering…")
                        : // Not "listening" when answers can't come (audit F.5).
                          attention === "no_call_audio"
                          ? t("Waiting for call audio")
                          : shows.answers
                            ? t("No question yet")
                            : t("Answers on request")}
                    {listening && !asking && attention !== "no_call_audio" && <kbd>{helpShortcut}</kbd>}
                  </p>
                  {listening && suggestions.length > 0 && (
                    <p className="hud-hint">
                      {t("Earlier answers")} <kbd>⌃⇧←</kbd>
                      <kbd>⌃⇧→</kbd>
                    </p>
                  )}
                </div>
              )
            )}
            {listening && <NudgeLine nudge={nudge} onClose={clearNudge} />}
            {listening && (
              <CopilotAsk
                disabled={paused}
                onLocal={(s) => {
                  setSuggestions((prev) => pushSuggestion(prev, s));
                  setDismissed(null);
                  setPos(0);
                }}
              />
            )}
            <CopilotChecklist items={checklist} />
            {look.transcript && listening && <TranscriptStrip listenOnly={listenOnly} />}
          </div>
        </div>
      )}
    </div>
  );
}
