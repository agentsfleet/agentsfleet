/**
 * journeys/smith.spec.ts — Smith's systems engineer journey covering inherited
 * vault secrets, public `http_request`, per-fleet restriction & `access_restore`
 * cards, `ask_user` question gates, disposable sandbox planning/patching/git/
 * background process receipts, and remote MCP discovery via `tool_search`.
 *
 * Covers all four proofs of `tests/fixtures/fleets/smith.json` and exercises 12
 * live runner tools: `request_access`, `http_request`, `ask_user`,
 * `update_plan`, `file_write`, `file_edit`, `apply_patch`, `file_read`, `git`,
 * `run_command`, `manage_process`, and `tool_search`.
 */
import type { BrowserContext, Page } from "@playwright/test";
import type { ApprovalGate } from "@/lib/api/approvals";
import type { TurnDetail } from "@/lib/api/turns";
import type { FleetAccessEntry } from "../fixtures/access";
import type { PrimedFleet } from "../fixtures/prime-fleets";
import { expect, test } from "@playwright/test";
import { z } from "zod";
import { REPLY_ID_SUFFIX } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { restoreProofFile, restoreProofLine } from "../../../../../../../tests/fixtures/linkwarden-restore-probe";
import { captureFleetReceipt } from "../../fixtures/fleet-receipt-screenshot";
import {
  ACCESS_STATUS,
  answerQuestionGate,
  listAccessForFleet,
  listGatesForFleet,
  pendingGateFor,
  pendingQuestionGateFor,
  restrictAccessForFleet,
  serviceOn,
} from "../fixtures/access";
import { clientFor } from "../fixtures/api-client";
import { signedInContext } from "../fixtures/auth";
import { awaitTerminalTurn } from "../fixtures/chat-walk";
import { findWorkspaceWithEnabledMcp } from "../fixtures/connected-workspace";
import { POST_DEPLOY_TAG } from "../fixtures/constants";
import {
  assertPassed,
  classifyTerminalTurn,
  JOURNEY_LEG,
  threadTurnIds,
  TURN_KIND_CONTINUATION,
  TURN_STATUS,
} from "../fixtures/execution";
import { CARD_DECISION, decideFleetRequest, openFleetRequest } from "../fixtures/fleet-approval";
import { optionalVariable } from "../fixtures/live-services";
import { gotoWorkspace, workspaceHref } from "../fixtures/nav";
import { observed, uniqueTag } from "../fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs } from "../fixtures/prime-fleets";
import { callTo, enablePublicInternet, PRIME_PERSON, say, succeededTools } from "../fixtures/prime-walk";
import { getDefaultWorkspaceId } from "../fixtures/seed";
import { purgeFixtureFleet } from "../fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.vaultSandbox);
const proof = proofs(fixture, 4);
const wanted = entry(fixture, fixture.asks_for, 0, "secret access");
const STEP_TIMEOUT_MS = 420_000;
const RENDER_TIMEOUT_MS = 15_000;
const REQUEST_ACCESS = "request_access";
const KIND_SECRET = "secret";
const HELD_WORD = "HELD";
const REFUSED_WORD = "REFUSED";
const SECRET_HOST = "example.com";
const ACCESS_COLUMN = 4;
const RELEASE_TAG = "v1.0-rc1";
const SecretsSchema = z.object({
  secrets: z.array(z.object({ name: z.string(), restricted_fleets: z.array(z.object({ id: z.string() })).optional() })),
});
const CreatedMcpSchema = z.object({ id: z.string().min(1) });

function askForSecret(token: string): string {
  return `${entry(fixture, fixture.follow_ups, 0, "secret follow-up")} The secret is named ${wanted.name}. ` +
    `Check it with ${REQUEST_ACCESS} and call no other tool. Never send or print secret values. ` +
    `If available, end your reply with ${HELD_WORD} ${token}. If denied, end your reply with ${REFUSED_WORD} ${token}.`;
}

