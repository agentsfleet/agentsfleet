import type {Locator, Page} from "@playwright/test";
import type {Placement} from "./manifest";
import type {Colors, Options, Result} from "./model";
import {equal, ok} from "node:assert/strict";
import {
  additionalToolCases,
  catalogToolCases,
  configuredToolCases,
  linkwardenToolCases,
  savedToolTrace,
} from "@fixtures/fleet-tool-cases";
import {FLEET_DETAIL, FLEET_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {recordError} from "./model";
import {verifyRecordedFiles} from "./files";
import {checkQuestionNeutral, ink, load} from "./reference";

export type ReadOnlyRoute = {
  request: () => {url: () => string; method: () => string};
  continue: () => unknown;
  abort: (errorCode?: string) => unknown;
};

export type ReadOnlyPage = {
  context: () => {
    route: (pattern: string, handler: (route: ReadOnlyRoute) => unknown) => Promise<unknown>;
    routeWebSocket: (pattern: string, handler: (socket: {close: () => unknown}) => unknown) => Promise<unknown>;
  };
};

const ABORTED_CONSOLE_ERROR = "Failed to load resource: net::ERR_BLOCKED_BY_CLIENT.Inspector";
const RECEIPTS = new Map(
  [...catalogToolCases, ...additionalToolCases, ...configuredToolCases].map((tool) => ["tool-" + tool.name, tool]),
);

export async function fixture(page: Page, probe: string, c: Placement, r: Result, colors: Colors) {
  const {theme} = r;
  if (c.tool) return replay(page, probe, c, r, theme);
  if (["chat-queued", "chat-running", "chat-context"].includes(c.route)) {
    const state = c.route === "chat-context" ? "compacting" : c.route.slice(5);
    await load(page, probe + "?loading=" + state, theme);
    if (state === "compacting") return page.getByText("Compacting conversation context", {exact: true}).locator("..");
    return page.getByRole("status", {name: state === "queued" ? "Queued" : "Working", exact: true});
  }
  if (c.route === "conversation" || c.route === "activity") {
    const activity = c.route === "activity";
    await load(page, probe + "?visual=1&state=" + (activity ? "activity" : "completed"), theme);
    const answer = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
    if (activity) await answer.getByRole("list", {name: "Work activity"}).first().waitFor();
    else
      await answer
        .getByText(/both security scans passed/)
        .first()
        .waitFor();
    return answer;
  }
  if (c.route === "curious-otter") {
    await load(page, probe + "?research=1", theme);
    const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]');
    await reply
      .getByText(/IANA reserves example.com/)
      .first()
      .waitFor();
    return reply.first();
  }
  if (c.route === "mcp-scout") {
    await load(page, probe + "?alignment=1&toolCases=mcp", theme);
    const group = page.getByRole("button", {name: /^Tool activity:/});
    await group.press("Enter");
    await page.locator('[data-tool="mcp__linear__list_issues"]').waitFor();
    return group.locator("..");
  }
  if (c.route === "linkwarden-question" || c.route === "chat-question") {
    await page.unrouteAll({behavior: "wait"});
    const gate = {
      gate_id: "restore-question",
      fleet_id: FLEET_ID,
      fleet_name: c.fleet,
      workspace_id: WORKSPACE,
      action_id: "ask-title",
      tool_name: "ask_user",
      action_name: "ask",
      gate_type: "question",
      status: "pending",
      proposed_action: "Should saved titles keep their punctuation or strip it?",
      evidence: {},
      blast_radius: "",
      detail: "",
      created_at: "2026-12-08T11:43:00Z",
      resolved_at: null,
      resolved_by: "",
      resolved_by_name: "",
    };
    await page.route(
      (url) => url.pathname === `/backend/v1/workspaces/${WORKSPACE}/approvals`,
      (route) => route.fulfill({json: {items: [gate], next_cursor: null}}),
    );
    const path = `/w/${WORKSPACE}/fleets/${FLEET_ID}?restoreChat=1&approvalRoute=1&acceptanceFleet=${encodeURIComponent(c.fleet)}`;
    await load(page, probe + path, theme);
    const chat = page.getByRole("log", {name: "Chat"});
    const question = chat.getByRole("region", {name: "Question for you"});
    await checkQuestionNeutral(chat);
    await question.getByText(gate.proposed_action, {exact: true}).waitFor();
    await question.getByText("Reply in chat.", {exact: true}).waitFor();
    const composer = page.locator('[data-aui-composer-type="thread"] textarea');
    for (const [choice, draft] of [
      ["Ask for details", "Could you explain the options and trade-offs?"],
      ["My preference…", "My preference is "],
    ]) {
      await question.getByRole("button", {name: choice}).press("Enter");
      await page.waitForFunction(
        (text) => document.querySelector<HTMLTextAreaElement>('[data-aui-composer-type="thread"] textarea')?.value === text,
        draft,
      );
      ok(await composer.evaluate((el) => el === document.activeElement), "Draft did not receive focus");
    }
    await composer.fill("");
    return question;
  }
  if (c.route === "linkwarden-restore") {
    await load(page, probe + "?alignment=1&geometry=1", theme);
    await page.getByRole("button", {name: "Tool activity: Worked · 2 steps"}).press("Enter");
    const row = page.locator('li[data-state="recovered"]');
    await row.getByRole("button", {name: /Ran command/}).press("Enter");
    equal(await ink(row.locator("[data-command-outcome]")), colors.attention, "Recovered command outcome must use warm amber");
    return row;
  }
  if (c.route === "failure" || c.route === "scheduled") {
    const failed = c.route === "failure";
    await load(page, probe + "?visual=1&state=" + (failed ? "error" : "wake-up"), theme);
    return failed
      ? page.getByRole("alert").first().locator("..")
      : page.getByRole("group", {name: "Every 30 minutes"}).locator("..");
  }
  if (c.kind === "setup" || c.kind === "track") {
    r.layer = "live-execution";
    r.observed = "Live exercise unverified in offline fixture mode";
    recordError(
      r,
      "Requires live sandbox execution with matching event, arguments, result, and turn status. " +
        (c.instructions ?? c.expected.join(" ")),
      "UNVERIFIED",
    );
  } else {
    r.observed = "No local fixture mapping for this story";
    recordError(r, "Needs a matching recorded turn or live workspace mapping. " + (c.instructions ?? ""), "UNVERIFIED");
  }
  return undefined;
}

