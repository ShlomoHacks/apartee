// The "Record this call?" card (build plan, card 6.6), in its own small window at
// the top centre (or where it was dragged), hidden from screen sharing. With the
// attendee brief (card 6.7): who's on the call from the prospect, who's new,
// and what they asked last time.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, AttendeeBrief, CallCardView, events, ProjectSummary, subscribe } from "./api";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { IconLock, IconMore, IconX } from "./icons";
import { startError, t, tp } from "./i18n";

const LABEL = "callcard";
const NEW = "__new";

export function BriefLine({ brief }: { brief: AttendeeBrief }) {
  return (
    <span>
      {tp(brief.people.length, "{n} person from {company}", "{n} people from {company}", { company: brief.company })}
      {brief.new_count > 0 && ` · ${tp(brief.new_count, "{n} new", "{n} new")}`}
    </span>
  );
}

/** The people, with their role, "New", and what they asked last time. */
export function BriefPeople({ brief }: { brief: AttendeeBrief }) {
  return (
    <ul className="brief-people">
      {brief.people.map((p) => (
        <li key={p.email ?? p.name}>
          <b>{p.name}</b>
          {p.role && <span className="brief-role"> · {p.role}</span>}
          {!p.known && <span className="brief-new">{t("New")}</span>}
          {p.asked.length > 0 && <span className="brief-asked">{t("Asked last time: {q}", { q: p.asked.join(" · ") })}</span>}
        </li>
      ))}
    </ul>
  );
}

/** Untouched this long, the card folds into the menu bar ("Record this call?"). */
const FOLD_MS = 60_000;
/**
 * Start hands over to the main window, which answers by closing the card or sending the
 * reason back. No answer after this long (the main window is still on the welcome screens,
 * which don't start recordings): stop saying "Starting…".
 */
const START_WAIT_MS = 25_000;

/**
 * One line to answer one question: record this call? The meeting, when and where, the
 * prospect as text (a menu only to change it), Start, and ✕ with what to remember. It folds
 * into the menu bar after a minute untouched, and can be dragged anywhere (remembered).
 */
