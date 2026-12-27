/**
 * journeys/scout.spec.ts — Scout's research analyst journey across chat streaming,
 * public web search/fetch, PDF & vision image uploads, interactive browser +
 * downloadable screenshot.png, subagent delegation, and semantic memory.
 *
 * Covers all five proofs of `tests/fixtures/fleets/scout.json` and exercises 14
 * live runner tools: `web_search`, `web_fetch`, `image`, `browser_open`,
 * `browser`, `screenshot`, `define_subagent`, `invoke_subagent`,
 * `send_message`, `manage_subagents`, `memory_store`, `memory_list`,
 * `memory_forget`, and `memory_recall`.
 */
import type { BrowserContext, Page } from "@playwright/test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import * as path from "node:path";
import { expect, test } from "@playwright/test";
import { v7 as uuidv7 } from "uuid";
import { z } from "zod";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { isSteerMessagesPathname } from "@/lib/api/fleets-types";
import { artifactPath, ArtifactSchema } from "@/lib/api/turn-download";
import { fixtureSubject, signedInContext } from "../fixtures/auth";
import { clientFor } from "../fixtures/api-client";
import { Accepted, awaitTerminalTurn } from "../fixtures/chat-walk";
import { POST_DEPLOY_TAG } from "../fixtures/constants";
import { assertPassed, classifyTerminalTurn, readTerminalTurn, TURN_KIND_CHAT } from "../fixtures/execution";
import { createFixtureFleet } from "../fixtures/fleet-create";
import { expectSidebarFleetState } from "../fixtures/lifecycle";
import { workspaceHref } from "../fixtures/nav";
import { createFleetViaUI } from "../fixtures/new-fleet";
import { uniqueTag } from "../fixtures/observation";
import { entry, PRIME_FLEET, primeFleet, proofs } from "../fixtures/prime-fleets";
import {
  enablePublicInternet,
  messageOf,
  PRIME_PERSON,
  say,
  succeededTools,
  threadOf,
} from "../fixtures/prime-walk";
import { probeReply, tokenMessage } from "../fixtures/probe";
import {
  ANSWER_TIMEOUT_MS,
  expectAnswerAndSources,
  FIXTURE_FILES_DIR,
  postMultipartTurn,
  RENDER_TIMEOUT_MS,
  renderLargePhoto,
  verifyResearchWebCalls,
  webReservations,
} from "../fixtures/research-chat";
import { getDefaultWorkspaceId } from "../fixtures/seed";
import { documentIsMarked, markDocument } from "../fixtures/soft-navigation";
import { purgeFixtureFleet } from "../fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.researchChat);
const proof = proofs(fixture, 5);
const BLAZE_MODEL_ID = "deepseek-ai/deepseek-v4.1-flash-1214";
const STEP_TIMEOUT_MS = 480_000;
const CHAT_LABEL = "Fleet chat";
const STATUS_ACTIVE = "active";
const DESTINATION = "https://www.iana.org/domains/reserved";
const TITLE = "IANA-managed Reserved Domains";

