/**
 * prime-research-chat.spec.ts — core chat, public web, image, browser, and semantic memory journey.
 *
 * Covers the seven proofs of `tests/fixtures/fleets/research-chat.json`:
 * API/UI/CLI fleet creation and chat streaming, public `web_search` + `web_fetch`
 * citations and local `loops.runs`/`loops.run_web_calls` reservations, image
 * upload understanding, browser navigation/screenshot inspection, and native
 * Postgres semantic memory superseding and recall.
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test, type Page } from "@playwright/test";
import { v7 as uuidv7 } from "uuid";
import { z } from "zod";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { isSteerMessagesPathname } from "@/lib/api/fleets-types";
import { fixtureSubject, signInAs } from "./fixtures/auth";
import { clientFor } from "./fixtures/api-client";
import { Accepted, awaitTerminalTurn } from "./fixtures/chat-walk";
import { refreshSessionToken } from "./fixtures/clerk-admin";
import { cliEnv, deleteCliKey, makeCliStateDir, mintCliKey, spawnAgentsfleet, writeCliState } from "./fixtures/cli-runner";
import { JWT_CACHE_PATH, POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG, TURN_KIND_CHAT } from "./fixtures/execution";
import { createFixtureFleet, runtimeModelRef } from "./fixtures/fleet-create";
import { expectSidebarFleetState } from "./fixtures/lifecycle";
import { workspaceHref } from "./fixtures/nav";
import { createFleetViaUI } from "./fixtures/new-fleet";
import { observed, uniqueTag } from "./fixtures/observation";
import { entry, PRIME_FLEET, primeFleet, proofs } from "./fixtures/prime-fleets";
import { messageOf, PRIME_PERSON, say, threadOf } from "./fixtures/prime-walk";
import { probeReply, tokenMessage } from "./fixtures/probe";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { documentIsMarked, markDocument } from "./fixtures/soft-navigation";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.researchChat);
const proof = proofs(fixture, 7);
const ROOT = fileURLToPath(new URL("../../../../../../", import.meta.url));
const FIXTURE_FILES_DIR = path.join(ROOT, "tests/fixtures/fleets/files");
const BLAZE_MODEL_ID = "deepseek-ai/deepseek-v4.1-flash-1214";
const ANSWER_TIMEOUT_MS = 180_000;
const RENDER_TIMEOUT_MS = 15_000;
const STEP_TIMEOUT_MS = 480_000;
const CHAT_LABEL = "Fleet chat";
const STATUS_ACTIVE = "active";
const DESTINATION = "https://www.iana.org/domains/reserved";
const TITLE = "IANA-managed Reserved Domains";
const cacheSchema = z.record(z.string(), z.object({sessionJwt: z.string(), sessionId: z.string()}));
const createdSchema = z.object({fleet_id: z.uuidv7(), turn_id: z.uuidv7()});
const ToolSources = z.array(z.object({url: z.url({protocol: /^https?$/}), title: z.string().nullish()})).min(1);
const Reservation = z.object({run_id: z.uuidv7(), vendor: z.string(), operation: z.string(), call_count: z.number().int()});

async function createFromCommandLine(workspaceId: string, name: string, message: string) {
  const api = process.env.NEXT_PUBLIC_API_URL;
  if (!api) throw new Error("NEXT_PUBLIC_API_URL is required");
  const jwt = cacheSchema.parse(JSON.parse(readFileSync(JWT_CACHE_PATH, "utf8")))[PRIME_PERSON]?.sessionJwt;
  if (!jwt) throw new Error("signed-in person session is missing from fixture cache");
  const key = await mintCliKey(api, jwt, `prime-research-cli-${uniqueTag()}`);
  const {root, stateDir} = await makeCliStateDir("prime-research-cli-");
  try {
    await writeCliState(stateDir, workspaceId, key.key, api, "prime-workspace");
    const model = await runtimeModelRef({sessionJwt: key.key}, workspaceId);
    const env = cliEnv({AGENTSFLEET_STATE_DIR: stateDir, AGENTSFLEET_API_URL: api, AGENTSFLEET_API_KEY: key.key});
    const result = await spawnAgentsfleet(["--json", "fleet", "create", message, "--name", name, "--model", model], env, ANSWER_TIMEOUT_MS);
    return {result, model};
  } finally {
    await deleteCliKey(api, jwt, key.id);
    await rm(root, {recursive: true, force: true});
  }
}

function webReservations(workspace: string, fleet: string, turn: string) {
  const command = `
    set -eu
    source scripts/local-dev.sh
    dev_state
    dev_compose exec -T postgres psql --no-psqlrc -qAt -U agentsfleet -d "$DEV_DB" -v ON_ERROR_STOP=1 -v workspace="$1" -v fleet="$2" -v turn="$3"
  `;
  const input = `
    SELECT row_to_json(reservation) FROM (
      SELECT r.id AS run_id, w.vendor, w.operation, w.call_count
        FROM loops.runs r
        JOIN loops.run_web_calls w ON w.run_id = r.id
       WHERE r.workspace_id = :'workspace'::uuid AND r.fleet_id = :'fleet'::uuid AND r.turn_id = :'turn'::uuid
       ORDER BY r.id, w.operation, w.vendor
    ) reservation;
  `;
  const rows = execFileSync("bash", ["-c", command, "web-reservations", workspace, fleet, turn], {
    cwd: ROOT, input, encoding: "utf8", stdio: ["pipe", "pipe", "inherit"], timeout: RENDER_TIMEOUT_MS,
  }).trim();
  return rows ? rows.split("\n").map((row) => Reservation.parse(JSON.parse(row))) : [];
}

async function expectAnswerAndSources(page: Page, question: string, firstPage: string, expected: ReadonlyMap<string, string>) {
  const chat = page.getByRole("log", {name: "Chat"});
  await expect(chat.locator('[data-role="user"]').filter({hasText: question})).toBeVisible({timeout: RENDER_TIMEOUT_MS});
  const answer = chat.locator('[data-role="assistant"]').last();
  await expect(answer.locator("p").filter({hasText: /reserv|document|illustrat|designat|set aside/i}).first()).toBeVisible({timeout: RENDER_TIMEOUT_MS});
  await expect(answer.locator(`a[href=${JSON.stringify(firstPage)}]`).first()).toHaveAttribute("href", firstPage);
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  if (expected.size > 5) {
    const preview = sources.getByRole("region", {name: "Web sources", exact: true});
    await expect(preview.getByRole("listitem")).toHaveCount(5, {timeout: RENDER_TIMEOUT_MS});
    await sources.getByRole("button", {name: `View all ${expected.size} sources`, exact: true}).click();
  }
  await expect(sources.getByRole("link")).toHaveCount(expected.size, {timeout: RENDER_TIMEOUT_MS});
  for (const [url, label] of expected) {
    const link = sources.locator(`a[href=${JSON.stringify(url)}]`);
    await expect(link).toHaveText(label, {timeout: RENDER_TIMEOUT_MS});
  }
}

test.describe.serial(`prime fleet ${fixture.name}`, {tag: POST_DEPLOY_TAG}, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  const made: string[] = [];
  let named: {id: string; turnId: string} | null = null;
  let typed: {id: string; message: string; token: string} | null = null;

  test.afterAll(async () => {
    for (const fleetId of made) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
  });

  test(proof(0), async () => {
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    const token = uniqueTag();
    const message = tokenMessage(fixture.first_message, token);
    const created = await observed(JOURNEY_LEG.install, () => createFixtureFleet(PRIME_PERSON, workspaceId, {name: fixture.name, message}));
    made.push(created.fleet.id);
    named = {id: created.fleet.id, turnId: created.turnId};
    expect(created.fleet.status).toBe(STATUS_ACTIVE);
    const thread = await threadOf(workspaceId, created.fleet.id);
    expect(thread.map((turn) => turn.turn_id)).toEqual([created.turnId]);
    const first = entry(fixture, thread, 0, "first turn");
    expect(first.actor).toBe(`steer:${fixtureSubject(PRIME_PERSON)}`);
    expect(first.event_type).toBe(TURN_KIND_CHAT);
    expect(messageOf(first)).toBe(message);
    const answered = await awaitTerminalTurn(workspaceId, created.fleet.id);
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(token));
  });

  test(proof(1), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const message = tokenMessage(fixture.first_message, token);
    const fleetId = await createFleetViaUI(page, workspaceId, message);
    made.push(fleetId);
    typed = {id: fleetId, message, token};
    await markDocument(page);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({timeout: ANSWER_TIMEOUT_MS});
    expect(await documentIsMarked(page)).toBe(true);
    await expect(page).toHaveURL(workspaceHref(workspaceId, `fleets/${fleetId}`));
    await expectSidebarFleetState(page, fleetId, STATUS_ACTIVE);
  });

  test(proof(2), async ({page}) => {
    if (typed === null) throw new Error("browser made no fleet; nothing to compare");
    const browser = FleetDetailSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${typed.id}`));
    expect(browser.status).toBe(STATUS_ACTIVE);
    const browserTurn = await awaitTerminalTurn(workspaceId, typed.id);
    assertPassed(classifyTerminalTurn(browserTurn));
    expect(messageOf(browserTurn)).toBe(typed.message);
    expect(browserTurn.response_text).toContain(probeReply(typed.token));

    const token = uniqueTag();
    const name = `${fixture.name}-${token}`;
    const {result, model} = await createFromCommandLine(workspaceId, name, tokenMessage(fixture.first_message, token));
    expect(result.code, result.stdout + result.stderr).toBe(0);
    const answer = createdSchema.parse(JSON.parse(result.stdout));
    made.push(answer.fleet_id);
    const fleet = FleetDetailSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${answer.fleet_id}`));
    expect(fleet).toMatchObject({name, status: STATUS_ACTIVE, model_ref: model});
    const answered = await awaitTerminalTurn(workspaceId, answer.fleet_id);
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(token));
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${answer.fleet_id}`));
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({timeout: RENDER_TIMEOUT_MS});
  });

  test(proof(3), async ({page}) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const later = await say(page, workspaceId, named.id, tokenMessage(entry(fixture, fixture.follow_ups, 0, "follow-up"), token));
    assertPassed(classifyTerminalTurn(later));
    expect(later.response_text).toContain(probeReply(token));
    const thread = await threadOf(workspaceId, named.id);
    expect(thread.map((turn) => turn.turn_id)).toEqual([later.turn_id, named.turnId]);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({timeout: RENDER_TIMEOUT_MS});
  });

  test(proof(4), async ({page}) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${named.id}`));
    const allowAll = page.getByRole("switch", {name: "Allow all public internet access"});
    if (!(await allowAll.isChecked())) await allowAll.click();
    await expect(allowAll).toBeChecked({timeout: RENDER_TIMEOUT_MS});
    const question = `${entry(fixture, fixture.follow_ups, 1, "research question")} Search for "iana.org/help/example-domains RFC 2606 example domains", call web_search once, then call web_fetch once on the exact first URL returned by web_search, and answer from that page alone without fetching another URL.`;
    const turn = await say(page, workspaceId, named.id, question);
    assertPassed(classifyTerminalTurn(turn));
    const web = (turn.tool_calls?.calls ?? []).filter((call) => call.name === "web_search" || call.name === "web_fetch");
    expect(web.map((call) => [call.name, call.status])).toEqual([["web_search", "succeeded"], ["web_fetch", "succeeded"]]);
    const searchSources = ToolSources.parse(web[0]?.sources);
    const fetchSources = ToolSources.parse(web[1]?.sources);
    const top = searchSources[0]?.url;
    if (!top) throw new Error("search returned no first source");
    expect(web[1]?.arguments.url).toBe(top);
    const expectedSources = new Map<string, string>();
    for (const {url, title} of [...searchSources, ...fetchSources]) expectedSources.set(url, title?.trim() || expectedSources.get(url) || url);
    await expectAnswerAndSources(page, question, top, expectedSources);
    if (process.env.LOCAL_ACCEPTANCE_STATE) {
      const rows = webReservations(workspaceId, named.id, turn.turn_id);
      expect(rows.map(({vendor, operation, call_count}) => [vendor, operation, call_count])).toEqual([["parallel", "extract", 1], ["parallel", "search", 1]]);
    }
    await page.reload();
    await expectAnswerAndSources(page, question, top, expectedSources);
  });

  test(proof(5), async ({page}) => {
    if (named === null) throw new Error("first message made no fleet");
    const pdfBytes = readFileSync(path.join(FIXTURE_FILES_DIR, "sample.pdf"));
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${named.id}`));
    const composer = page.getByRole("form", {name: "Chat composer"});
    const chooser = page.waitForEvent("filechooser");
    await composer.getByRole("button", {name: "Attach files"}).click();
    await (await chooser).setFiles({name: "q3.pdf", mimeType: "application/pdf", buffer: pdfBytes});
    const question = entry(fixture, fixture.follow_ups, 2, "file question");
    await composer.getByRole("textbox").fill(question);
    const fleetId = named.id;
    const [sent] = await Promise.all([
      page.waitForResponse((reply) => reply.request().method() === "POST" && isSteerMessagesPathname(new URL(reply.url()).pathname, workspaceId, fleetId)),
      composer.getByRole("button", {name: "Send", exact: true}).click(),
    ]);
    expect(sent.status(), `the fleet accepted the file message: ${await sent.text()}`).toBe(202);
    const receipt = Accepted.parse(await sent.json());
    const turn = await awaitTerminalTurn(workspaceId, named.id, receipt);
    assertPassed(classifyTerminalTurn(turn));
    expect(turn.uploads).toEqual([expect.objectContaining({name: "q3.pdf", media_type: "application/pdf", size_bytes: pdfBytes.byteLength})]);
    expect(turn.response_text).toContain("73915");
    await page.reload();
    const chip = page.getByRole("log", {name: "Chat"}).locator(".upload-chip").filter({hasText: "q3.pdf"}).first();
    await expect(chip).toBeVisible({timeout: RENDER_TIMEOUT_MS});
    await expect(chip).toHaveAccessibleName("Save as… q3.pdf");
    await chip.focus();
    await expect(chip.locator(".file-save")).toHaveCSS("opacity", "1");
    const [saved] = await Promise.all([page.waitForEvent("download"), chip.press("Enter")]);
    expect(saved.suggestedFilename()).toBe("q3.pdf");
    expect(readFileSync(await saved.path())).toEqual(pdfBytes);
  });

  test(proof(6), async ({page}) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    const request = entry(fixture, fixture.follow_ups, 3, "browser question");
    const browserTurn = await say(page, workspaceId, named.id, `${request} Give me the screenshot as a downloadable PNG.`);
    assertPassed(classifyTerminalTurn(browserTurn));
    const calls = browserTurn.tool_calls?.calls ?? [];
    const opened = calls.findIndex((call) => call.name === "browser_open" && call.status === "succeeded");
    const clicked = calls.findIndex((call) => call.name === "browser" && call.status === "succeeded" && call.arguments.action === "click");
    const shot = calls.findIndex((call) => call.name === "screenshot" && call.status === "succeeded");
    expect(opened).toBeGreaterThanOrEqual(0);
    expect(clicked).toBeGreaterThan(opened);
    expect(shot).toBeGreaterThan(clicked);
    expect(calls[clicked]?.sources).toContainEqual({url: DESTINATION, title: TITLE});
    expect(browserTurn.response_text).toContain(TITLE);
    const file = browserTurn.artifacts?.find(item => item.reference === "/workspace/screenshot.png");
    if (!file?.available) throw new Error("The browser turn did not publish the requested PNG");
    await page.reload();
    const link = page.getByRole("log", {name: "Chat"}).getByRole("link", {name: "Save as… screenshot.png"});
    await expect(link).toBeVisible({timeout: RENDER_TIMEOUT_MS});
    const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
    expect(download.suggestedFilename()).toBe("screenshot.png");
    const bytes = readFileSync(await download.path());
    expect(bytes.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");
    expect(bytes.length).toBe(file.size_bytes);
    expect(createHash("sha256").update(bytes).digest("hex")).toBe(file.sha256);

    assertPassed(classifyTerminalTurn(await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 4, "initial fact"))));
    assertPassed(classifyTerminalTurn(await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 5, "updated fact"))));
    const recalled = await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 6, "memory recall"));
    assertPassed(classifyTerminalTurn(recalled));
    expect(recalled.response_text).toMatch(/eu-west/i);
  });
});

async function renderLargePhoto(page: Page, answer: string): Promise<Buffer> {
  const dataUrl = await page.evaluate((label) => {
    const w = 6000, h = 4000, canvas = document.createElement("canvas");
    canvas.width = w; canvas.height = h;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("2d canvas unavailable");
    const img = ctx.createImageData(w, h);
    let seed = 0x517cc1b7;
    for (let i = 0; i < img.data.length; i += 4) {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      img.data[i] = seed & 255; img.data[i + 1] = (seed >>> 8) & 255; img.data[i + 2] = (seed >>> 16) & 255; img.data[i + 3] = 255;
    }
    ctx.putImageData(img, 0, 0);
    ctx.fillStyle = "#ffffff"; ctx.fillRect(1400, 1450, 3200, 1100);
    ctx.fillStyle = "#000000"; ctx.font = "bold 640px monospace"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
    ctx.fillText(label, w / 2, h / 2);
    return canvas.toDataURL("image/jpeg", 0.65);
  }, answer);
  return Buffer.from(dataUrl.slice(dataUrl.indexOf(",") + 1), "base64");
}

async function postMultipartTurn(workspaceId: string, fleetId: string, form: FormData) {
  const api = process.env.NEXT_PUBLIC_API_URL;
  if (!api) throw new Error("NEXT_PUBLIC_API_URL is required");
  const entryCache = cacheSchema.parse(JSON.parse(readFileSync(JWT_CACHE_PATH, "utf8")))[PRIME_PERSON];
  if (!entryCache) throw new Error("signed-in person session is missing from fixture cache");
  const url = `${api}/v1/workspaces/${workspaceId}/fleets/${fleetId}/messages`;
  const send = (jwt: string) => fetch(url, {method: "POST", headers: {Authorization: `Bearer ${jwt}`}, body: form, signal: AbortSignal.timeout(ANSWER_TIMEOUT_MS)});
  let res = await send(entryCache.sessionJwt);
  if (res.status === 401) { await res.body?.cancel(); res = await send(await refreshSessionToken(entryCache.sessionId)); }
  expect(res.status, `multipart file send failed: ${await res.clone().text()}`).toBe(202);
  return Accepted.parse(await res.json());
}

if (process.env.LOCAL_ACCEPTANCE_STATE || process.env.BLAZE_API_KEY) {
  test.describe.serial("research-chat file_cases on blazeinfer open-weight model", () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    let workspaceId = "", secretName = "", modelRef = "", fleetId = "";

    test.beforeAll(async () => {
      const apiKey = process.env.BLAZE_API_KEY;
      if (!apiKey) throw new Error("BLAZE_API_KEY is required for research-chat file_cases");
      workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
      const client = clientFor(PRIME_PERSON);
      secretName = `blazeinfer-files-${uniqueTag()}`;
      await client.post(`/v1/workspaces/${workspaceId}/secrets`, {name: secretName, kind: "provider_key", data: {provider: "blazeinfer", api_key: apiKey}});
      modelRef = z.object({id: z.uuid()}).parse(await client.post<unknown>("/v1/tenants/me/models", {
        workspace_id: workspaceId, model_id: BLAZE_MODEL_ID, secret_ref: secretName,
      })).id;
      const created = await createFixtureFleet(PRIME_PERSON, workspaceId, {
        name: `${fixture.name}-files-${uniqueTag()}`, message: "Answer every question strictly from the attached file contents.", modelRef,
      });
      expect(created.fleet.model_ref).toBe(modelRef);
      fleetId = created.fleet.id;
      assertPassed(classifyTerminalTurn(await awaitTerminalTurn(workspaceId, fleetId, {turn_id: created.turnId})));
    });

    test.afterAll(async () => {
      const client = clientFor(PRIME_PERSON);
      if (fleetId) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
      if (modelRef) await client.delete(`/v1/tenants/me/models/${modelRef}`).catch(() => undefined);
      if (secretName) await client.delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(secretName)}`).catch(() => undefined);
    });

    for (const fileCase of fixture.file_cases ?? []) {
      const label = "file" in fileCase ? fileCase.file : "generated-9mib.jpg";
      test(`answers from ${label} on ${BLAZE_MODEL_ID}`, async ({page}) => {
        const buffer = "file" in fileCase ? readFileSync(path.join(FIXTURE_FILES_DIR, fileCase.file)) : await renderLargePhoto(page, fileCase.answer);
        if (!("file" in fileCase)) { expect(buffer.byteLength).toBeGreaterThan(8 * 1024 * 1024); expect(buffer.byteLength).toBeLessThanOrEqual(20 * 1024 * 1024); }
        const form = new FormData();
        form.append("request", new Blob([JSON.stringify({message: fileCase.question, operation_id: uuidv7()})], {type: "application/json"}));
        form.append("file", new Blob([new Uint8Array(buffer)], {type: "application/octet-stream"}), label);
        const turn = await awaitTerminalTurn(workspaceId, fleetId, await postMultipartTurn(workspaceId, fleetId, form));
        assertPassed(classifyTerminalTurn(turn));
        expect(turn.response_text).toContain(fileCase.answer);
      });
    }
  });
}
