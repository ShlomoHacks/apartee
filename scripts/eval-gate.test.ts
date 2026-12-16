// bun test scripts/eval-gate.test.ts
import { expect, test } from "bun:test";
import { currentPromptVersion, judge, median, passRate, runsBefore, runsOf, type CaseResult, type Results, sentRate } from "./eval-gate";

const run = (file: string, passes: Record<string, boolean>, extra: Partial<Results> = {}): Results => ({
  file,
  prompt_version: "copilot-v9",
  cases: Object.entries(passes).map(([name, pass]): CaseResult => ({ name, expect: name.split(":")[0], pass })),
  ...extra,
});

// 50 answer cases plus two safety ones; `fails` answer cases fail.
const set = (file: string, fails: number, safety: { none?: boolean; nik?: boolean } = {}, extra: Partial<Results> = {}) => {
  const p: Record<string, boolean> = {};
  for (let i = 0; i < 50; i++) p[`answer:${i}`] = i >= fails;
  p["none:small talk"] = safety.none ?? true;
  p["not_in_kb:roadmap"] = safety.nik ?? true;
  return run(file, p, extra);
};

test("pass rate and median", () => {
  expect(passRate(set("a", 0))).toBe(100);
  expect(passRate(set("a", 13))).toBe(75);
  expect(passRate(run("a", { "label:x": false, "answer:y": true }))).toBe(100);
  expect(median([3, 1, 2])).toBe(2);
  expect(median([4, 1])).toBe(2.5);
  expect(median([])).toBeUndefined();
});

test("one unlucky run doesn't fail the gate, a lower median does", () => {
  const before = [set("b1", 0), set("b2", 1), set("b3", 2)]; // median 51/52 = 98.1%
  // Runs of 49, 51 and 52 out of 52: the median is 51.
  expect(judge([set("n1", 3), set("n2", 1), set("n3", 0)], before).ok).toBe(true);
  // 49, 49, 50: the median is 49/52 = 94.2%, 3.8 points lower.
  const v = judge([set("n1", 3), set("n2", 3), set("n3", 2)], before);
  expect(v.ok).toBe(false);
  expect(v.problems[0]).toContain("pass rate 94.2% is 3.8 points below 98.1% before");
});

test("fails when a none / not_in_kb case that passed before fails in most runs now, or didn't run", () => {
  const before = [set("b1", 0), set("b2", 0)];
  expect(judge([set("n1", 0, { none: false }), set("n2", 0, { none: false }), set("n3", 0)], before).problems).toEqual(['"none:small talk" (none) passed before and fails now']);
  // Once in three: the model's unsteadiness, not a regression.
  expect(judge([set("n1", 0, { nik: false }), set("n2", 0), set("n3", 0)], before).ok).toBe(true);
  const missing = set("n1", 0);
  missing.cases = missing.cases.filter((c) => c.expect !== "not_in_kb");
  expect(judge([missing], before).problems[0]).toContain("didn't run");
  // Failing before too: not a regression.
  expect(judge([set("n1", 0, { none: false })], [set("b1", 0, { none: false })]).ok).toBe(true);
});

test("passes with nothing earlier", () => {
  const v = judge([set("new", 30)], []);
  expect(v.ok).toBe(true);
  expect(v.before).toEqual([]);
});

test("fails when the right section is sent less often", () => {
  const withSent = (name: string, sentOf10: number) => {
    const r = set(name, 0);
    r.cases = r.cases.map((c, i) => ({ ...c, sent: i < 10 ? i < sentOf10 : undefined }));
    return r;
  };
  expect(sentRate(withSent("a", 9))).toBe(90);
  expect(sentRate(set("b", 0))).toBeUndefined();
  expect(judge([withSent("new", 9)], [withSent("old", 10)]).problems[0]).toContain("right section was sent in 90.0%");
  expect(judge([withSent("new", 10)], [withSent("old", 10)]).ok).toBe(true);
  // A set that isn't searched has no such score.
  expect(judge([set("new", 0)], [withSent("old", 10)]).ok).toBe(true);
});

test("runs are grouped by the instructions' version; before is the most recent other one", () => {
  const all = [
    set("/x/results-copilot-v8.json", 0, {}, { run_at: 1, prompt_version: "copilot-v8" }),
    set("/x/results-copilot-v9-1.json", 0, {}, { run_at: 2 }),
    set("/x/v9-run3.json", 0, {}, { run_at: 3 }),
    set("/x/results-copilot-v11-1.json", 0, {}, { run_at: 4, prompt_version: "copilot-v11" }),
  ];
  expect(runsOf(all, "copilot-v11").map((r) => r.file)).toEqual(["/x/results-copilot-v11-1.json"]);
  expect(runsBefore(all, "copilot-v11").map((r) => r.file)).toEqual(["/x/results-copilot-v9-1.json", "/x/v9-run3.json"]);
  expect(runsBefore(all, "copilot-v12").map((r) => r.prompt_version)).toEqual(["copilot-v11"]);
  expect(currentPromptVersion('pub const PROMPT_VERSION: &str = "copilot-v9";')).toBe("copilot-v9");
});