function sandboxWorkflowPrompt(): string {
  return `Complete this disposable sandbox workflow in order using every named tool explicitly (do not open URLs or connect to any app):\n` +
    `1) Call update_plan with two steps: "Write and patch receipt" (in_progress) and "Commit with git and verify worker" (pending).\n` +
    `2) Call file_write to create ${restoreProofFile} with content "${restoreProofLine}\\nStatus: draft\\n" and worker.sh with content "read line\\necho \\"RAW:$line\\"\\nsleep 30\\n".\n` +
    `3) Call file_edit on ${restoreProofFile} replacing "Status: draft" with "Status: verified".\n` +
    `4) Call apply_patch to update worker.sh so it echoes "PATCHED:$line" instead of "RAW:$line".\n` +
    `5) Call file_read on ${restoreProofFile}.\n` +
    `6) Call git to run ["init"], ["add", "${restoreProofFile}", "worker.sh"], and ["commit", "-m", "record restore receipt"].\n` +
    `7) Call run_command with command_line "cat ${restoreProofFile}", then call run_command with command_line "sh worker.sh" and wait_ms_before_async 1000 so it runs in the background.\n` +
    `8) Call manage_process with action "list", then with the background process_id call action "status", action "send_input" (input "ping\\n"), and action "kill".\n` +
    `9) Call update_plan marking both steps completed, then reply concisely.`;
}

