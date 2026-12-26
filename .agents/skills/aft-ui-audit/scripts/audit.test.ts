import {afterAll, expect, test} from "bun:test";
import {mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join, resolve} from "node:path";
import {changes, inventory, parseGuffboltBuiltIns, select} from "./manifest";
import {APPROVED_REFERENCE_SHA256, differences, result} from "./model";
import {report} from "./report";
import {DEV_APP_ORIGIN, recordedCase, resolveMode} from "./run";

const root = resolve(import.meta.dirname, "../../../..");
const html = join(root, "docs/human_app.html");
const original = readFileSync(html, "utf8");
const current = inventory(html);
const scratch = mkdtempSync(join(tmpdir(), "aft-ui-audit-test-"));
afterAll(() => rmSync(scratch, {recursive: true, force: true}));

function mutation(name: string, before: string, after: string) {
  expect(original).toContain(before);
  const path = join(scratch, name + ".html");
  writeFileSync(path, original.replace(before, after));
  return path;
}

test("matches the approved 3-fleet reference SHA-256, 120 routes, 71 walkthrough cases, and 39 Guffbolt built-ins", () => {
  expect(current.sha256).toBe(APPROVED_REFERENCE_SHA256);
  expect(current.issues).toEqual([]);
  expect(changes(current)).toEqual([]);
  expect(current.fleets).toEqual([
    {name: "Restore and verify", home: "linkwarden-restore"},
    {name: "Chat outcomes", home: "chat-outcomes"},
    {name: "Tool walkthrough", home: "tool-audit"},
  ]);
  expect(current.cases).toHaveLength(120);
  expect(new Set(current.cases.map((c) => c.route)).size).toBe(120);

  const walkthrough = current.cases.filter((c) => c.walkthrough);
  expect(walkthrough).toHaveLength(71);
  expect(current.toolCoverage.walkthroughChapters).toHaveLength(5);
  expect(current.toolCoverage.distinctVisibleTools).toHaveLength(57);
  expect(current.toolCoverage.restoreExamples).toHaveLength(10);
  expect(current.toolCoverage.privateMemoryCases).toHaveLength(4);
  expect(current.toolCoverage.guffboltBuiltIns).toHaveLength(39);
  expect(current.toolCoverage.missingTools).toEqual([]);

  expect(select(current, "Restore and verify")).toHaveLength(36);
  expect(select(current, "Chat outcomes")).toHaveLength(12);
  expect(select(current, "Tool walkthrough")).toHaveLength(72);
  expect(select(current, undefined, "#tool-file_read")).toHaveLength(1);
  expect(() => select(current, "tool walkthrough")).toThrow("No exact");
  expect(() => select(current, "Chat outcomes ")).toThrow("No exact");
});

test("detects newly introduced Guffbolt built-ins missing audit coverage", () => {
  const sample = [
    "const TOOLS: [BuiltIn; 2] = [",
    '    over("run_command", SESSIONS),',
    '    over("new_untested_tool", ENV),',
    "];",
  ].join("\n");
  const parsed = parseGuffboltBuiltIns(sample);
  expect(parsed).toEqual(["run_command", "new_untested_tool"]);
  const covered = new Set([
    ...current.toolCoverage.distinctVisibleTools,
    ...current.toolCoverage.privateMemoryCases,
  ]);
  expect(parsed.filter((name) => !covered.has(name))).toEqual(["new_untested_tool"]);
});

test("detects reference digest drift and missing or moved cases without accepting a new baseline", () => {
  const missing = inventory(mutation("missing", '"chat-resumed","chat-stopped","chat-settled"', '"chat-resumed","chat-settled"'));
  const drift = changes(missing);
  expect(drift.some((n) => n.startsWith("Reference SHA-256 drift:"))).toBeTrue();
  expect(drift).toContain("Missing chat-outcomes/chat-stopped");
  expect(missing.issues).toContain("Unassigned fixture #chat-stopped");

  const revised = structuredClone(current);
  revised.cases[0].position++;
  revised.cases[0].title += "!";
  expect(changes(revised).map((n) => n.split(" ")[0])).toEqual(["Renamed", "Moved"]);
});

