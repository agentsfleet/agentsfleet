/**
 * prime-research-chat.spec.ts — core chat, public web, image, browser, and semantic memory journey.
 *
 * Covers the seven proofs of `tests/fixtures/fleets/research-chat.json`:
 * API/UI/CLI fleet creation and chat streaming, public `web_search` + `web_fetch`
 * citations and local `loops.runs`/`loops.run_web_calls` reservations, image
 * upload understanding, browser navigation/screenshot inspection, and native
 * Postgres semantic memory superseding and recall.
 */
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import * as path from "node:path";
import { expect, test } from "@playwright/test";
import { v7 as uuidv7 } from "uuid";
import { z } from "zod";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { isSteerMessagesPathname } from "@/lib/api/fleets-types";
import { artifactPath, ArtifactSchema } from "@/lib/api/turn-download";
import { fixtureSubject, signInAs } from "./fixtures/auth";
import { clientFor } from "./fixtures/api-client";
import { Accepted, awaitTerminalTurn } from "./fixtures/chat-walk";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG, readTerminalTurn, TURN_KIND_CHAT } from "./fixtures/execution";
import { createFixtureFleet } from "./fixtures/fleet-create";
import { expectSidebarFleetState } from "./fixtures/lifecycle";
import { workspaceHref } from "./fixtures/nav";
import { createFleetViaUI } from "./fixtures/new-fleet";
import { observed, uniqueTag } from "./fixtures/observation";
import { entry, PRIME_FLEET, primeFleet, proofs } from "./fixtures/prime-fleets";
import { messageOf, PRIME_PERSON, say, threadOf } from "./fixtures/prime-walk";
import { probeReply, tokenMessage } from "./fixtures/probe";
import {
  ANSWER_TIMEOUT_MS,
  createFromCommandLine,
  expectAnswerAndSources,
  FIXTURE_FILES_DIR,
  postMultipartTurn,
  RENDER_TIMEOUT_MS,
  renderLargePhoto,
  verifyResearchWebCalls,
  webReservations,
} from "./fixtures/research-chat";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { documentIsMarked, markDocument } from "./fixtures/soft-navigation";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.researchChat);
const proof = proofs(fixture, 7);
const BLAZE_MODEL_ID = "deepseek-ai/deepseek-v4.1-flash-1214";
const STEP_TIMEOUT_MS = 480_000;
const CHAT_LABEL = "Fleet chat";
const STATUS_ACTIVE = "active";
const DESTINATION = "https://www.iana.org/domains/reserved";
const TITLE = "IANA-managed Reserved Domains";
const createdSchema = z.object({ fleet_id: z.uuidv7(), turn_id: z.uuidv7() });

