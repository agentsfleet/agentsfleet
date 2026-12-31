import type {ReadOnlyRoute} from "./targets";
import {SPECS} from "./workflows";
import {afterAll, expect, test} from "bun:test";
import {mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join, resolve} from "node:path";
import {readScenarios} from "./fixtures";
import {changes, coverage, inventory, parseGuffboltBuiltIns, select} from "./manifest";
import {differences, result} from "./model";
import {report} from "./report";
import {auditWidths, DEV_APP_ORIGIN, recordedCase, resolveMode} from "./run";
import {consumeAbortedNetworkConsoleError, readOnly} from "./targets";

const root = resolve(import.meta.dirname, "../../../..");
const html = join(root, "docs/human_app.html");
const original = readFileSync(html, "utf8");
const current = await inventory(html);
const scratch = mkdtempSync(join(tmpdir(), "aft-ui-audit-test-"));
afterAll(() => rmSync(scratch, {recursive: true, force: true}));

/** The page with one edit, as a file of its own. */
function mutation(name: string, before: string, after: string) {
  expect(original).toContain(before);
  const path = join(scratch, name + ".html");
  writeFileSync(path, original.replace(before, after));
  return path;
}

test("every recorded example is reached once, and every shipped tool has one", () => {
  expect(current.issues).toEqual([]);
  expect(current.cases.map((c) => c.route).sort()).toEqual([...readScenarios(original).keys()].sort());
  expect(current.tools.missing).toEqual([]);
  expect(current.tools.shipped).toContain("run_command");
  for (const fleet of current.fleets) {
    expect(select(current, fleet.name)).toEqual(current.cases.filter((c) => c.home === fleet.home));
    expect(() => select(current, fleet.name + " ")).toThrow("No exact");
  }
  expect(select(current, "Background tasks", "#task-replies").map((c) => c.home)).toEqual(["task-replies"]);
  expect(select(current, undefined, "#tool-file_read")).toHaveLength(1);
  expect(() => select(current, undefined, "tool-FILE_READ")).toThrow("No exact");
});

test("takes the fleets and the colors from the page it is given", async () => {
  const renamed = await inventory(mutation("renamed", "view:'chat-outcomes', name:'Chat outcomes'", "view:'chat-outcomes', name:'Chat results'"));
  expect(renamed.issues).toEqual([]);
  expect(renamed.fleets.map((f) => f.name)).toContain("Chat results");
  const painted = await inventory(mutation("painted", "</head>", "<style>html:root{--attention:rgb(1, 2, 3)!important}</style></head>"));
  expect(painted.colors.dark.attention).toBe("rgb(1, 2, 3)");
}, 60_000);

test("reports a shipped tool that has no example on the page", () => {
  const source = ["const TOOLS: [BuiltIn; 2] = [", '    over("run_command", SESSIONS),', '    over("new_untested_tool", ENV),', "];"].join("\n");
  expect(parseGuffboltBuiltIns(source)).toEqual(["run_command", "new_untested_tool"]);
  expect(coverage(parseGuffboltBuiltIns(source), current.cases).missing).toEqual(["new_untested_tool"]);
  const unplaced = current.cases.filter((c) => c.tool !== "run_command");
  expect(coverage(current.tools.shipped, unplaced).missing).toEqual(["run_command"]);
});

test("reports an example that no fleet reaches, and what moved since a named baseline", async () => {
  const missing = await inventory(mutation("missing", '"chat-resumed","chat-stopped",', '"chat-resumed",'));
  expect(missing.issues).toContain("No fleet on the page reaches #chat-stopped");
  expect(changes(missing, current)).toContain("Missing chat-outcomes/chat-stopped");
  expect(changes(current, current)).toEqual([]);
  const revised = structuredClone(current);
  revised.cases[0].position++;
  revised.cases[0].title += "!";
  expect(changes(revised, current).map((n) => n.split(" ")[0])).toEqual(["Renamed", "Moved"]);
}, 60_000);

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
  expect(report(options, [row], [], [], {revision: "fake", page: {commit: "fake", edited: false}})).toBe(1);
  expect(readFileSync(join(scratch, "index.html"), "utf8")).not.toContain(row.title);
  expect(readFileSync(join(scratch, "cases.csv"), "utf8")).toContain("'=SUM(A1)");
});