test("compares outcomes by stable keys, escapes HTML/CSV, and flags missing evidence", () => {
  const rows = current.cases.slice(0, 4).map((c) => result(c, "dark", 1440, "visible", "reference"));
  const [first, second, , last] = rows;
  const delta = differences([{...first, status: "FAIL"}, second, rows[2]], [first, second, last]);
  expect(delta.map((d) => d.change)).toEqual(["resolved", "unchanged", "new", "missing"]);
  const options = {
    reference: html,
    output: scratch,
    manifest: current,
    selected: [current.cases[0]],
    motion: false,
    themes: ["dark" as const],
    widths: [1440],
    mode: "fixtures" as const,
  };
  const row = {...first, title: "<script>alert(1)</script>", reason: "=SUM(A1)"};
  expect(report(options, [row], [], [], {revision: "fake"})).toBe(1);
  expect(readFileSync(join(scratch, "index.html"), "utf8")).not.toContain(row.title);
  expect(readFileSync(join(scratch, "cases.csv"), "utf8")).toContain("'=SUM(A1)");
});

test("Chromium catches a question heading painted as a failure", async () => {
  const file = mutation(
    "question-color",
    "</head>",
    "<style>.journey-question .inline-chat-label { color: var(--fleet-failure) !important; }</style></head>",
  );
  const out = join(scratch, "amber");
  const run = Bun.spawn(
    [
      "bun",
      join(import.meta.dirname, "run.ts"),
      "--case",
      "linkwarden-question",
      "--reference",
      file,
      "--theme",
      "dark",
      "--width",
      "1440",
      "--reference-only",
      "--skip-core-checks",
      "--out",
      out,
    ],
    {cwd: root, stdout: "inherit", stderr: "inherit"},
  );
  expect(await run.exited).toBe(1);
  const observations = readFileSync(join(out, readdirSync(out)[0], "results.json"), "utf8");
  expect(observations).toContain("Question heading must use neutral ink");
}, 60_000);

test("defaults to live dev target and supports explicit --workspace and --local modes", () => {
  expect(() => resolveMode({})).toThrow(DEV_APP_ORIGIN);
  expect(resolveMode({workspace: "01a29c10-0ee0-7d1d-9117-cf2129da7dce"})).toEqual({
    mode: "workspace",
    target: `${DEV_APP_ORIGIN}/w/01a29c10-0ee0-7d1d-9117-cf2129da7dce/fleets`,
  });
  expect(resolveMode({}, "01a29c10-0ee0-7d1d-9117-cf2129da7dce")).toEqual({
    mode: "workspace",
    target: `${DEV_APP_ORIGIN}/w/01a29c10-0ee0-7d1d-9117-cf2129da7dce/fleets`,
  });
  expect(resolveMode({local: true})).toEqual({mode: "fixtures"});
  expect(() => resolveMode({local: true, workspace: "01a29c10-0ee0-7d1d-9117-cf2129da7dce"})).toThrow("Select one mode");
  expect(() => resolveMode({local: true, map: "/tmp/map.json"})).toThrow("--map requires live workspace mode");
});

test("live file evidence requires bounded recorded identities and digest", () => {
  const turnId = "0199a801-1000-7000-8000-0000000000f3";
  const file = {turnId, artifactId: turnId, sha256: "0".repeat(64), sizeBytes: 0};
  const mapping = {id: turnId, selector: ".turn", files: Array.from({length: 12}, (_, i) => ({
    ...file, artifactId: `0199a801-1000-7000-8000-${String(i).padStart(12, "0")}`,
  }))};
  expect(recordedCase.parse(mapping)).toEqual(mapping);
  for (const change of [{artifactId: "../other"}, {sizeBytes: 8388609}, {sha256: "bad"}, {url: "https://example.org"}]) {
    expect(recordedCase.safeParse({...mapping, files: [{...file, ...change}]}).success).toBe(false);
  }
});