export function CallCardWindow() {
  const [card, setCard] = useState<CallCardView | null>(null);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [choice, setChoice] = useState<string>(NEW);
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);
  const [changing, setChanging] = useState(false);
  const [menu, setMenu] = useState(false);
  const [people, setPeople] = useState(false);
  const [hover, setHover] = useState(false);
  const shownKey = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.documentElement.classList.add("hud-window");
    const show = (c: CallCardView | null) => {
      setCard(c);
      // A failed start comes back with its reason: the card stays to try again (audit A.13).
      setError(c?.error ?? null);
      setBusy(false);
      if (!c) {
        shownKey.current = null;
        return;
      }
      // The same meeting's card, refreshed (its call was detected, audit B.10): keep what the
      // person already chose.
      if (c.key === shownKey.current) return;
      shownKey.current = c.key;
      setChoice(c.project_id ?? NEW);
      setNewName(c.suggested_name ?? "");
      setChanging(false);
      setMenu(false);
      setPeople(false);
      api
        .listProjects()
        .then(setProjects)
        .catch(() => {});
    };
    api
      .callCard()
      .then(show)
      .catch(() => {});
    return subscribe([events.onCallCard(show)]);
  }, []);

  // The window follows the card's height.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const fit = () => api.fitPopup(LABEL, el.offsetHeight).catch(() => {});
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, [card]);

  // A minute untouched: it folds into the menu bar, out of the way for the rest of the call.
  // Not while the pointer is on it, a choice is being made, or a start is under way or failed.
  const typing = changing || choice === NEW;
  useEffect(() => {
    if (!card || card.folded || busy || error || menu || hover) return;
    const timer = window.setTimeout(() => api.callCardFold().catch(() => {}), typing ? 2 * FOLD_MS : FOLD_MS);
    return () => window.clearTimeout(timer);
  }, [card, busy, error, menu, hover, typing]);

  useEffect(() => {
    if (!busy) return;
    const timer = window.setTimeout(() => {
      setBusy(false);
      setError(t("Not started: start it from the Apartee window."));
    }, START_WAIT_MS);
    return () => window.clearTimeout(timer);
  }, [busy]);

  if (!card) return <div ref={ref} />;
  // The meeting's name; with none (no calendar), the app it's in: "Call in Zoom".
  const who = card.event?.title || card.suggested_name || (card.app ? t("Call in {app}", { app: card.app }) : t("A call"));
  const chosen = projects.find((p) => p.id === choice);
  const locked = card.do_not_record || !!chosen?.do_not_record;
  const creating = choice === NEW;
  // What the ⋯ menu can remember for this call (nothing to offer: no ⋯).
  const moreLabel = t("More options");
  const canRemember = !!card.event || !!card.app || !!card.asks_internal || (!!chosen && !locked);

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      // Stays "Starting…" until the recording runs (the card then closes) or the reason
      // it couldn't start comes back.
      await api.callCardStart(creating ? null : choice, creating ? newName.trim() : null);
    } catch (e) {
      setError(startError(e));
      setBusy(false);
    }
  };
  const never = (what: "meeting" | "app" | "internal") => api.callCardNever(what).catch((e) => setError(String(e)));
  const always = async () => {
    setMenu(false);
    try {
      await api.callCardAlways(choice);
      await start();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div
      ref={ref}
      className="hud call-card"
      role="dialog"
      aria-label={t("Record this call?")}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      // Drag it from anywhere but its buttons and fields; where it's left is remembered.
      onMouseDown={(e) => {
        if (e.button !== 0 || (e.target as Element).closest("button, input, select, textarea, a")) return;
        getCurrentWindow()
          .startDragging()
          .catch(() => {});
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && menu) {
          e.preventDefault();
          setMenu(false);
        }
      }}
    >
      <header className="call-card-head">
        <img className="hud-mark" src="/brand/apartee-symbol-small-reversed.svg" width={16} height={16} alt="" draggable={false} />
        <span className="call-card-title">
          <span className="call-card-name">{who}</span>
          <span className="call-card-when">
            {card.source === "calendar" ? t("Starts in a minute") : t("On a call now")}
            {card.app ? ` · ${card.app}` : ""}
            {card.brief && (
              <>
                {" · "}
                <button className="call-card-people" aria-expanded={people} onClick={() => setPeople((o) => !o)}>
                  {tp(card.brief.people.length, "{n} person", "{n} people")}
                  {card.brief.new_count > 0 && ` · ${tp(card.brief.new_count, "{n} new", "{n} new")}`}
                </button>
              </>
            )}
          </span>
        </span>
        {/* More: what to remember, so the same question isn't asked again. */}
        {canRemember && (
          <button className="hud-icon call-card-x" aria-haspopup="menu" aria-expanded={menu} aria-label={moreLabel} title={moreLabel} onClick={() => setMenu((o) => !o)}>
            <IconMore width={15} height={15} />
          </button>
        )}
        {/* Close: not this call. */}
        <button className="hud-icon call-card-x" aria-label={t("Close")} title={t("Close")} onClick={() => api.callCardDismiss().catch(() => {})}>
          <IconX width={14} height={14} />
        </button>
      </header>

      {people && card.brief && <BriefPeople brief={card.brief} />}

      {menu ? (
        // What to remember, so the same question isn't asked again.
        <div className="call-card-menu" role="menu" aria-label={moreLabel}>
          {card.event && (
            <button role="menuitem" autoFocus onClick={() => never("meeting")}>
              {t("Never for “{title}”", { title: card.event.title || t("this meeting") })}
            </button>
          )}
          {card.app && (
            <button role="menuitem" onClick={() => never("app")}>
              {t("Never in {app}", { app: card.app })}
            </button>
          )}
          {card.asks_internal && (
            <button role="menuitem" onClick={() => never("internal")}>
              {t("Never for internal meetings")}
            </button>
          )}
          {chosen && !locked && (
            <button role="menuitem" className="positive" onClick={always}>
              {t("Always record {name}", { name: chosen.name })}
            </button>
          )}
        </div>
      ) : locked ? (
        <p className="call-card-lock">
          <IconLock width={13} height={13} /> {t("Not recorded: prospect set to “Don't record”.")}
        </p>
      ) : (
        // A form, so Return in the name field starts it like the button.
        <form
          className={`call-card-main${creating ? " creating" : ""}`}
          onSubmit={(e) => {
            e.preventDefault();
            if (!busy && !(creating && !newName.trim())) start();
          }}
        >
          <div className="call-card-prospect">
            {changing ? (
              <select
                className="field"
                autoFocus
                value={choice}
                aria-label={t("Prospect")}
                onChange={(e) => {
                  setChoice(e.target.value);
                  if (e.target.value !== NEW) setChanging(false);
                }}
              >
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
                <option value={NEW}>{t("New prospect…")}</option>
              </select>
            ) : (
              !creating && (
                <span className="call-card-who">
                  <b>{chosen?.name ?? "…"}</b>{" "}
                  <button type="button" className="link-btn" onClick={() => setChanging(true)}>
                    {t("Change")}
                  </button>
                </span>
              )
            )}
            {/* A new prospect is named here, in view: Start never creates one unseen. */}
            {creating && !changing && <span className="call-card-new">{t("New prospect")}</span>}
            {creating && (
              <input
                className="field"
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                placeholder={t("Prospect name")}
                aria-label={t("New prospect name")}
              />
            )}
            {creating && !changing && projects.length > 0 && (
              <button type="button" className="link-btn" onClick={() => setChanging(true)}>
                {t("Change")}
              </button>
            )}
          </div>
          <button type="submit" className="btn record" disabled={busy || (creating && !newName.trim())}>
            <span className="rec-dot" aria-hidden="true" />
            {busy ? t("Starting…") : creating ? t("Create and record") : t("Record call")}
          </button>
        </form>
      )}
      {error && (
        <div className="hud-banner warn call-card-error" role="alert">
          {error}
        </div>
      )}
    </div>
  );
}
