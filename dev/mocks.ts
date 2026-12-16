// Mocked backend for the UI preview. Imported before the app so the
// window label and IPC are in place when App's modules load.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";

const screen = new URLSearchParams(location.search).get("screen") ?? "project";
// ?lang=fr&theme=dark: set before the app's modules read them.
{
  const q = new URLSearchParams(location.search);
  try {
    localStorage.setItem("apartee.uiLanguage", q.get("lang") ?? "en");
    localStorage.setItem("apartee.theme", q.get("theme") ?? "system");
  } catch {}
}
const now = Date.now();
const day = 86_400_000;

const projects = [
  { id: "acmebank", name: "Acme Bank", has_prospect: true, created_at: now - 20 * day, recording_count: 2, last_recording_at: now - 14 * day },
  { id: "acme", name: "Acme Logistics", has_prospect: false, created_at: now - 5 * day, recording_count: 1, last_recording_at: now - day },
  { id: "nordea", name: "Nordea", has_prospect: false, created_at: now - 2 * day, recording_count: 0, last_recording_at: null },
];
const recordings: any[] = [
  { id: "r2", project_id: "acmebank", title: "Technical deep dive", started_at: now - 14 * day, ended_at: now - 14 * day + 38 * 60_000, mode: "call", language: "en", line_count: 214, suggestion_count: 9, checklist: { total: 6, done: 5, required_missed: 1 } },
  { id: "r0", project_id: "acmebank", title: "Pricing follow-up", started_at: now - 14 * day - 3_600_000, ended_at: now - 14 * day - 3_000_000, mode: "call", language: "fr", line_count: 52, suggestion_count: 3, checklist: { total: 6, done: 6, required_missed: 0 } },
  { id: "r1", project_id: "acmebank", title: "Discovery call", checklist: { total: 0, done: 0, required_missed: 0 }, started_at: now - 20 * day, ended_at: now - 20 * day + 26 * 60_000, mode: "listen", language: "en", line_count: 131, suggestion_count: 0 },
];
const lines = [
  { id: 1, speaker: "me", text: "Thanks for joining. Let me share my screen and walk you through the routing dashboard.", start_ms: 4_000, end_ms: 9_000, latency_ms: 0, partial: false },
  { id: 2, speaker: "client", text: "Sure. Before we start, does it integrate with Salesforce? That's where our cases live.", start_ms: 10_500, end_ms: 15_000, latency_ms: 0, partial: false },
  { id: 3, speaker: "me", text: "Yes, there's a native connector, I'll show it in a minute.", start_ms: 15_800, end_ms: 18_500, latency_ms: 0, partial: false },
  { id: 4, speaker: "client", text: "Great. And we're on Okta for everything, just so you know", start_ms: 20_000, end_ms: 23_000, latency_ms: 0, partial: true },
];
const suggestion = {
  id: 1, question: "Does it integrate with Salesforce?",
  bullets: ["Yes, native Salesforce connector", "Two-way sync of contacts and cases", "Syncs every 5 minutes"],
  source: "Integrations", source_verified: true, not_in_kb: false, done: true, latency_ms: 1400,
};
const checklistItems = [
  { id: "c1", text: "What problem are you trying to solve, and why now?", kind: "question", required: true },
  { id: "c2", text: "Which tools do you use today for this?", kind: "question", required: false },
  { id: "c3", text: "Show the routing dashboard", kind: "step", required: true },
  { id: "c4", text: "Show the Salesforce integration", kind: "step", required: false },
  { id: "c5", text: "Cover security and compliance", kind: "step", required: false },
  { id: "c6", text: "Agree on next steps and a date", kind: "step", required: true },
];
const checklistState = checklistItems.map((it, i) => ({
  ...it,
  done: i < 3,
  by: i === 1 ? "manual" : i < 3 ? "ai" : null,
  at_ms: i < 3 ? 60_000 * (i + 1) : null,
}));
const asked = (project_name: string, project_id: string, recording_title: string, ago: number, question: string) => ({ project_id, project_name, recording_id: "r1", recording_title, at: now - ago * 86_400_000, question });
const questionGroups = [
  { key: "k1", question: "Do you offer secure, hardened, or minimalistic container images?", status: "open", learned: null, asked: [asked("Norvant", "acmebank", "Wed 4 Nov at 12:28", 0, "Do you offer secure, hardened, or minimalistic container images?"), asked("Acme Bank", "acmebank", "Technical deep dive", 2, "Do you offer secure or hardened container images?")] },
  { key: "k2", question: "How does NX handle duplicate findings across many projects and solutions?", status: "open", learned: null, asked: [asked("Norvant", "acmebank", "Wed 4 Nov at 12:28", 0, "How does NX handle duplicate findings across many projects and solutions?")] },
  { key: "k3", question: "Can you scan Bitbucket Server on-prem?", status: "open", learned: null, asked: [asked("Acme Logistics", "acme", "Discovery", 5, "Can you scan Bitbucket Server on-prem?")] },
  { key: "k4", question: "Do you support GitLab self-managed?", status: "answered", learned: { id: "l9", question: "Do you support GitLab self-managed?", answer: "Yes, GitLab 15+ self-managed via a read-only token.", created_at: now, project_id: null, recording_id: null }, asked: [asked("Nordea", "nordea", "Intro", 9, "Do you support GitLab self-managed?")] },
];
const overview = {
  recent: [
    { id: "r1", project_id: "acmebank", project_name: "Acme Bank", title: "Technical deep dive", started_at: now - 3_600_000, ended_at: now - 3_600_000 + 38 * 60_000, mode: "listen", language: "en", line_count: 148, suggestion_count: 16, checklist: { total: 6, done: 6, required_missed: 0 }, open_questions: 2 },
    { id: "r2", project_id: "acme", project_name: "Acme Logistics", title: "Discovery", started_at: now - 2 * 86_400_000, ended_at: now - 2 * 86_400_000 + 31 * 60_000, mode: "call", language: "en", line_count: 90, suggestion_count: 7, checklist: { total: 0, done: 0, required_missed: 0 }, open_questions: 1 },
    { id: "r3", project_id: "nordea", project_name: "Nordea", title: "Intro", started_at: now - 4 * 86_400_000, ended_at: now - 4 * 86_400_000 + 24 * 60_000, mode: "call", language: "fr", line_count: 70, suggestion_count: 4, checklist: { total: 5, done: 4, required_missed: 1 }, open_questions: 0 },
  ],
  week: { recordings: 6, minutes: 214, questions: 41, answered: 34 },
  open_questions: 3,
  top_open: questionGroups.filter((q) => q.status === "open"),
};
const recap = {
  generated_at: now - 60_000, model: "Claude API · claude-haiku-5-5", cost_usd: 0.014,
  summary: "Technical deep dive of NX for Norvant's platform team (Henrik and two engineers). Lena showed Repo Health, secrets and PII scanning, container security and prioritization. They run Azure DevOps and ACR and are comparing against Snyk.",
  needs: ["Repo Health and repo checks on Azure DevOps, not only GitHub", "Container scanning for images in Azure Container Registry", "Fewer duplicate findings across their .NET solutions", "Custom PII patterns for Norwegian personal numbers"],
  next_steps: ["Send the Azure DevOps support details (Lena, this week)", "Set up a POC on two repos and ACR (Norvant, after their sprint)"],
  risks: ["Snyk already in place for SCA", "No hardened base images: they asked twice"],
  follow_ups: ["Confirm Repo Health coverage for Azure Repos", "Show deduplication on a .NET solution"],
  email_subject: "Following up on today's NX deep dive",
  email: "Hi Henrik,\n\nThanks for the time today with your team.\n\nTo recap: you're on Azure DevOps and ACR, and the main goals are fewer duplicate findings and repo hygiene checks across your projects.\n\nOn your questions:\n- Azure Container Registry is supported for container scanning.\n- Custom secret and PII patterns can be defined in the UI, including Norwegian personal numbers.\n- NX deduplicates findings across sources and shows one issue with every location.\n- Repo Health on Azure Repos: I'll confirm the exact coverage and come back to you this week.\n\nNext step: a POC on two repositories and your ACR. Does the week after your sprint work?\n\nBest,\n[Your name]",
};
const listenLines = [
  { id: 11, speaker: "client", voice: 1, text: "So this is Repo Health: every repo with its branch protection and secret scanning status.", start_ms: 2_000, end_ms: 8_000, latency_ms: 0, partial: false },
  { id: 12, speaker: "client", voice: 2, text: "Nice. We're using Azure DevOps, do you support that as well as GitHub?", start_ms: 9_000, end_ms: 13_000, latency_ms: 0, partial: false },
  { id: 13, speaker: "client", voice: 3, text: "And can we export this per business unit?", start_ms: 14_000, end_ms: 17_000, latency_ms: 0, partial: false },
  { id: 14, speaker: "client", voice: 5, text: "Good questions, Dan can take the Azure one.", start_ms: 18_000, end_ms: 20_500, latency_ms: 0, partial: false },
];
const listenMode = screen === "live-listen" || screen === "recording-speakers" || screen === "recording-unanswered" || screen === "recording-merged";
const speakerNames = { 1: { name: "Marc", side: "team" }, 2: { name: "Henrik Dahl", side: "client", from_intro: true }, 5: { name: "Marc", side: "team", same_as: 1 } };
const live = screen === "live" || screen === "live-listen";
const kf = (id: string, file_name: string, est_tokens: number, sections: number, source: string | null = null) => ({ id, added_at: now, source, file_name, size_bytes: est_tokens * 3, est_tokens, sections, headings: [], too_large: false });
const knowledgeFiles = [
  ...["get-started", "nx-code", "nx-integrations", "nx-policies", "nx-cloud"].map((n, i) => kf(`d${i}`, `northwind-${n}.md`, 120_000, 300, "https://docs.northwind.dev")),
  kf("k2", "battlecards.md", 21_000, 48),
  kf("k3", "support-matrix.md", 6_400, 30),
];
const docSources = [{ url: "https://docs.northwind.dev", title: "Northwind docs", imported_at: now - 2 * 86_400_000, pages: 343, skipped_api_pages: 1161, files: 15 }];
const learned = [
  { id: "l1", question: "Do you offer hardened or minimal container images?", answer: "No. We scan the images you already use (ACR, ECR, Docker Hub) and flag vulnerable base images with a fix.", created_at: now, project_id: "acmebank", recording_id: "r1" },
  { id: "l2", question: "How do you deduplicate findings across many projects?", answer: "One issue per root cause: the same vulnerable package across 100 projects in a solution shows as one issue with every location listed.", created_at: now, project_id: "acmebank", recording_id: "r1" },
];
const unansweredSuggestion = { ...{ id: 90, bullets: [], source: null, source_verified: false, done: true, latency_ms: 900, on_demand: false, check: null }, question: "Do you offer secure or hardened container images?", not_in_kb: true };
const status = {
  models_installed: screen !== "setup", missing_bytes: screen === "setup" ? 783_288_251 : 0, downloading: false,
  asr_ready: true, listening: live || screen === "copilot", copilot_active: live || screen === "copilot",
  paused: false, mic_on: screen === "live", separating_speakers: listenMode,
  recording: live ? { ...recordings[0], id: "r3", title: "Demo", mode: listenMode ? "listen" : "call", started_at: now - 23_000, ended_at: null, line_count: 0, suggestion_count: 0 } : null,
};

