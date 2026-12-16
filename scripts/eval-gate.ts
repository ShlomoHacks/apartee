// The release gate on the copilot's evals (see the header of src-tauri/src/copilot/eval.rs).
//
//   bun scripts/eval-gate.ts          both sets
//
// Two sets are checked, each against its own earlier results: the public set (a small invented
// knowledge, sent whole) and Apartee's own knowledge (src-tauri/evals/apartee: large enough to
// be searched in sections, as a customer's is).
//
// The same instructions give a few points more or less from one run to the next (the model
// isn't steady), so one run is never compared with one run. For each set:
//   - "now" is every result of the current instructions (results-*.json whose prompt_version
//     is the one in src/copilot/prompt.rs), three runs advised;
//   - "before" is every result of the instructions before those (the version whose newest
//     run is the most recent).
// The gate fails when:
//   - the median pass rate now is more than 2 points below the median before, or
//   - a case expecting none or not_in_kb that passed in most runs before fails in most runs
//     now (or didn't run), or
//   - (a searched set) the median share of cases where a section holding the answer was sent
//     is more than 2 points below the median before.
// New instructions must carry a new PROMPT_VERSION: results are told apart by it.
// Exit codes: 0 pass, 1 fail, 2 nothing to check.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join, resolve } from "node:path";

export const MAX_DROP_POINTS = 2;
const SAFETY = new Set(["none", "not_in_kb"]);

export type CaseResult = { name: string; expect: string; pass: boolean; sent?: boolean | null };
export type Results = { file: string; prompt_version?: string; model?: string; run_at?: number; mtime?: number; cases: CaseResult[] };
export type Verdict = { ok: boolean; rate: number; sent?: number; beforeRate?: number; beforeSent?: number; before: Results[]; problems: string[] };

export function passRate(r: Results): number {
  const judged = r.cases.filter((c) => c.expect !== "label");
  return judged.length ? (100 * judged.filter((c) => c.pass).length) / judged.length : 0;
}

/** Share of the cases naming their sources where one was sent with the request (undefined: none name any). */
export function sentRate(r: Results): number | undefined {
  const searched = r.cases.filter((c) => typeof c.sent === "boolean");
  return searched.length ? (100 * searched.filter((c) => c.sent).length) / searched.length : undefined;
}

export function median(values: number[]): number | undefined {
  if (!values.length) return undefined;
  const v = [...values].sort((a, b) => a - b);
  const mid = v.length >> 1;
  return v.length % 2 ? v[mid] : (v[mid - 1] + v[mid]) / 2;
}

const when = (r: Results) => r.run_at ?? r.mtime ?? 0;

/** The runs of the instructions before the current ones: the other version whose newest run is the most recent. */
export function runsBefore(all: Results[], version: string): Results[] {
  const others = all.filter((r) => r.prompt_version !== version);
  const newest = [...others].sort((a, b) => when(b) - when(a) || b.file.localeCompare(a.file))[0];
  return newest ? others.filter((r) => r.prompt_version === newest.prompt_version) : [];
}

/** The runs of a version of the instructions. */
export function runsOf(all: Results[], version: string): Results[] {
  return all.filter((r) => r.prompt_version === version);
}

/** Whether a case passed in most of these runs (a tie counts as passed; undefined: it never ran). */
function mostlyPasses(runs: Results[], name: string, expect: string): boolean | undefined {
  const seen = runs.map((r) => r.cases.find((c) => c.name === name && c.expect === expect)).filter((c): c is CaseResult => !!c);
  return seen.length ? seen.filter((c) => c.pass).length * 2 >= seen.length : undefined;
}

export function judge(now: Results[], before: Results[]): Verdict {
  const rate = median(now.map(passRate)) ?? 0;
  const sent = median(now.map(sentRate).filter((s): s is number => s !== undefined));
  if (!before.length) return { ok: true, rate, sent, before, problems: [] };
  const beforeRate = median(before.map(passRate))!;
  const beforeSent = median(before.map(sentRate).filter((s): s is number => s !== undefined));
  const problems: string[] = [];
  if (rate < beforeRate - MAX_DROP_POINTS - 1e-9) {
    problems.push(`pass rate ${rate.toFixed(1)}% is ${(beforeRate - rate).toFixed(1)} points below ${beforeRate.toFixed(1)}% before (allowed: ${MAX_DROP_POINTS})`);
  }
  if (sent !== undefined && beforeSent !== undefined && sent < beforeSent - MAX_DROP_POINTS - 1e-9) {
    problems.push(`the right section was sent in ${sent.toFixed(1)}% of cases, ${(beforeSent - sent).toFixed(1)} points below ${beforeSent.toFixed(1)}% before (allowed: ${MAX_DROP_POINTS})`);
  }
  const safety = new Map<string, string>();
  for (const r of before) for (const c of r.cases) if (SAFETY.has(c.expect)) safety.set(c.name, c.expect);
  for (const [name, expect] of safety) {
    if (!mostlyPasses(before, name, expect)) continue;
    const here = mostlyPasses(now, name, expect);
    if (here === undefined) {
      // The case now expects something else: it was relabelled, not dropped.
      if (!now.some((r) => r.cases.some((c) => c.name === name))) problems.push(`"${name}" (${expect}) passed before and didn't run`);
    } else if (!here) problems.push(`"${name}" (${expect}) passed before and fails now`);
  }
  return { ok: problems.length === 0, rate, sent, beforeRate, beforeSent, before, problems };
}

