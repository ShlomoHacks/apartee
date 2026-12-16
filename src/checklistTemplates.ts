// Ready-made checklists: a demo, a discovery call, and the sales methods
// teams already use (MEDDICC, BANT, SPICED). Items are phrased so the copilot
// can tell from the conversation when each one has been covered.
import type { ChecklistItem, ItemKind } from "./api";
import { t } from "./i18n";

export type TemplateId = "demo" | "discovery" | "meddicc" | "bant" | "spiced" | "negotiation";

type Raw = [text: string, kind: ItemKind, required: boolean];

const RAW: Record<TemplateId, Raw[]> = {
  demo: [
    ["What problem are you trying to solve, and why now?", "question", true],
    ["Which tools do you use today for this?", "question", false],
    ["Who else is involved in the decision?", "question", true],
    ["Show the main workflow end to end", "step", true],
    ["Show the integration with their main tool", "step", false],
    ["Cover security and compliance", "step", false],
    ["Present pricing", "step", false],
    ["Agree on next steps and a date", "step", true],
  ],
  discovery: [
    ["What made you take this call now?", "question", true],
    ["How do you handle this today, and what doesn't work?", "question", true],
    ["What does it cost you (time, money, risk) when it goes wrong?", "question", true],
    ["Which tools are in place, and who owns them?", "question", false],
    ["What would a good result look like in 6 months?", "question", true],
    ["Who decides, and who else needs to agree?", "question", true],
    ["Is there a budget or a buying timeline?", "question", false],
    ["Agree on the next meeting (demo or deep dive)", "step", true],
  ],
  meddicc: [
    ["Metrics: the measurable gain they expect (time, cost, risk)", "question", true],
    ["Economic buyer: who signs and owns the budget", "question", true],
    ["Decision criteria: what they will judge solutions on", "question", true],
    ["Decision process: the steps, people and dates until signature", "question", true],
    ["Identify pain: the problem and its business impact", "question", true],
    ["Champion: who inside will push for us", "question", true],
    ["Competition: who else they are looking at, including doing nothing", "question", false],
  ],
  bant: [
    ["Budget: is money set aside, and how much", "question", true],
    ["Authority: who makes the decision", "question", true],
    ["Need: the problem they want solved", "question", true],
    ["Timeline: when they want it in place", "question", true],
  ],
  // Starter pack (build plan, card 10.4).
  negotiation: [
    ["Who signs, and who else must agree before signature?", "question", true],
    ["Recap the value they agreed before talking price", "step", true],
    ["What would make this a yes this month?", "question", true],
    ["Agree the scope: seats, teams, start date", "step", true],
    ["Trade, don't give: anything off the price gets something back", "step", false],
    ["Which legal, security or procurement steps are left?", "question", true],
    ["Agree the signature date and who sends the contract", "step", true],
  ],
  spiced: [
    ["Situation: their context, team and current tools", "question", true],
    ["Pain: what isn't working today", "question", true],
    ["Impact: what solving it is worth to them", "question", true],
    ["Critical event: the date or event that forces a decision", "question", true],
    ["Decision: who decides and how", "question", true],
  ],
};

export function templateOptions(): { value: TemplateId; label: string }[] {
  return [
    { value: "demo", label: t("Demo") },
    { value: "discovery", label: t("Discovery call") },
    { value: "meddicc", label: "MEDDICC" },
    { value: "bant", label: "BANT" },
    { value: "spiced", label: "SPICED" },
    { value: "negotiation", label: t("Negotiation") },
  ];
}

/** The template's items, in the interface language, with fresh ids. */
export function templateItems(id: TemplateId, newId: () => string): ChecklistItem[] {
  return RAW[id].map(([text, kind, required]) => ({ id: newId(), text: t(text), kind, required }));
}