try {
  localStorage.setItem("apartee.project", screen === "home" ? "" : screen === "project-empty" ? "nordea" : "acmebank");
  if (screen === "recording-checklist") localStorage.setItem("apartee.project", "acmebank");
  if (screen === "home") localStorage.removeItem("apartee.project");
  localStorage.setItem("apartee.checklist.acmebank", screen === "project-checklist" || screen === "project-templates" ? "on" : "off");
} catch {}

/** Settings → Answers, remembered while the preview is open. */
let answerStyle: any = { length: "short", tone: "plain", note: "", view: "spoken", voice: "", voice_learned: false };
// Settings screens are the Settings window (⌘,).
mockWindows(screen.startsWith("callcard") ? "callcard" : screen === "copilot" ? "copilot" : screen === "settings" || screen.startsWith("settings-") ? "settings" : "main");
mockIPC(
  (cmd, args: any) => {
    switch (cmd) {
      case "get_status": return status;
      // The Settings rows that load on their own.
      case "answer_style": return answerStyle;
      case "nudge_settings": return { rules: { talk_ratio: { on: true, threshold: 70 }, monologue: { on: true, threshold: 2 }, required_open: { on: false, threshold: 10 }, dont_know: { on: true, threshold: 0 }, next_step: { on: true, threshold: 5 } }, team: null, locked: false, personal: true };
      case "call_prefs": return { when: "ask", which: "external", calendar: "granted", calendars: [{ id: "w", title: "Work", account: "iCloud" }], chosen: null, google: { available: true, email: null, needs_reconnect: false, blocked: false, synced_at: null, error: null }, auto_prospects: true,
        ignored_apps: ["Slack"], ignored_meetings: [{ id: "weekly", title: "Weekly sales sync" }], always_start: [["acmebank", "Acme Bank"]] };
      // Two calls on the calendar, for "Next call" and the sidebar.
      case "upcoming_calls": {
        const tomorrow = new Date(); tomorrow.setDate(tomorrow.getDate() + 1); tomorrow.setHours(10, 0, 0, 0);
        const later = new Date(Date.now() + 3 * 3600_000);
        const ev = (id: string, title: string, at: Date) => ({ id, title, start_ms: at.getTime(), end_ms: at.getTime() + 1800_000, calendar_id: "w", attendees: [{ name: "Sara", email: "sara@example.com", me: false }], link: null, link_kind: "zoom" });
        return [
          { event: ev("e1", "Acme Logistics · Pricing", later), project_id: "acme", project_name: "Acme Logistics", google: false },
          { event: ev("e2", "Acme Bank · POC kick-off", tomorrow), project_id: "acmebank", project_name: "Acme Bank", google: false },
        ];
      }
      case "mastery_view": return { auto: false, quiet: [], proposals: [] };
      case "set_answer_style": return (answerStyle = args.value);
      // "Learn from my calls" with only one call recorded so far.
      case "learn_voice": throw "not_enough_calls:1:3";
      case "claude_status": return { installed: true, connected: false, claude_code_command: "claude mcp add apartee -- /Applications/Apartee.app/Contents/MacOS/apartee --mcp", blocked: false };
      case "list_projects": return projects;
      case "list_recordings": return args.projectId === "acmebank" ? recordings : [];
      case "get_recording":
        return listenMode
          ? { meta: { ...recordings[0], mode: "listen" }, lines: listenLines, suggestions: [unansweredSuggestion, suggestion], checklist: checklistState, speakers: speakerNames, recap, bookmarks: [] }
          : { meta: recordings[0], lines: lines.map((l) => ({ ...l, partial: false })), suggestions: [suggestion], checklist: checklistState, speakers: {}, recap: null, bookmarks: screen === "recording-bookmarks" ? [{ id: 1, at_ms: lines[2]?.start_ms ?? 9000, note: "Pricing objection" }, { id: 2, at_ms: lines[4]?.start_ms ?? 20000, note: "" }] : [] };
      case "get_overview": return overview;
      case "list_questions": return questionGroups;
      // The call card (card 6.6): a calendar meeting about to start, with its attendee brief.
      // No calendar connected: a call in Zoom, nothing known about it.
      case "call_card": if (screen === "callcard-nocal") return { key: "detected:1", source: "detected", app: "Zoom", event: null, project_id: null, suggested_name: null, do_not_record: false, brief: null, error: null, folded: false, asks_internal: false };
        return screen.startsWith("callcard") ? {
        key: "e2@1", source: screen === "callcard-detected" ? "detected" : "calendar", app: "Zoom",
        event: { id: "e2", title: "Acme Bank · POC kick-off", start_ms: Date.now() + 60_000, end_ms: Date.now() + 1860_000, calendar_id: "w", attendees: [], link: "https://zoom.us/j/1", link_kind: "zoom" },
        project_id: screen === "callcard-new" ? null : "acmebank", suggested_name: screen === "callcard-new" ? "Contoso" : null, do_not_record: false,
        brief: { company: "Acme Bank", new_count: 1, people: [
          { name: "Henrik", email: "henrik@acmebank.com", role: "Platform lead", known: true, asked: ["Azure DevOps support?"] },
          { name: "Sara", email: "sara@acmebank.com", role: "AppSec", known: true, asked: [] },
          { name: "Tom Reyes", email: "tom@acmebank.com", role: null, known: false, asked: [] } ] },
        error: null, folded: false, asks_internal: true } : null;
      case "call_card_fold": case "call_card_never": case "call_card_always": case "call_card_dismiss": case "call_card_start": return null;
      case "fit_popup": return null;
      // Questions → All: the unanswered ones, plus questions the copilot answered from the knowledge.
      case "all_questions": return [
        { key: "salesforce", question: "Does it integrate with Salesforce?", status: "open", learned: null, answered: 2, answer: "Yes. A native Salesforce connector syncs contacts and cases both ways, every 5 minutes.", source: "Integrations",
          asked: [{ project_id: "acmebank", project_name: "Acme Bank", recording_id: "r1", recording_title: "Technical deep dive", at: Date.now() - 3600_000, question: "Does it integrate with Salesforce?" },
                  { project_id: "acme", project_name: "Acme Logistics", recording_id: "r3", recording_title: "Discovery", at: Date.now() - 2 * 86400_000, question: "Do you have a Salesforce integration?" }] },
        ...questionGroups,
      ];
      case "search_calls": return [
        { project_id: "acmebank", project_name: "Acme Bank", recording_id: "r1", recording_title: "Technical deep dive", started_at: now - 86_400_000, kind: "transcript", at_ms: 33_000, text: "We're using Azure DevOps, do you support that as well as GitHub?" },
        { project_id: "acme", project_name: "Acme Logistics", recording_id: "r2", recording_title: "Discovery", started_at: now - 3 * 86_400_000, kind: "suggestion", at_ms: 0, text: "Does Repo Health work for Azure Repos?" },
      ];
      case "set_question_dismissed": return null;
      case "add_knowledge_document": return { id: "k9", added_at: now, source: null, file_name: String(args.fileName), size_bytes: 9000, est_tokens: 3000, sections: 12, headings: [], too_large: false };
      case "semantic_status": return { installed: true, enabled: true, loaded: true, indexing: false, size_bytes: 134_178_443 };
      case "draft_answer": return { site: "https://docs.northwind.dev", answer: "**No.** NX provides a container image scanner, not hardened or minimal base images. You can scan your own images for vulnerabilities and misconfigurations in CI/CD and with container security policies.", sources: [["Container Security Policies", "https://docs.northwind.dev/nx-policies/container-security-policies"], ["Docker Image Scanning in CI/CD Pipelines", "https://docs.northwind.dev/nx-code/scanning"]] };
      case "list_learned": return screen === "settings" ? learned : [];
      case "live_speakers": return listenMode ? speakerNames : {};
      case "attendee_suggestions": return ["Henrik, Platform lead", "Jane Doe, CTO"];
      case "set_speaker": return speakerNames;
      case "speaker_model_status": return { installed: screen === "settings", enabled: true, loaded: true, size_bytes: 429_421_104 };
      case "team_voices": return [{ name: "Marc Dupont", updated_at: Date.now() - 86_400_000 }, { name: "Léa Martin", updated_at: Date.now() }];
      case "check_speaker_name": return { kind: "voice", other_voice: 3 };
      case "get_checklist": return screen === "project-empty" || screen === "project-templates" ? [] : checklistItems;
      case "live_checklist": return checklistState;
      case "get_settings": {
        const ai = { kind: "local", local_url: "http://localhost:11434/v1", local_model: "llama3.1:8b", anthropic_model: "claude-haiku-5-5", compatible_url: "https://api.openai.com/v1", compatible_model: "" };
        const knowledge = screen === "home" ? { files: [], sources: [], learned: 0, est_tokens: 0 } : { files: knowledgeFiles, sources: docSources, learned: 2, est_tokens: 627_400 };
        return { ai, has_anthropic_key: false, has_compatible_key: false, has_api_key: true, provider_label: "On this Mac · llama3.1:8b", knowledge, app_version: "0.2.0" };
      }
      case "get_project": {
        const p = projects.find((x) => x.id === args.id) ?? projects[0];
        return {
          project: { id: p.id, name: p.name, created_at: p.created_at },
          prospect: p.has_prospect && screen !== "project-empty"
            ? { file_name: "acme-bank.md", size_bytes: 1800, est_tokens: 600, sections: 7, headings: ["Acme Bank", "Attendees", "Current tools", "Pain points", "Goals", "Deal stage", "Watch-outs"], too_large: false }
            : null,
          calls_without_recap: screen === "project-profile" ? 0 : 1,
          profile: screen === "project-profile" ? {
            updated_at: now - 3_600_000, calls: 3, cost_usd: 0.004,
            overview: "Acme Bank's AppSec platform team is evaluating NX to replace a mix of Snyk and in-house scripts. Two demos done; a POC on two business units is agreed for December.",
            stakeholders: ["Jane Doe, CTO: wants one risk view for the board", "Marc Dupont, Head of AppSec: fewer duplicate findings", "Priya, platform lead: Azure DevOps and ACR coverage"],
            tools: ["Azure DevOps and GitHub Enterprise", "Azure Container Registry", "Snyk for SCA", "Jira"],
            pains: ["Thousands of duplicate findings across .NET solutions", "No link between code issues and what runs in production"],
            needs: ["Repo Health on Azure Repos", "Custom PII patterns", "SSO with Entra ID"],
            decision: ["Security review by end of November", "Budget approved for 2027, decision in January"],
            competitors: ["Snyk (incumbent)", "Wiz (cloud team)"],
            risks: ["No hardened base images", "Snyk contract renews in March"],
            next_steps: ["POC on two business units (BofA, week of 7 Dec)", "Security questionnaire back by Friday (us)"],
            follow_ups: ["Confirm Repo Health coverage for Azure Repos", "Send SOC 2 report"],
            history: [
              { at: now - 30 * 86_400_000, recording_id: "r2", summary: "Discovery with Marc: pains and current tools." },
              { at: now - 14 * 86_400_000, recording_id: "r1", summary: "Technical deep dive with the platform team." },
              { at: now - 86_400_000, recording_id: "r3", summary: "Demo to Jane; POC agreed." },
            ],
          } : null,
        };
      }
      case "list_ai_models": return ["llama3.1:8b", "qwen3:8b"];
      case "list_followups": {
        const day = 86_400_000, now = Date.now();
        const f = (key: string, kind: string, text: string, ago: number, done = false, p = "Acme Bank") => ({ key, kind, text, project_id: "acmebank", project_name: p, recording_id: "r1", recording_title: "Discovery call", call_at: now - ago * day, done_at: done ? now : null, overdue: !done && ago > 7 });
        return [f("a", "owed", "Confirm Repo Health coverage for Azure Repos", 9), f("b", "owed", "Send the SOC 2 Type II report", 2), f("c", "next_step", "POC on two repositories and ACR, week after their sprint", 2), f("d", "next_step", "Intro call with their CISO", 12, false, "Acme Logistics"), f("e", "owed", "Share pricing for 200 developers", 3, true)];
      }
      case "get_trends": return { days: 90, calls: 12, by_meaning: true,
        questions: [
          { label: "Does NX support Azure DevOps alongside GitHub?", variants: ["Do you use GitHub as well as Azure DevOps?", "Do you support Azure DevOps alongside GitHub for scanning?"], calls: 5, prospects: ["Acme Bank", "Acme Logistics"], last_at: Date.now() - 86_400_000, answered: 4, times: 6, project_id: "acmebank", recording_id: "r1" },
          { label: "Do you offer hardened container images?", variants: ["Do you offer secure, hardened, or minimal container images?"], calls: 3, prospects: ["Acme Bank"], last_at: Date.now() - 3 * 86_400_000, answered: 0, times: 3, project_id: "acmebank", recording_id: "r1" },
          { label: "Is there a limitation for Azure Repos source control?", variants: [], calls: 2, prospects: ["Nordea"], last_at: Date.now() - 9 * 86_400_000, answered: 1, times: 2, project_id: "acmebank", recording_id: "r1" },
        ],
        concerns: [{ label: "No hardened or minimal container image offering", variants: ["Hardened images not available"], calls: 3, prospects: ["Acme Bank", "Nordea"], last_at: Date.now() - 86_400_000, answered: 0, times: 3, project_id: "acmebank", recording_id: "r1" }],
        competitors: [{ label: "Snyk", variants: [], calls: 4, prospects: ["Acme Bank", "Acme Logistics"], last_at: Date.now(), answered: 0, times: 4, project_id: "acmebank", recording_id: "r1" }, { label: "Wiz", variants: [], calls: 1, prospects: ["Nordea"], last_at: Date.now(), answered: 0, times: 1, project_id: "acmebank", recording_id: "r1" }],
      };
      case "prepare_call": return { project_name: "Acme Bank", calls: 3, last_call: { recording_id: "r1", title: "Discovery call", at: Date.now() - 2 * 86_400_000 },
        overview: "Platform team on Azure DevOps and ACR, evaluating NX to cut duplicate findings and check repo hygiene. POC agreed in principle.",
        stakeholders: ["Henrik, platform lead: wants Azure DevOps coverage", "Sara, AppSec: cares about deduplication"], pains: ["Thousands of duplicate findings across scanners"], needs: ["Azure Repos posture checks", "Custom secret patterns"], decision: ["Decision after POC, budget in Q1"], risks: ["Repo Health coverage on Azure Repos unconfirmed"],
        owed: [{ key: "a", kind: "owed", text: "Confirm Repo Health coverage for Azure Repos", project_id: "acmebank", project_name: "Acme Bank", recording_id: "r1", recording_title: "Discovery call", call_at: 0, done_at: null, overdue: true }],
        next_steps: [{ key: "c", kind: "next_step", text: "POC on two repositories and ACR", project_id: "acmebank", project_name: "Acme Bank", recording_id: "r1", recording_title: "Discovery call", call_at: 0, done_at: null, overdue: false }],
        open_questions: ["Do you offer hardened container images?"], checklist_left: ["Budget owner identified"], competitors: ["Snyk"],
        battlecards: [{ title: "Snyk", body: "- Where they are strong: developer-first SCA.\n- Where we win: one view from code to cloud.", file: "battlecards.md", matched: "", at_ms: 0 }] };
      case "get_shortcut":
        return args.which === "copilot"
          ? { accelerator: "Control+Shift+KeyC", label: "⌃⇧C", default_accelerator: "Control+Shift+KeyC" }
          : { accelerator: "Control+Shift+KeyB", label: "⌃⇧B", default_accelerator: "Control+Shift+KeyB" };
      case "get_help_shortcut": return { accelerator: "Super+Alt+KeyH", label: "⌘⌥H", default_accelerator: "Control+Shift+Space" };
      case "list_microphones": return ["MacBook Pro Microphone", "AirPods Pro"];
      case "plugin:app|version": return "0.1.0";
      case "set_ui_language": return null;
      case "update_status": case "check_for_update": return { state: "up_to_date" };
      default: return null;
    }
  },
  { shouldMockEvents: true },
);