test("Chromium catches a question heading painted as a failure", async () => {
  const file = mutation("question-color", "</head>",
    "<style>.journey-question .inline-chat-label{color:var(--fleet-failure)!important}</style></head>");
  const out = join(scratch, "question");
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

test("the audit runs the ai app pages", () => {
  const includes = new RegExp(SPECS);
  for (const spec of ["ai-apps", "oauth-facade"]) {
    expect(includes.test("tests/e2e/" + spec + ".spec.ts")).toBe(true);
    expect(includes.test("/app/tests/e2e/acceptance/" + spec + ".spec.ts")).toBe(false);
  }
  expect(auditWidths("375")).toEqual([375]);
  expect(auditWidths()).toEqual([1440, 390, 320]);
  expect(() => auditWidths("376")).toThrow(/invalid_value/);
});

test("includes offline basic-app workflows while excluding acceptance and server-only smoke specs", () => {
  const includes = new RegExp(SPECS);
  const offlineSpecs = [
    "account-settings",
    "account-setup",
    "ai-apps",
    "app-colors",
    "appearance-toggle",
    "approval-recovery",
    "brand-colors",
    "creation-dialogs",
    "fleet-pagination",
    "human-app-navigation",
    "mcp-servers-apps",
    "new-fleet",
    "oauth-facade",
    "orbit-analytics",
    "repo-picker-parity",
    "resource-settings",
    "summary-cases",
    "usage-report",
    "usage-scale",
  ];
  const excludedSpecs = [
    "a11y",
    "auth-theme",
    "dashboard-smoke",
    "mobile-dashboard",
    "models-team-parity",
    "smoke",
    "wake-pulse",
  ];
  for (const spec of offlineSpecs) {
    expect(includes.test(`tests/e2e/${spec}.spec.ts`)).toBe(true);
    expect(includes.test(`/app/tests/e2e/acceptance/${spec}.spec.ts`)).toBe(false);
  }
  for (const spec of excludedSpecs) {
    expect(includes.test(`tests/e2e/${spec}.spec.ts`)).toBe(false);
    expect(includes.test(`/app/tests/e2e/acceptance/${spec}.spec.ts`)).toBe(false);
  }
});

test("ignores console errors caused by readOnly aborted requests", async () => {
  const abortedMsg = "Failed to load resource: net::ERR_BLOCKED_BY_CLIENT.Inspector";
  const crossOrigin = "https://clerk.example.test/v1/client";
  const sameOriginGet = "https://app-dev.agentsfleet.net/api/health";
  const sameOriginPost = "https://app-dev.agentsfleet.net/w/ws/fleets";
  let handler!: (route: ReadOnlyRoute) => unknown;
  const actions: string[] = [];
  const aborted = await readOnly(
    {
      context: () => ({
        route: async (_pattern, fn) => {
          handler = fn;
        },
        routeWebSocket: async () => {},
      }),
    },
    "https://app-dev.agentsfleet.net/w/ws/fleets",
  );
  const dispatch = (url: string, method: string) =>
    handler({
      request: () => ({url: () => url, method: () => method}),
      continue: () => actions.push(`continue:${method}:${url}`),
      abort: (code?: string) => actions.push(`abort:${code}:${method}:${url}`),
    });
  dispatch(sameOriginGet, "GET");
  dispatch(sameOriginPost, "POST");
  dispatch(crossOrigin, "GET");
  dispatch(crossOrigin, "GET");
  expect(actions).toEqual([
    `continue:GET:${sameOriginGet}`,
    `abort:blockedbyclient:POST:${sameOriginPost}`,
    `abort:blockedbyclient:GET:${crossOrigin}`,
    `abort:blockedbyclient:GET:${crossOrigin}`,
  ]);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, crossOrigin, aborted)).toBe(true);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, crossOrigin, aborted)).toBe(true);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, crossOrigin, aborted)).toBe(false);
  expect(consumeAbortedNetworkConsoleError("Failed to load resource: net::ERR_FAILED", sameOriginPost, aborted)).toBe(false);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, sameOriginGet, aborted)).toBe(false);
  expect(consumeAbortedNetworkConsoleError("TypeError: boom", sameOriginPost, aborted)).toBe(false);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, sameOriginPost, aborted)).toBe(true);
  expect(consumeAbortedNetworkConsoleError(abortedMsg, sameOriginPost, aborted)).toBe(false);
});