export function report(set: string, now: Results[], v: Verdict): string {
  const version = now[0]?.prompt_version ?? "?";
  const lines = [`Eval gate, ${set} (${version}): ${now.map((r) => `${r.cases.filter((c) => c.pass).length}/${r.cases.length}`).join(", ")} = ${v.rate.toFixed(1)}% (median of ${now.length})`];
  if (v.sent !== undefined) lines.push(`  right section sent: ${v.sent.toFixed(1)}%`);
  if (v.before.length) {
    lines.push(`  before (${v.before[0].prompt_version ?? "?"}, ${v.before.length} runs): ${v.beforeRate!.toFixed(1)}%${v.beforeSent !== undefined ? `, right section sent ${v.beforeSent.toFixed(1)}%` : ""}`);
  } else lines.push("  no earlier result to compare with");
  if (now.length < 3) lines.push(`  note: ${now.length} run${now.length === 1 ? "" : "s"} only; three are advised, the model isn't steady`);
  const failing = new Map<string, number>();
  for (const r of now) for (const c of r.cases) if (!c.pass && c.expect !== "label") failing.set(`${c.name} (${c.expect})`, (failing.get(`${c.name} (${c.expect})`) ?? 0) + 1);
  if (failing.size) lines.push(`  failing: ${[...failing].map(([n, k]) => (now.length > 1 ? `${n} ×${k}` : n)).join("; ")}`);
  for (const p of v.problems) lines.push(`  ✗ ${p}`);
  lines.push(v.ok ? "PASS" : "FAIL");
  return lines.join("\n");
}

function load(file: string): Results | undefined {
  try {
    const j = JSON.parse(readFileSync(file, "utf8"));
    if (!Array.isArray(j.cases) || !j.cases.every((c: CaseResult) => typeof c.pass === "boolean")) return undefined;
    return { file: resolve(file), prompt_version: j.prompt_version, model: j.model, run_at: j.run_at, mtime: statSync(file).mtimeMs, cases: j.cases };
  } catch {
    return undefined;
  }
}

/** Every result file of a set (cases.json and others without outcomes are left out). */
export function resultsIn(dir: string): Results[] {
  return readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .map((f) => load(join(dir, f)))
    .filter((r): r is Results => !!r);
}

export function currentPromptVersion(promptRs: string): string | undefined {
  return promptRs.match(/pub const PROMPT_VERSION: &str = "([^"]+)"/)?.[1];
}

/** The sets the gate checks: folder under src-tauri/evals, and how to run it. */
const SETS = [
  { dir: "public", extra: "" },
  { dir: "apartee", extra: ' APARTEE_EMBED_MODEL="$HOME/Library/Application Support/com.apartee.app/models"' },
];

if (import.meta.main) {
  const root = join(import.meta.dir, "..");
  const version = currentPromptVersion(readFileSync(join(root, "src-tauri/src/copilot/prompt.rs"), "utf8"));
  let code = 0;
  for (const set of SETS) {
    const all = resultsIn(join(root, "src-tauri/evals", set.dir));
    // Only files named results-*.json count as runs of the current instructions.
    const now = version ? runsOf(all, version).filter((r) => /^results-.*\.json$/.test(basename(r.file))) : [];
    if (!now.length) {
      console.error(
        `Eval gate: no src-tauri/evals/${set.dir}/results-*.json for the current instructions (${version ?? "unknown"}). Run that eval first (three times is advised):\n` +
          `  cd src-tauri && APARTEE_EVAL_DOCS=evals/${set.dir}/knowledge APARTEE_EVAL_CASES=evals/${set.dir}/cases.json${set.extra} \\\n` +
          `    APARTEE_EVAL_OUT=evals/${set.dir}/results-${version}-$(date +%Y%m%d-%H%M).json ANTHROPIC_API_KEY=... \\\n` +
          `    cargo test --release --lib copilot_eval -- --ignored --nocapture`,
      );
      code = Math.max(code, 2);
      continue;
    }
    const v = judge(now, runsBefore(all, version!));
    console.log(report(set.dir, now, v));
    if (!v.ok) code = 1;
  }
  process.exit(code);
}