if (screen === "recording" || screen === "recording-checklist" || screen === "recording-speakers" || screen === "recording-unanswered" || screen === "recording-bookmarks") {
  setTimeout(() => document.querySelector<HTMLButtonElement>(".col-row, .row.clickable")?.click(), 300);
}
if (screen === "recording-bookmarks") {
  setTimeout(() => document.querySelectorAll<HTMLButtonElement>(".segmented button")[1]?.click(), 700);
}
if (screen === "trends") {
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".nav-item")].find((b) => b.textContent?.includes("Questions"))?.click(), 300);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".segmented button")].find((b) => b.textContent?.includes("Trends"))?.click(), 800);
}
if (screen === "prep") {
  setTimeout(() => [...document.querySelectorAll<HTMLElement>(".sidebar button, .sidebar a")].find((b) => b.textContent?.includes("Acme Bank"))?.click(), 300);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".btn")].find((b) => b.textContent?.includes("Prepare next call"))?.click(), 900);
}
if (screen === "recording-unanswered") {
  setTimeout(() => document.querySelector<HTMLButtonElement>(".banner .btn")?.click(), 700);
}
if (screen === "recording-checklist") {
  setTimeout(() => document.querySelectorAll<HTMLButtonElement>(".segmented button")[2]?.click(), 700);
}
if (live || screen === "copilot") {
  setTimeout(() => {
    (listenMode ? listenLines : lines).forEach((l) => emit("transcript", l));
    if (listenMode) emit("battlecard", { title: "Snyk", matched: "snyk", file: "battlecards.md", at_ms: 9000, body: "- Where they are strong: developer-first SCA, big vulnerability database.\n- Where we win: one view from code to cloud, with pipeline and runtime context.\n- Trap to avoid: don't claim we replace their SCA on day one.\n- Question to ask: how do you decide which of their findings to fix first?" });
    emit("suggestion", suggestion);
    emit("copilot-cost", { calls: 6, input_tokens: 21_400, cache_read_tokens: 18_000, cache_write_tokens: 3_100, output_tokens: 640, usd: 0.004, calls_without_usage: 0 });
  }, 300);
}