export function consumeAbortedNetworkConsoleError(
  text: string,
  locationUrl: string,
  aborted: Map<string, number>,
): boolean {
  if (text !== ABORTED_CONSOLE_ERROR) return false;
  const remaining = aborted.get(locationUrl) ?? 0;
  if (remaining <= 0) return false;
  if (remaining === 1) aborted.delete(locationUrl);
  else aborted.set(locationUrl, remaining - 1);
  return true;
}

export async function readOnly(page: ReadOnlyPage, target: string): Promise<Map<string, number>> {
  const origin = new URL(target).origin;
  const aborted = new Map<string, number>();
  await page.context().route("**/*", (route) => {
    const request = route.request();
    const url = request.url();
    if (new URL(url).origin === origin && ["GET", "HEAD"].includes(request.method())) return route.continue();
    aborted.set(url, (aborted.get(url) ?? 0) + 1);
    return route.abort("blockedbyclient");
  });
  await page.context().routeWebSocket("**/*", (socket) => socket.close());
  return aborted;
}

async function replay(page: Page, probe: string, c: Placement, r: Result, theme: string) {
  const restored = linkwardenToolCases.find((t) => t.caseId === c.route);
  const tool = restored ?? RECEIPTS.get(c.route);
  if (!tool && !c.reply) throw new Error("No saved trace for " + c.route);
  const fleetId = "0199a801-1000-7000-8000-" + String(c.group * 1000 + c.position + 1).padStart(12, "0");
  const receipt = tool ?? {
    name: c.tool!,
    arguments: {text: "private input marker"},
    label: "",
    output: ["private output marker"],
  };
  const turn = {
    ...SCHEDULE_TURN,
    fleet_id: fleetId,
    actor: "steer:fixture-owner",
    event_type: "chat",
    request_json: JSON.stringify({message: c.prompts[0]}),
    response_text: c.reply ?? null,
    tool_calls: savedToolTrace([receipt]),
  };
  await page.unrouteAll({behavior: "wait"});
  await page.route("**/fleets*", (route) =>
    route.fulfill({json: {items: [{...FLEET_DETAIL, id: fleetId, name: c.fleet}], total: 1, next_cursor: null}}),
  );
  await page.route(`**/fleets/${fleetId}/messages?*`, (route) =>
    route.fulfill({json: {items: [turn], total: 1, next_cursor: null}}),
  );
  const path = `/w/${WORKSPACE}/fleets/${fleetId}?restoreChat=1&acceptanceFleet=${encodeURIComponent(c.fleet)}`;
  r.id = fleetId;
  r.target = path;
  r.layer = "visual-replay";
  await load(page, probe + path, theme);
  const chat = page.getByRole("log", {name: "Chat"});
  await chat.getByTestId("chat-message-header").last().filter({hasText: c.fleet}).waitFor();
  ok((await chat.textContent())?.includes(c.prompts[0]), "Wrong recorded prompt");
  if (c.privacyHidden && c.reply) {
    const text = await chat.innerText();
    ok(!text.includes(c.tool!) && !/private (input|output) marker/.test(text), "Private memory tool or payload exposed");
    equal(await chat.getByRole("button", {name: /^Tool activity:/}).count(), 0);
    r.observed = `Private memory reply rendered cleanly with ${c.tool} hidden (visual replay only)`;
    return chat.getByText(c.reply, {exact: true}).first();
  }
  const group = chat.getByRole("button", {name: /^Tool activity:/});
  if (await group.count()) await group.press("Enter");
  const cell = chat.locator(`li[data-tool="${c.tool}"]`);
  await cell.waitFor();
  if (restored?.status) {
    const expectedState = restored.expectedState ?? restored.status;
    equal(await cell.getAttribute("data-state"), expectedState === "failed" ? "recovered" : expectedState);
  }
  r.observed = `Visual replay rendered ${c.tool} receipt (does not prove live tool execution)`;
  return cell;
}

