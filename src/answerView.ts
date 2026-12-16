import { useEffect, useState } from "react";
import { api, type AnswerStyle } from "./api";

/**
 * How answer cards show (Settings → Answers → Answer style): "spoken", the sentence
 * to say first with the facts folded away, or "bullets", the earlier card. Read
 * from the Mac at each card (a small local file), so the copilot window follows a
 * change made in the main window; the last value is kept so a card never flickers.
 */
let last: AnswerStyle["view"] = "spoken";
const SAME_WINDOW = "apartee-answer-view";

export function useAnswerView(): AnswerStyle["view"] {
  const [view, setView] = useState(last);
  useEffect(() => {
    let live = true;
    api
      .answerStyle()
      .then((s) => {
        last = s.view === "bullets" ? "bullets" : "spoken";
        if (live) setView(last);
      })
      .catch(() => {});
    const on = (e: Event) => setView((e as CustomEvent<AnswerStyle["view"]>).detail);
    window.addEventListener(SAME_WINDOW, on);
    return () => {
      live = false;
      window.removeEventListener(SAME_WINDOW, on);
    };
  }, []);
  return view;
}

/** After saving the style: cards already shown in this window follow at once. */
export function announceAnswerView(view: AnswerStyle["view"]) {
  last = view;
  window.dispatchEvent(new CustomEvent(SAME_WINDOW, { detail: view }));
}

const STYLE_EVENT = "apartee-answer-style";

/** After saving the answer style: this window's preview and cards follow at once. */
export function announceAnswerStyle(style: AnswerStyle) {
  announceAnswerView(style.view);
  window.dispatchEvent(new CustomEvent(STYLE_EVENT, { detail: style }));
}

/** The answer style (length, tone, view), kept current while Settings changes it. */
export function useAnswerStyle(): AnswerStyle | null {
  const [style, setStyle] = useState<AnswerStyle | null>(null);
  useEffect(() => {
    let live = true;
    api
      .answerStyle()
      .then((s) => live && setStyle(s))
      .catch(() => {});
    const on = (e: Event) => setStyle((e as CustomEvent<AnswerStyle>).detail);
    window.addEventListener(STYLE_EVENT, on);
    return () => {
      live = false;
      window.removeEventListener(STYLE_EVENT, on);
    };
  }, []);
  return style;
}