// ?screen=nav-Questions opens that sidebar page; ?screen=search types a query on Home.
if (screen.startsWith("nav-")) {
  const label = screen.slice(4);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".nav-item")].find((b) => b.textContent?.includes(label))?.click(), 300);
}
if (screen === "questions-draft") {
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".nav-item")].find((b) => b.textContent?.includes("Questions"))?.click(), 300);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".btn")].find((b) => b.textContent?.includes("Draft from docs"))?.click(), 900);
}
if (screen === "search") {
  setTimeout(() => {
    const input = document.querySelector<HTMLInputElement>(".search-field.big input");
    if (!input) return;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    set.call(input, "azure");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }, 300);
}
if (screen === "project-brief") {
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".nav-item.project")].find((b) => b.textContent?.includes("Acme Bank"))?.click(), 300);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".page-head .btn")].find((b) => b.textContent?.includes("brief"))?.click(), 900);
}
if (screen === "project-templates" || screen === "project-profile" || screen === "project" || screen === "project-checklist" || screen === "project-empty") {
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".nav-item.project")].find((b) => b.textContent?.includes("Acme Bank"))?.click(), 300);
}
if (screen === "sidebar-new") {
  setTimeout(() => document.querySelector<HTMLButtonElement>(".nav-item.add")?.click(), 300);
}
if (screen === "home-new") {
  setTimeout(() => {
    const sel = document.querySelector<HTMLSelectElement>(".quick-controls select");
    if (!sel) return;
    const set = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!;
    set.call(sel, "__new");
    sel.dispatchEvent(new Event("change", { bubbles: true }));
  }, 400);
}
if (screen === "recording-merged") {
  setTimeout(() => document.querySelector<HTMLButtonElement>(".col-row, .row.clickable")?.click(), 300);
  setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".segmented button")].find((b) => b.textContent?.startsWith("Transcript"))?.click(), 800);
}