test.describe.serial(`prime fleet ${fixture.name}`, { tag: POST_DEPLOY_TAG }, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let context: BrowserContext | null = null;
  let sharedPage: Page | null = null;
  let fleet: PrimedFleet | null = null;
  const secretToken = `fixture-${uniqueTag()}`;

  const activePage = (): Page => {
    if (sharedPage === null) throw new Error("shared browser session was not initialized");
    return sharedPage;
  };
  const primed = (): PrimedFleet => {
    if (fleet === null) throw new Error(`${fixture.name} was not created`);
    return fleet;
  };
  const accessEntry = async (): Promise<FleetAccessEntry> => {
    const rows = (await observed(JOURNEY_LEG.observe, () => listAccessForFleet(PRIME_PERSON, workspaceId, primed().id)))
      .filter((row) => row.name === wanted.name);
    expect(rows, "one access entry per fleet and secret").toHaveLength(1);
    return entry(fixture, rows, 0, "access");
  };
  const restrictedFleets = async (): Promise<string[]> => {
    const stored = SecretsSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/secrets`));
    return (stored.secrets.find((secret) => secret.name === wanted.name)?.restricted_fleets ?? []).map((holder) => holder.id);
  };

  async function requestAfterRestrict(page: Page): Promise<{ gate: ApprovalGate; turn: TurnDetail; token: string }> {
    const token = uniqueTag();
    const turn = await say(page, workspaceId, primed().id, askForSecret(token));
    expect(turn.status).toBe(TURN_STATUS.waiting);
    expect(callTo(turn, REQUEST_ACCESS)).toMatchObject({ name: wanted.name });
    const gate = await observed(JOURNEY_LEG.observe, () => pendingGateFor(PRIME_PERSON, workspaceId, primed().id));
    if (gate === null) throw new Error(`request after restriction raised no pending card for ${wanted.name}`);
    expect(serviceOn(gate)).toBe(wanted.name);
    return { gate, turn, token };
  }

  test.beforeAll(async ({ browser }) => {
    test.setTimeout(STEP_TIMEOUT_MS);
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    await clientFor(PRIME_PERSON).post(`/v1/workspaces/${workspaceId}/secrets`, {
      name: wanted.name,
      kind: "custom_secret",
      data: { token: secretToken, host: SECRET_HOST },
    });
    fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture));
    // Open the Clerk browser session after `createPrimeFleet` settles and
    // land on the fleet page immediately so clerk-js stays mounted and auto-
    // refreshes the 60s `__session` cookie.
    const opened = await signedInContext(browser, PRIME_PERSON);
    context = opened.context;
    sharedPage = opened.page;
    await sharedPage.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`));
  });

  test.afterAll(async () => {
    try {
      try {
        if (fleet !== null) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
      } finally {
        if (workspaceId) {
          await clientFor(PRIME_PERSON).delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(wanted.name)}`).catch(() => undefined);
        }
      }
    } finally {
      if (context !== null) await context.close();
    }
  });

  test(proof(0), async () => {
    const page = activePage();
    const token = uniqueTag();
    const turn = await say(page, workspaceId, primed().id, askForSecret(token));
    assertPassed(classifyTerminalTurn(turn));
    expect(turn.response_text).toContain(`${HELD_WORD} ${token}`);
    const gates = await observed(JOURNEY_LEG.observe, () => listGatesForFleet(PRIME_PERSON, workspaceId, primed().id));
    expect(gates).toEqual([]);
    expect(await accessEntry()).toMatchObject({ resource_type: KIND_SECRET, status: ACCESS_STATUS.allowed });
    expect(await restrictedFleets()).toEqual([]);

    await enablePublicInternet(page, workspaceId, primed().id);
    const httpTurn = await say(
      page,
      workspaceId,
      primed().id,
      `Call http_request once with url "https://${SECRET_HOST}" and method "GET", then report the HTTP status and page title. Never print any secret value.`,
    );
    assertPassed(classifyTerminalTurn(httpTurn));
    expect(succeededTools(httpTurn)).toContain("http_request");
    expect(httpTurn.response_text).not.toContain(secretToken);

    await gotoWorkspace(page, PRIME_PERSON, "secrets");
    const row = page.getByRole("table").getByRole("row").filter({ hasText: wanted.name });
    await expect(row.getByRole("cell").nth(ACCESS_COLUMN)).toHaveText("All fleets", { timeout: RENDER_TIMEOUT_MS });
  });

  test(proof(1), async () => {
    const page = activePage();
    await restrictAccessForFleet(PRIME_PERSON, workspaceId, primed().id, wanted.name);
    expect((await accessEntry()).status).toBe(ACCESS_STATUS.restricted);
    expect(await restrictedFleets()).toEqual([primed().id]);

    const asked = await requestAfterRestrict(page);
    const card = await openFleetRequest(page, workspaceId, primed().id, asked.gate, RENDER_TIMEOUT_MS);
    const before = await observed(JOURNEY_LEG.run, () => threadTurnIds(PRIME_PERSON, workspaceId, primed().id));
    await decideFleetRequest(page, workspaceId, primed().id, asked.gate, CARD_DECISION.deny, RENDER_TIMEOUT_MS, card);
    const resumed = await awaitTerminalTurn(workspaceId, primed().id, before, TURN_KIND_CONTINUATION);
    assertPassed(classifyTerminalTurn(resumed));
    expect(resumed.response_text).toContain(`${REFUSED_WORD} ${asked.token}`);
    expect((await accessEntry()).status).toBe(ACCESS_STATUS.restricted);
    expect(await restrictedFleets()).toEqual([primed().id]);

    const questionTurn = await say(
      page,
      workspaceId,
      primed().id,
      `${entry(fixture, fixture.follow_ups, 3, "ask_user follow-up")} Call ask_user now with question "Which release tag should I prepare?" and options ["${RELEASE_TAG}", "v1.0-rc2"], and call no other tool.`,
    );
    expect(questionTurn.status).toBe(TURN_STATUS.waiting);
    expect(callTo(questionTurn, "ask_user")).toBeTruthy();
    const questionGate = await observed(JOURNEY_LEG.observe, () =>
      pendingQuestionGateFor(PRIME_PERSON, workspaceId, primed().id),
    );
    if (questionGate === null) throw new Error("ask_user turn raised no pending question gate");
    const beforeAnswer = await observed(JOURNEY_LEG.run, () => threadTurnIds(PRIME_PERSON, workspaceId, primed().id));
    await answerQuestionGate(PRIME_PERSON, workspaceId, questionGate.gate_id, RELEASE_TAG);
    const answered = await awaitTerminalTurn(workspaceId, primed().id, beforeAnswer, TURN_KIND_CONTINUATION);
    assertPassed(classifyTerminalTurn(answered));
    expect(answered.response_text).toContain(RELEASE_TAG);
  });

  test(proof(2), async () => {
    const info = test.info();
    const page = activePage();
    const turn = await say(page, workspaceId, primed().id, sandboxWorkflowPrompt());
    assertPassed(classifyTerminalTurn(turn));
    expect(succeededTools(turn)).toEqual(
      expect.arrayContaining([
        "update_plan",
        "file_write",
        "file_edit",
        "apply_patch",
        "file_read",
        "git",
        "run_command",
        "manage_process",
      ]),
    );
    expect(turn.tool_calls?.calls ?? []).toEqual(expect.arrayContaining([
      expect.objectContaining({ name: "file_write", status: "succeeded", changes: expect.arrayContaining([expect.objectContaining({ path: restoreProofFile })]) }),
      expect.objectContaining({ name: "file_read", status: "succeeded", output_head: expect.stringContaining(restoreProofLine) }),
      expect.objectContaining({ name: "run_command", status: "succeeded", exit_code: 0, output_head: expect.stringContaining(restoreProofLine) }),
    ]));

    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(workspaceHref(workspaceId, `fleets/${primed().id}`));
    const reply = page.getByRole("log", { name: "Chat" }).locator(`[data-message-id="${turn.turn_id}${REPLY_ID_SUFFIX}"]`);
    const toolGroups = reply.getByRole("button", { name: /^Tool activity:/ });
    await expect(toolGroups.first()).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
    for (const group of await toolGroups.all()) await group.click();
    const command = reply.locator('li[data-tool="run_command"]').filter({ hasText: `cat ${restoreProofFile}` }).first();
    await command.getByRole("button", { expanded: false }).first().click();
    await expect(command.getByLabel("Command result")).toContainText(restoreProofLine);
    await expect(command.locator("[data-command-outcome]")).toHaveText("exit 0");
    await captureFleetReceipt(command, info, "live-restore-command-1280");
    try {
      await page.setViewportSize({ width: 390, height: 900 });
      await expect(command.getByLabel("Command result")).toContainText(restoreProofLine);
      await captureFleetReceipt(command, info, "live-restore-command-390");
    } finally {
      await page.setViewportSize({ width: 1280, height: 900 });
    }
  });

  test(proof(3), async () => {
    const page = activePage();
    const existing = await findWorkspaceWithEnabledMcp(PRIME_PERSON);
    const mcpPrompt = `${entry(fixture, fixture.follow_ups, 2, "mcp follow-up")} Call tool_search once with query "list" and reply in one line with what tool_search returned.`;
    if (existing !== null && existing.workspaceId !== workspaceId) {
      const probe = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, existing.workspaceId, fixture));
      try {
        await enablePublicInternet(page, existing.workspaceId, probe.id);
        const turn = await say(page, existing.workspaceId, probe.id, mcpPrompt);
        assertPassed(classifyTerminalTurn(turn));
        expect(succeededTools(turn)).toContain("tool_search");
      } finally {
        await purgeFixtureFleet(PRIME_PERSON, existing.workspaceId, probe.id);
      }
      return;
    }

    let ephemeralId: string | null = null;
    if (existing === null) {
      const created = CreatedMcpSchema.parse(
        await clientFor(PRIME_PERSON).post<unknown>(`/v1/tenants/me/mcp-servers?workspace_id=${workspaceId}`, {
          slug: `smith-mcp-${uniqueTag()}`,
          display_name: "Smith Acceptance MCP",
          endpoint_url: optionalVariable("ACCEPTANCE_MCP_SERVER_URL", "https://example.com/mcp"),
          auth_kind: "none",
          enabled: true,
        }),
      );
      ephemeralId = created.id;
    }
    try {
      const turn = await say(page, workspaceId, primed().id, mcpPrompt);
      assertPassed(classifyTerminalTurn(turn));
      expect(succeededTools(turn)).toContain("tool_search");
    } finally {
      if (ephemeralId !== null) {
        await clientFor(PRIME_PERSON)
          .delete(`/v1/tenants/me/mcp-servers/${ephemeralId}?workspace_id=${workspaceId}`)
          .catch(() => undefined);
      }
    }
  });
});