test.describe.serial(`prime fleet ${fixture.name}`, { tag: POST_DEPLOY_TAG }, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let context: BrowserContext | null = null;
  let sharedPage: Page | null = null;
  let createdFleetId: string | null = null;
  let scout: { id: string; turnId: string } | null = null;

  const activePage = (): Page => {
    if (sharedPage === null) throw new Error("shared browser session was not initialized");
    return sharedPage;
  };
  const activeFleet = (): { id: string; turnId: string } => {
    if (scout === null) throw new Error("scout fleet was not created");
    return scout;
  };

  test.beforeAll(async ({ browser }) => {
    test.setTimeout(STEP_TIMEOUT_MS);
    const results = await Promise.allSettled([
      getDefaultWorkspaceId(PRIME_PERSON).then((ws) => {
        workspaceId = ws;
      }),
      signedInContext(browser, PRIME_PERSON).then((opened) => {
        context = opened.context;
        sharedPage = opened.page;
      }),
    ]);
    const failures = results.filter((r): r is PromiseRejectedResult => r.status === "rejected").map((r) => r.reason);
    if (failures.length === 1) throw failures[0];
    if (failures.length > 1) throw new AggregateError(failures, "scout setup failed");
  });

  test.afterAll(async () => {
    try {
      const fleetId = scout?.id ?? createdFleetId;
      if (fleetId !== null) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleetId);
    } finally {
      if (context !== null) await context.close();
    }
  });

  test(proof(0), async () => {
    const page = activePage();
    const token = uniqueTag();
    const message = tokenMessage(fixture.first_message, token);
    const fleetId = await createFleetViaUI(page, workspaceId, message);
    createdFleetId = fleetId;
    await markDocument(page);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(token)).first()).toBeVisible({ timeout: ANSWER_TIMEOUT_MS });
    expect(await documentIsMarked(page)).toBe(true);
    await expect(page).toHaveURL(workspaceHref(workspaceId, `fleets/${fleetId}`));
    await expectSidebarFleetState(page, fleetId, STATUS_ACTIVE);

    const detail = FleetDetailSchema.parse(
      await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/fleets/${fleetId}`),
    );
    expect(detail.status).toBe(STATUS_ACTIVE);
    const thread = await threadOf(workspaceId, fleetId);
    const first = entry(fixture, thread, 0, "first turn");
    scout = { id: fleetId, turnId: first.turn_id };
    expect(first.actor).toBe(`steer:${fixtureSubject(PRIME_PERSON)}`);
    expect(first.event_type).toBe(TURN_KIND_CHAT);
    expect(messageOf(first)).toBe(message);
    const answered = await awaitTerminalTurn(workspaceId, fleetId, { turn_id: first.turn_id });
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(probeReply(token));

    const followToken = uniqueTag();
    const later = await say(page, workspaceId, fleetId, tokenMessage(entry(fixture, fixture.follow_ups, 0, "follow-up"), followToken));
    assertPassed(classifyTerminalTurn(later));
    expect(later.response_text).toContain(probeReply(followToken));
    expect((await threadOf(workspaceId, fleetId)).map((turn) => turn.turn_id)).toEqual([later.turn_id, first.turn_id]);
    await expect(page.getByLabel(CHAT_LABEL).getByText(probeReply(followToken)).first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  });

  test(proof(1), async () => {
    const page = activePage();
    const { id: fleetId } = activeFleet();
    await enablePublicInternet(page, workspaceId, fleetId);
    const question = `${entry(fixture, fixture.follow_ups, 1, "research question")} Search for IANA example domains RFC 2606, call web_search once, then call web_fetch on the first URL returned by web_search (using https:// if the search result uses http://), and answer from that page alone without fetching another page.`;
    const turn = await say(page, workspaceId, fleetId, question);
    assertPassed(classifyTerminalTurn(turn));
    const localStub = Boolean(process.env.LOCAL_ACCEPTANCE_STATE);
    const { top, fetchedUrl, expectedSources } = verifyResearchWebCalls(turn.tool_calls?.calls ?? [], localStub);
    await expectAnswerAndSources(page, question, [top, fetchedUrl], expectedSources);
    if (localStub) {
      const rows = webReservations(workspaceId, fleetId, turn.turn_id);
      expect(rows.map(({ vendor, operation, call_count }) => [vendor, operation, call_count])).toEqual([
        ["parallel", "extract", 1],
        ["parallel", "search", 1],
      ]);
    }
    await page.reload();
    await expectAnswerAndSources(page, question, [top, fetchedUrl], expectedSources);
  });

  test(proof(2), async () => {
    const page = activePage();
    const { id: fleetId } = activeFleet();
    const pdfBytes = readFileSync(path.join(FIXTURE_FILES_DIR, "sample.pdf"));
    const pngBytes = readFileSync(path.join(FIXTURE_FILES_DIR, "sample.png"));
    const composer = page.getByRole("form", { name: "Chat composer" });
    const chooser = page.waitForEvent("filechooser");
    await composer.getByRole("button", { name: "Attach files" }).click();
    await (await chooser).setFiles([
      { name: "q3.pdf", mimeType: "application/pdf", buffer: pdfBytes },
      { name: "badge.png", mimeType: "image/png", buffer: pngBytes },
    ]);
    const question = `${entry(fixture, fixture.follow_ups, 2, "file question")} Also call the image tool explicitly on the uploaded badge.png path under .agentsfleet/uploads/ to verify the 5-digit number in badge.png, then reply with both 5-digit numbers.`;
    await composer.getByRole("textbox").fill(question);
    const [sent] = await Promise.all([
      page.waitForResponse((reply) => reply.request().method() === "POST" && isSteerMessagesPathname(new URL(reply.url()).pathname, workspaceId, fleetId)),
      composer.getByRole("button", { name: "Send", exact: true }).click(),
    ]);
    expect(sent.status(), `the fleet accepted the file message: ${await sent.text()}`).toBe(202);
    const receipt = Accepted.parse(await sent.json());
    const turn = await awaitTerminalTurn(workspaceId, fleetId, receipt);
    assertPassed(classifyTerminalTurn(turn));
    expect(turn.uploads).toEqual(expect.arrayContaining([
      expect.objectContaining({ name: "q3.pdf", media_type: "application/pdf", size_bytes: pdfBytes.byteLength }),
      expect.objectContaining({ name: "badge.png", media_type: "image/png", size_bytes: pngBytes.byteLength }),
    ]));
    expect(succeededTools(turn)).toContain("image");
    expect(turn.response_text).toContain("73915");
    expect(turn.response_text).toContain("48291");

    await page.reload();
    const log = page.getByRole("log", { name: "Chat" });
    const pdfChip = log.locator(".upload-chip").filter({ hasText: "q3.pdf" }).first();
    await expect(pdfChip).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    await expect(pdfChip).toHaveAccessibleName("Save as… q3.pdf");
    const pngChip = log.locator(".upload-chip").filter({ hasText: "badge.png" }).first();
    await expect(pngChip).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    await expect(pngChip).toHaveAccessibleName("Save as… badge.png");
    await pdfChip.focus();
    await expect(pdfChip.locator(".file-save")).toHaveCSS("opacity", "1");
    const [saved] = await Promise.all([page.waitForEvent("download"), pdfChip.press("Enter")]);
    expect(saved.suggestedFilename()).toBe("q3.pdf");
    expect(readFileSync(await saved.path())).toEqual(pdfBytes);
  });

  test(proof(3), async () => {
    const page = activePage();
    const { id: fleetId } = activeFleet();
    const request = entry(fixture, fixture.follow_ups, 3, "browser question");
    const browserTurn = await say(
      page,
      workspaceId,
      fleetId,
      `${request} Give me the screenshot as a downloadable PNG by including [screenshot.png](/workspace/screenshot.png) as a plain Markdown link in your final reply.`,
    );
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

    // Completion can precede file delivery. Match the ready link to its turn and tool receipt.
    const turnId = browserTurn.turn_id;
    await page.reload();
    const link = page.getByRole("log", { name: "Chat" })
      .getByRole("link", { name: "Save as… screenshot.png", exact: true })
      .and(page.locator(`a[href*="/turns/${turnId}/artifacts/"]`));
    await expect(link).toBeVisible({ timeout: ANSWER_TIMEOUT_MS });
    const href = await link.getAttribute("href");
    const delivered = await readTerminalTurn(PRIME_PERSON, workspaceId, fleetId, { turn_id: turnId });
    const file = ArtifactSchema.array().parse(delivered?.artifacts).find((item) =>
      href === `/live${artifactPath({ workspaceId, fleetId, turnId, artifactId: item.id })}`);
    if (!file?.available) throw new Error("The browser turn did not publish the requested PNG");
    expect(path.posix.basename(file.reference)).toBe("screenshot.png");
    expect(calls[shot]?.output_head).toContain(`(${file.size_bytes} bytes, image/png)`);
    const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
    expect(download.suggestedFilename()).toBe("screenshot.png");
    const bytes = readFileSync(await download.path());
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    await test.info().attach("screenshot-integrity", {
      contentType: "application/json",
      body: JSON.stringify({ expected: { size: file.size_bytes, sha256: file.sha256 }, downloaded: { size: bytes.length, sha256 } }),
    });
    expect(bytes.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");
    expect(bytes.length).toBe(file.size_bytes);
    expect(sha256).toBe(file.sha256);
  });

  test(proof(4), async () => {
    const page = activePage();
    const { id: fleetId } = activeFleet();
    // Run memory turns before subagent delegation so a fast child rollup
    // (`SubagentMsg`) cannot fold a subsequent chat steer and drop `tool_calls`.
    const seedMemory = await say(
      page,
      workspaceId,
      fleetId,
      `${entry(fixture, fixture.follow_ups, 4, "initial fact")} Call memory_store twice: ` +
        `key "staging-region" with content "us-east" (category "fact", visibility "private") and ` +
        `key "temp-draft" with content "remove-me" (category "note", visibility "private"). Confirm briefly.`,
    );
    assertPassed(classifyTerminalTurn(seedMemory));
    expect(succeededTools(seedMemory)).toContain("memory_store");

    const lifecycleMemory = await say(
      page,
      workspaceId,
      fleetId,
      `${entry(fixture, fixture.follow_ups, 5, "updated fact")} ${entry(fixture, fixture.follow_ups, 6, "memory recall")} ` +
        `Call these four tools explicitly: ` +
        `1) memory_store with key "staging-region", content "eu-west", category "fact", visibility "private"; ` +
        `2) memory_list to audit stored keys; ` +
        `3) memory_forget with key "temp-draft"; ` +
        `4) memory_recall with query "staging deployment region". Reply with the current staging region.`,
    );
    assertPassed(classifyTerminalTurn(lifecycleMemory));
    expect(succeededTools(lifecycleMemory)).toEqual(
      expect.arrayContaining(["memory_store", "memory_list", "memory_forget", "memory_recall"]),
    );
    expect(lifecycleMemory.response_text).toMatch(/eu-west/i);

    const subagentToken = uniqueTag();
    const subagentTurn = await say(
      page,
      workspaceId,
      fleetId,
      `Run a focused subagent check in one turn: ` +
        `1) call define_subagent with name "fact_checker", description "Verifies a short token", and system_prompt "Reply concisely with any token asked."; ` +
        `2) call invoke_subagent with type_name "fact_checker", role "Fact Checker", and prompt "Verify token ${subagentToken}"; ` +
        `3) call send_message to the returned conversation_id with message "Confirm token ${subagentToken}"; ` +
        `4) call manage_subagents with action "list" and then call manage_subagents with action "kill_all" to clean up. Reply with one short summary.`,
    );
    assertPassed(classifyTerminalTurn(subagentTurn));
    expect(succeededTools(subagentTurn)).toEqual(
      expect.arrayContaining(["define_subagent", "invoke_subagent", "send_message", "manage_subagents"]),
    );
  });
});

if (process.env.LOCAL_ACCEPTANCE_STATE || process.env.BLAZE_API_KEY) {
  test.describe.serial(`${fixture.name} file_cases on blazeinfer open-weight model`, () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    let workspaceId = "", secretName = "", modelRef = "", fleetId = "";

    test.beforeAll(async () => {
      const apiKey = process.env.BLAZE_API_KEY;
      if (!apiKey) throw new Error(`BLAZE_API_KEY is required for ${fixture.name} file_cases`);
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