export async function workspace(page: Page, options: Options, c: Placement, r: Result) {
  r.layer = "live-execution";
  const base = new URL(options.target!);
  await load(page, base.href, r.theme);
  const links = page.getByRole("link", {name: c.fleet, exact: true});
  if (
    new URL(page.url()).origin !== base.origin ||
    new URL(page.url()).pathname.split("/").slice(1, 3).join("/") !== base.pathname.split("/").slice(1, 3).join("/")
  ) {
    r.observed = "Redirected away from authorized workspace; sign-in required";
    recordError(r, "Workspace not available. Provide an authorized session via AFT_UI_AUDIT_STORAGE_STATE.", "BLOCKED");
    return;
  }
  await page.getByRole("link").first().waitFor();
  const paths = await links.evaluateAll((nodes) => nodes.map((n) => n.getAttribute("href")));
  const candidates = paths.flatMap((path) => {
    if (!path) return [];
    const url = new URL(path, base);
    return url.origin === base.origin &&
      /^\/w\/[^/]+\/fleets\/[A-Za-z0-9_-]+$/.test(url.pathname) &&
      url.pathname.split("/")[2] === base.pathname.split("/")[2]
      ? [url.pathname]
      : [];
  });
  const ids = [...new Set(candidates)];
  const mapping = options.cases?.[c.home + "/" + c.route];
  if (ids.length !== 1 || !mapping || ids[0].split("/").pop() !== mapping.id) {
    r.observed = `No verified live turn mapping for ${c.home}/${c.route} (candidates: ${JSON.stringify(ids)})`;
    recordError(
      r,
      "Missing live turn mapping (--map) with matching event, arguments, result, and turn status. Candidates: " + JSON.stringify(ids),
      "UNVERIFIED",
    );
    return;
  }
  r.id = mapping.id;
  r.target = new URL(ids[0], base).href;
  await load(page, r.target, r.theme);
  equal(page.url().split("?")[0], r.target, "Unexpected redirect");
  await page.getByRole("heading", {name: c.fleet, exact: true}).first().waitFor();
  const scope = page.getByRole("log", {name: "Chat"}).locator("css=" + mapping.selector);
  await scope.first().waitFor();
  equal(await scope.count(), 1, "Ambiguous recorded turn");
  // Do not persist remote page content or screenshots.
  const observed = await scope.innerText();
  if ([...c.prompts, ...c.expected].some((text) => !observed.includes(text))) {
    r.observed = "Mapped live turn missing expected prompt or result text";
    recordError(r, "Expected text missing from the mapped live turn");
    return;
  }
  if (c.tool && c.kind === "receipt" && (await scope.locator(`[data-tool="${c.tool}"]`).count()) !== 1) {
    r.observed = `Mapped live turn missing single [data-tool="${c.tool}"] receipt`;
    recordError(r, "Missing or ambiguous recorded tool");
    return;
  }
  if (c.privacyHidden && (observed.includes(c.tool!) || (await scope.locator("[data-tool]").count()) > 0)) {
    r.observed = `Private memory tool ${c.tool} leaked in live turn`;
    recordError(r, "Private memory tool exposed in visible live conversation");
    return;
  }
  let evidence = "Read-only live turn text and tool receipt verified";
  if (mapping.files) {
    const workspaceId = base.pathname.split("/")[2];
    ok(/^[a-f0-9-]{36}$/i.test(workspaceId), "Invalid workspace ID");
    await verifyRecordedFiles(scope, workspaceId, mapping.id, mapping.files);
    await page.reload();
    equal(page.url().split("?")[0], r.target, "Unexpected redirect after reload");
    await scope.waitFor();
    await verifyRecordedFiles(scope, workspaceId, mapping.id, mapping.files);
    evidence += ". Verified the size and SHA-256 of " + mapping.files.length + " generated files before and after reload";
  }
  r.observed = evidence;
  recordError(
    r,
    "Read-only live DOM checked. Private workspace screenshots and backend event proof require operator sign-off.",
    "MANUAL",
  );
}

export async function expand(row: Locator, app: boolean) {
  const button = app ? row.getByRole("button", {expanded: false}).first() : row.locator(":scope > summary");
  await button.press("Enter");
  if (app) await row.getByRole("button", {expanded: true}).first().waitFor();
  else await row.locator(".trace-detail > *").first().waitFor();
}
