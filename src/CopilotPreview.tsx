// Settings → Copilot and Answers: the floating copilot as it will look on a call, with a
// made-up answer, drawn by the real card with this Mac's settings. It redraws as each setting
// changes, so text size, theme, answer style, length and tone are seen before a call.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { prefs, type AnswerStyle, type Suggestion } from "./api";
import { useAnswerStyle } from "./answerView";
import { readingTimeMs, useCopilotPrefs } from "./copilotPrefs";
import { IconChevron, IconSettings, IconSpark, IconX } from "./icons";
import { SuggestionCard } from "./SuggestionCard";
import { t } from "./i18n";

/** The made-up answer, following the answer length and tone. */
function sample(style: AnswerStyle | null): Suggestion {
  const short = style?.length === "short";
  const friendly = style?.tone === "friendly";
  const say = short
    ? friendly
      ? t("Yes! SAML with Okta, and it can be mandatory.")
      : t("Yes: SAML with Okta, mandatory if you want.")
    : friendly
      ? t("Yes, happily! SAML with Okta, and your admins can make it mandatory for everyone.")
      : t("Yes, SAML with Okta, and your admins can make it mandatory for everyone.");
  const bullets = short
    ? [t("SAML with Okta, Entra ID and Google"), t("Admins can make it mandatory")]
    : [
        t("Yes: SAML single sign-on with Okta, Microsoft Entra ID and Google."),
        t("Admins can require it for every user, in Settings → Security."),
        t("User provisioning (SCIM) comes with the Enterprise plan."),
      ];
  return {
    id: -1,
    question: t("Single sign-on with Okta, mandatory for everyone?"),
    bullets,
    say,
    source: null,
    source_verified: true,
    not_in_kb: false,
    done: true,
    latency_ms: 0,
    on_demand: false,
    check: null,
    local: true,
  };
}

function useSystemDark(): boolean {
  const [dark, setDark] = useState(() => window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true);
  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
    if (!mq) return;
    const on = (e: MediaQueryListEvent) => setDark(e.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return dark;
}

/** The tallest the drawn copilot gets, in points. */
const MAX_HEIGHT = 250;

export function CopilotPreview() {
  const look = useCopilotPrefs();
  const style = useAnswerStyle();
  const systemDark = useSystemDark();
  const light = look.theme === "light" || (look.theme === "system" && !systemDark);
  const [shown, setShown] = useState(() => prefs.get("settings.preview") !== "hidden");
  const toggle = () => {
    prefs.set("settings.preview", shown ? "hidden" : "shown");
    setShown(!shown);
  };
  // Drawn at the copilot's real size, scaled down only when it doesn't fit: the window's width,
  // and a height that leaves room for the settings under it.
  const stage = useRef<HTMLDivElement>(null);
  const hud = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState<number>(look.width);
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => {
    const el = stage.current;
    const panel = hud.current;
    if (!el || !panel) return;
    const measure = () => {
      setRoom(el.clientWidth - 32);
      setHeight(panel.offsetHeight);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    ro.observe(panel);
    return () => ro.disconnect();
  }, [shown]);
  const scale = Math.min(1, room / look.width, height ? MAX_HEIGHT / height : 1);
  const s = sample(style);
  const words = [s.question, ...(style?.view === "bullets" ? s.bullets : [s.say ?? ""])].join(" ");

  return (
    <section className="copilot-preview" aria-labelledby="copilot-preview-title">
      <div className="copilot-preview-head">
        <h2 className="group-title" id="copilot-preview-title">
          {t("Preview")}
        </h2>
        {/* How long this answer would stay, when answers hide by themselves. */}
        <span className="copilot-preview-note">{shown && look.timing === "auto" ? t("Hides after about {n} s", { n: Math.round(readingTimeMs(words) / 1000) }) : null}</span>
        <button className="link-btn" onClick={toggle} aria-expanded={shown} aria-controls="copilot-preview-stage">
          {shown ? t("Hide") : t("Show")}
        </button>
      </div>
      {shown && (
        <>
          <div className="copilot-preview-stage" id="copilot-preview-stage" ref={stage}>
            {/* A picture of the copilot: nothing in it can be clicked or reached by Tab. */}
            <div className="copilot-preview-frame" style={{ width: look.width * scale, height: height * scale }}>
            <div
              ref={hud}
              className={`hud preview text-${look.textSize}${light ? " light" : ""}`}
              style={{ width: look.width, transform: `scale(${scale})` }}
              aria-hidden="true"
              inert
            >
              <header className="hud-bar">
                <img className="hud-mark" src="/brand/apartee-symbol-small-reversed.svg" width={18} height={18} alt="" draggable={false} />
                <span className="hud-status on">
                  <span className="hud-dot" />
                  <span className="hud-status-text">{t("Listening")}</span>
                </span>
                <span className="spacer" />
                <span className="hud-icon">
                  <IconSpark width={16} height={16} />
                </span>
                <span className="hud-icon">
                  <IconSettings width={15} height={15} />
                </span>
                <span className="hud-icon">
                  <IconChevron width={16} height={16} className="chev up" />
                </span>
                <span className="hud-icon">
                  <IconX width={15} height={15} />
                </span>
              </header>
              <div className="hud-scroll">
                <div className="hud-content">
                  <SuggestionCard s={s} sample glance dismissText={t("Done")} onDismiss={() => {}} />
                  {look.transcript && (
                    <div className="hud-transcript">
                      <span className="hud-transcript-toggle">▸</span>
                      <p>
                        <b>{t("Prospect")}</b> {t("Great. And can we run it in our own AWS account?")}
                      </p>
                    </div>
                  )}
                </div>
              </div>
            </div>
            </div>
          </div>
        </>
      )}
    </section>
  );
}