test.describe.serial(`prime fleet ${fixture.name}`, { tag: POST_DEPLOY_TAG }, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  const made: string[] = [];
  let named: { id: string; turnId: string } | null = null;
  let typed: { id: string; message: string; token: string } | null = null;

  test.afterAll(async () => {
    for (const fleetId of made) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
  });

  test(proof(0), async () => {
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    const token = uniqueTag();
    const message = tokenMessage(fixture.first_message, token);
    const created = await observed(JOURNEY_LEG.install, () => createFixtureFleet(PRIME_PERSON, workspaceId, { name: fixture.name, message }));
    made.push(created.fleet.id);
    named = { id: created.fleet.id, turnId: created.turnId };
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

  test(proof(1), async ({ page }) => {
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const message = tokenMessage(fixture.first_message, token);
    const fleetId = await createFleetViaUI(page, workspaceId, message);
    made.push(fleetId);
    typed = { id: fleetId, message, token };
    await markDocument(page);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({ timeout: ANSWER_TIMEOUT_MS });
    expect(await documentIsMarked(page)).toBe(true);
    await expect(page).toHaveURL(workspaceHref(workspaceId, `fleets/${fleetId}`));
    await expectSidebarFleetState(page, fleetId, STATUS_ACTIVE);
  });

  test(proof(2), async ({ page }) => {
    if (typed === null) throw new Error("browser made no fleet; nothing to compare");
    const browser = FleetDetailSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${typed.id}`));
    expect(browser.status).toBe(STATUS_ACTIVE);
    const browserTurn = await awaitTerminalTurn(workspaceId, typed.id);
    assertPassed(classifyTerminalTurn(browserTurn));
    expect(messageOf(browserTurn)).toBe(typed.message);
    expect(browserTurn.response_text).toContain(probeReply(typed.token));

    const token = uniqueTag();
    const name = `${fixture.name}-${token}`;
    const { result, model } = await createFromCommandLine(workspaceId, name, tokenMessage(fixture.first_message, token));
    expect(result.code, result.stdout + result.stderr).toBe(0);
    const answer = createdSchema.parse(JSON.parse(result.stdout));
    made.push(answer.fleet_id);
    const fleet = FleetDetailSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${answer.fleet_id}`));
    expect(fleet).toMatchObject({ name, status: STATUS_ACTIVE, model_ref: model });
    const answered = await awaitTerminalTurn(workspaceId, answer.fleet_id);
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(token));
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${answer.fleet_id}`));
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  });

  test(proof(3), async ({ page }) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const later = await say(page, workspaceId, named.id, tokenMessage(entry(fixture, fixture.follow_ups, 0, "follow-up"), token));
    assertPassed(classifyTerminalTurn(later));
    expect(later.response_text).toContain(probeReply(token));
    const thread = await threadOf(workspaceId, named.id);
    expect(thread.map((turn) => turn.turn_id)).toEqual([later.turn_id, named.turnId]);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  });

  test(proof(4), async ({ page }) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${named.id}`));
    const environment = page.locator("details", { has: page.locator("summary", { hasText: "Environment" }) });
    await expect(environment).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    if ((await environment.getAttribute("open")) === null) {
      await environment.locator(":scope > summary").click();
    }
    const allowAll = page.getByRole("switch", { name: "Allow all public internet access" });
    if (!(await allowAll.isChecked())) await allowAll.click();
    await expect(allowAll).toBeChecked({ timeout: RENDER_TIMEOUT_MS });
    const question = `${entry(fixture, fixture.follow_ups, 1, "research question")} Search for IANA example domains RFC 2606, call web_search once, then call web_fetch on the first URL returned by web_search (using https:// if the search result uses http://), and answer from that page alone without fetching another page.`;
    const turn = await say(page, workspaceId, named.id, question);
    assertPassed(classifyTerminalTurn(turn));
    const localStub = Boolean(process.env.LOCAL_ACCEPTANCE_STATE);
    const { top, fetchedUrl, expectedSources } = verifyResearchWebCalls(turn.tool_calls?.calls ?? [], localStub);
    await expectAnswerAndSources(page, question, [top, fetchedUrl], expectedSources);
    if (localStub) {
      const rows = webReservations(workspaceId, named.id, turn.turn_id);
      expect(rows.map(({ vendor, operation, call_count }) => [vendor, operation, call_count])).toEqual([["parallel", "extract", 1], ["parallel", "search", 1]]);
    }
    await page.reload();
    await expectAnswerAndSources(page, question, [top, fetchedUrl], expectedSources);
  });

  test(proof(5), async ({ page }) => {
    if (named === null) throw new Error("first message made no fleet");
    const pdfBytes = readFileSync(path.join(FIXTURE_FILES_DIR, "sample.pdf"));
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspaceId, `fleets/${named.id}`));
    const composer = page.getByRole("form", { name: "Chat composer" });
    const chooser = page.waitForEvent("filechooser");
    await composer.getByRole("button", { name: "Attach files" }).click();
    await (await chooser).setFiles({ name: "q3.pdf", mimeType: "application/pdf", buffer: pdfBytes });
    const question = entry(fixture, fixture.follow_ups, 2, "file question");
    await composer.getByRole("textbox").fill(question);
    const fleetId = named.id;
    const [sent] = await Promise.all([
      page.waitForResponse((reply) => reply.request().method() === "POST" && isSteerMessagesPathname(new URL(reply.url()).pathname, workspaceId, fleetId)),
      composer.getByRole("button", { name: "Send", exact: true }).click(),
    ]);
    expect(sent.status(), `the fleet accepted the file message: ${await sent.text()}`).toBe(202);
    const receipt = Accepted.parse(await sent.json());
    const turn = await awaitTerminalTurn(workspaceId, named.id, receipt);
    assertPassed(classifyTerminalTurn(turn));
    expect(turn.uploads).toEqual([expect.objectContaining({ name: "q3.pdf", media_type: "application/pdf", size_bytes: pdfBytes.byteLength })]);
    expect(turn.response_text).toContain("73915");
    await page.reload();
    const chip = page.getByRole("log", { name: "Chat" }).locator(".upload-chip").filter({ hasText: "q3.pdf" }).first();
    await expect(chip).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    await expect(chip).toHaveAccessibleName("Save as… q3.pdf");
    await chip.focus();
    await expect(chip.locator(".file-save")).toHaveCSS("opacity", "1");
    const [saved] = await Promise.all([page.waitForEvent("download"), chip.press("Enter")]);
    expect(saved.suggestedFilename()).toBe("q3.pdf");
    expect(readFileSync(await saved.path())).toEqual(pdfBytes);
  });

  test(proof(6), async ({ page }) => {
    if (named === null) throw new Error("first message made no fleet");
    await signInAs(page, PRIME_PERSON);
    const request = entry(fixture, fixture.follow_ups, 3, "browser question");
    const name = "screenshot.png";
    const browserTurn = await say(page, workspaceId, named.id, `${request} Give me the original screenshot as a downloadable PNG named ${name}.`);
    assertPassed(classifyTerminalTurn(browserTurn));
    const calls = browserTurn.tool_calls?.calls ?? [];
    const opened = calls.findIndex((call) => call.name === "browser_open" && call.status === "succeeded");
    const clicked = calls.findIndex((call) => call.name === "browser" && call.status === "succeeded" && call.arguments.action === "click");
    const shot = calls.findLastIndex((call) => call.name === "screenshot" && call.status === "succeeded");
    expect(opened).toBeGreaterThanOrEqual(0);
    expect(clicked).toBeGreaterThan(opened);
    expect(shot).toBeGreaterThan(clicked);
    expect(calls[clicked]?.sources).toContainEqual({ url: DESTINATION, title: TITLE });
    expect(browserTurn.response_text).toContain(TITLE);
    // The turn can finish before its files arrive. Wait for Chat to enable the
    // download, then read the delivered metadata for the exact link it rendered.
    const turnId = browserTurn.turn_id;
    const fleetId = named.id;
    await page.reload();
    const link = page.getByRole("log", { name: "Chat" })
      .getByRole("link", { name: `Save as… ${name}`, exact: true })
      .and(page.locator(`a[href*="/turns/${turnId}/artifacts/"]`));
    await expect(link, "The browser reply must offer its PNG for download").toBeVisible({ timeout: ANSWER_TIMEOUT_MS });
    const href = await link.getAttribute("href");
    const delivered = await readTerminalTurn(PRIME_PERSON, workspaceId, fleetId, { turn_id: turnId });
    const file = ArtifactSchema.array().parse(delivered?.artifacts).find(item =>
      href === "/live" + artifactPath({ workspaceId, fleetId, turnId, artifactId: item.id }));
    if (!file?.available) throw new Error("The PNG link must match an available file on the browser turn");
    expect(path.posix.basename(file.reference)).toBe(name);
    expect(calls[shot]?.output_head).toContain(`(${file.size_bytes} bytes, image/png)`);
    const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
    expect(download.suggestedFilename()).toBe(name);
    const bytes = readFileSync(await download.path());
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    await test.info().attach("screenshot-integrity", {
      contentType: "application/json",
      body: JSON.stringify({ expected: { size: file.size_bytes, sha256: file.sha256 }, downloaded: { size: bytes.length, sha256 } }),
    });
    expect(bytes.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");
    expect(bytes.length).toBe(file.size_bytes);
    expect(sha256).toBe(file.sha256);

    assertPassed(classifyTerminalTurn(await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 4, "initial fact"))));
    assertPassed(classifyTerminalTurn(await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 5, "updated fact"))));
    const recalled = await say(page, workspaceId, named.id, entry(fixture, fixture.follow_ups, 6, "memory recall"));
    assertPassed(classifyTerminalTurn(recalled));
    expect(recalled.response_text).toMatch(/eu-west/i);
  });
});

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
      await client.post(`/v1/workspaces/${workspaceId}/secrets`, { name: secretName, kind: "provider_key", data: { provider: "blazeinfer", api_key: apiKey } });
      modelRef = z.object({ id: z.uuid() }).parse(await client.post<unknown>("/v1/tenants/me/models", {
        workspace_id: workspaceId, model_id: BLAZE_MODEL_ID, secret_ref: secretName,
      })).id;
      const created = await createFixtureFleet(PRIME_PERSON, workspaceId, {
        name: `${fixture.name}-files-${uniqueTag()}`, message: "Answer every question strictly from the attached file contents.", modelRef,
      });
      expect(created.fleet.model_ref).toBe(modelRef);
      fleetId = created.fleet.id;
      assertPassed(classifyTerminalTurn(await awaitTerminalTurn(workspaceId, fleetId, { turn_id: created.turnId })));
    });

    test.afterAll(async () => {
      const client = clientFor(PRIME_PERSON);
      if (fleetId) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
      if (modelRef) await client.delete(`/v1/tenants/me/models/${modelRef}`).catch(() => undefined);
      if (secretName) await client.delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(secretName)}`).catch(() => undefined);
    });

    for (const fileCase of fixture.file_cases ?? []) {
      const label = "file" in fileCase ? fileCase.file : "generated-9mib.jpg";
      test(`answers from ${label} on ${BLAZE_MODEL_ID}`, async ({ page }) => {
        const buffer = "file" in fileCase ? readFileSync(path.join(FIXTURE_FILES_DIR, fileCase.file)) : await renderLargePhoto(page, fileCase.answer);
        if (!("file" in fileCase)) { expect(buffer.byteLength).toBeGreaterThan(8 * 1024 * 1024); expect(buffer.byteLength).toBeLessThanOrEqual(20 * 1024 * 1024); }
        const form = new FormData();
        form.append("request", new Blob([JSON.stringify({ message: fileCase.question, operation_id: uuidv7() })], { type: "application/json" }));
        form.append("file", new Blob([new Uint8Array(buffer)], { type: "application/octet-stream" }), label);
        const turn = await awaitTerminalTurn(workspaceId, fleetId, await postMultipartTurn(workspaceId, fleetId, form));
        assertPassed(classifyTerminalTurn(turn));
        expect(turn.response_text).toContain(fileCase.answer);
      });
    }
  });
}
