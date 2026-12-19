/**
 * prime-vault-sandbox.spec.ts — vault secret consent/revocation and disposable sandbox receipts.
 *
 * Covers the four proofs of `tests/fixtures/fleets/vault-sandbox.json`:
 * workspace secret access auto-approves on first use by connection consent
 * (`connection:<secret>`), explicit revocation moves the grant to `revoked` so
 * a repeat request pauses on human consent (and Deny resumes without it),
 * disposable sandbox `file_write`/`file_read`/`run_command` receipts render inline,
 * and the complete tool catalog replays against Fleet chat.
 */
import { expect, test, type Page } from "@playwright/test";
import { z } from "zod";
import { APPROVAL_STATUS } from "@/lib/api/approvals-types";
import type { ApprovalGate } from "@/lib/api/approvals";
import type { TurnDetail } from "@/lib/api/turns";
import { REPLY_ID_SUFFIX } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { restoreProofFile, restoreProofLine } from "../../../../../../tests/fixtures/linkwarden-restore-probe";
import { test as replay } from "../fixtures/chat-probe";
import { captureFleetReceipt } from "../fixtures/fleet-receipt-screenshot";
import { verifyFleetToolVisuals } from "../fixtures/fleet-tool-visuals";
import { signInAs } from "./fixtures/auth";
import { clientFor } from "./fixtures/api-client";
import { awaitTerminalTurn } from "./fixtures/chat-walk";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn, JOURNEY_LEG, threadTurnIds, TURN_KIND_CONTINUATION, TURN_STATUS } from "./fixtures/execution";
import { CARD_DECISION, decideFleetRequest, openFleetRequest } from "./fixtures/fleet-approval";
import { GRANT_STATUS, listGatesForFleet, listGrantsForFleet, pendingGateFor, serviceOn, type IntegrationGrant } from "./fixtures/grants";
import { gotoWorkspace, workspaceHref } from "./fixtures/nav";
import { observed, uniqueTag } from "./fixtures/observation";
import { createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs, type PrimedFleet } from "./fixtures/prime-fleets";
import { callTo, PRIME_PERSON, say } from "./fixtures/prime-walk";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { purgeFixtureFleet } from "./fixtures/teardown";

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
const CONNECTION_RESOLVER = `connection:${wanted.name}`;
const SecretsSchema = z.object({secrets: z.array(z.object({name: z.string(), available_to: z.array(z.object({id: z.string()})).optional()}))});

function askForSecret(token: string): string {
  return `${entry(fixture, fixture.follow_ups, 0, "secret follow-up")} The secret is named ${wanted.name}. Ask for it with ${REQUEST_ACCESS} and call no other tool. ` +
    "A secret the workspace approved is one you hold; send it nowhere. " +
    `If approved, end your reply with ${HELD_WORD} ${token}. If denied, end your reply with ${REFUSED_WORD} ${token}.`;
}

test.describe.serial(`prime fleet ${fixture.name}`, {tag: POST_DEPLOY_TAG}, () => {
  test.setTimeout(STEP_TIMEOUT_MS);
  let workspaceId = "";
  let fleet: PrimedFleet | null = null;

  const primed = (): PrimedFleet => {
    if (fleet === null) throw new Error(`${fixture.name} was not created`);
    return fleet;
  };
  const grant = async (): Promise<IntegrationGrant> => {
    const rows = (await observed(JOURNEY_LEG.observe, () => listGrantsForFleet(PRIME_PERSON, workspaceId, primed().id)))
      .filter((row) => row.name === wanted.name);
    expect(rows, "one grant row per fleet and secret").toHaveLength(1);
    return entry(fixture, rows, 0, "grant");
  };
  const holders = async (): Promise<string[]> => {
    const stored = SecretsSchema.parse(await clientFor(PRIME_PERSON).get<unknown>(`/v1/workspaces/${workspaceId}/secrets`));
    return (stored.secrets.find((secret) => secret.name === wanted.name)?.available_to ?? []).map((holder) => holder.id);
  };

  async function requestAfterRevoke(page: Page): Promise<{gate: ApprovalGate; turn: TurnDetail; token: string}> {
    const token = uniqueTag();
    const turn = await say(page, workspaceId, primed().id, askForSecret(token));
    expect(turn.status).toBe(TURN_STATUS.waiting);
    expect(callTo(turn, REQUEST_ACCESS)).toMatchObject({name: wanted.name});
    const gate = await observed(JOURNEY_LEG.observe, () => pendingGateFor(PRIME_PERSON, workspaceId, primed().id));
    if (gate === null) throw new Error(`re-request after revoke raised no pending card for ${wanted.name}`);
    expect(serviceOn(gate)).toBe(wanted.name);
    return {gate, turn, token};
  }

  test.beforeAll(async () => {
    test.setTimeout(STEP_TIMEOUT_MS);
    workspaceId = await getDefaultWorkspaceId(PRIME_PERSON);
    await clientFor(PRIME_PERSON).post(`/v1/workspaces/${workspaceId}/secrets`,
      {name: wanted.name, kind: "custom_secret", data: {token: `fixture-${uniqueTag()}`, host: SECRET_HOST}});
    fleet = await observed(JOURNEY_LEG.install, () => createPrimeFleet(PRIME_PERSON, workspaceId, fixture));
  });

  test.afterAll(async () => {
    if (fleet) await purgeFixtureFleet(PRIME_PERSON, workspaceId, fleet.id);
    await clientFor(PRIME_PERSON).delete(`/v1/workspaces/${workspaceId}/secrets/${encodeURIComponent(wanted.name)}`).catch(() => undefined);
  });

  test(proof(0), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const token = uniqueTag();
    const before = await observed(JOURNEY_LEG.run, () => threadTurnIds(PRIME_PERSON, workspaceId, primed().id));
    const asking = await say(page, workspaceId, primed().id, askForSecret(token));
    expect(callTo(asking, REQUEST_ACCESS)).toMatchObject({name: wanted.name});
    const resumed = await awaitTerminalTurn(workspaceId, primed().id, new Set([...before, asking.turn_id]), TURN_KIND_CONTINUATION);
    assertPassed(classifyTerminalTurn(resumed));
    expect(resumed.resumes_turn_id).toBe(asking.turn_id);
    expect(resumed.response_text).toContain(`${HELD_WORD} ${token}`);
    const gates = await observed(JOURNEY_LEG.observe, () => listGatesForFleet(PRIME_PERSON, workspaceId, primed().id));
    expect(gates.map((gate) => [gate.status, gate.resolved_by])).toEqual([[APPROVAL_STATUS.APPROVED, CONNECTION_RESOLVER]]);
    expect(await grant()).toMatchObject({kind: KIND_SECRET, status: GRANT_STATUS.approved});
    expect(await holders()).toEqual([primed().id]);
    await gotoWorkspace(page, PRIME_PERSON, "secrets");
    const row = page.getByRole("table").getByRole("row").filter({hasText: wanted.name});
    await expect(row.getByRole("cell").nth(ACCESS_COLUMN)).toHaveText(primed().name, {timeout: RENDER_TIMEOUT_MS});
  });

  test(proof(1), async ({page}) => {
    await signInAs(page, PRIME_PERSON);
    const approved = await grant();
    await clientFor(PRIME_PERSON).delete(`/v1/workspaces/${workspaceId}/fleets/${primed().id}/integration-grants/${approved.id}`);
    expect((await grant()).status).toBe(GRANT_STATUS.revoked);
    expect(await holders()).toEqual([]);

    const asked = await requestAfterRevoke(page);
    await openFleetRequest(page, workspaceId, primed().id, asked.gate, RENDER_TIMEOUT_MS);
    const before = await observed(JOURNEY_LEG.run, () => threadTurnIds(PRIME_PERSON, workspaceId, primed().id));
    await decideFleetRequest(page, workspaceId, primed().id, asked.gate, CARD_DECISION.deny, RENDER_TIMEOUT_MS);
    const resumed = await awaitTerminalTurn(workspaceId, primed().id, before, TURN_KIND_CONTINUATION);
    assertPassed(classifyTerminalTurn(resumed));
    expect(resumed.response_text).toContain(`${REFUSED_WORD} ${asked.token}`);
    expect((await grant()).status).toBe(GRANT_STATUS.revoked);
    expect(await holders()).toEqual([]);
  });

  test(proof(2), async ({page}, info) => {
    await signInAs(page, PRIME_PERSON);
    const turn = await say(page, workspaceId, primed().id, entry(fixture, fixture.follow_ups, 1, "sandbox restore check"));
    assertPassed(classifyTerminalTurn(turn));
    expect(turn.tool_calls?.calls ?? []).toEqual(expect.arrayContaining([
      expect.objectContaining({name: "file_write", status: "succeeded", changes: expect.arrayContaining([expect.objectContaining({path: restoreProofFile})])}),
      expect.objectContaining({name: "file_read", status: "succeeded", output_head: expect.stringContaining(restoreProofLine)}),
      expect.objectContaining({name: "run_command", status: "succeeded", exit_code: 0, output_head: expect.stringContaining(restoreProofLine)}),
    ]));
    await page.emulateMedia({reducedMotion: "reduce"});
    for (const width of [1280, 390]) {
      await page.setViewportSize({width, height: 900});
      await page.goto(workspaceHref(workspaceId, `fleets/${primed().id}`));
      const reply = page.getByRole("log", {name: "Chat"}).locator(`[data-message-id="${turn.turn_id}${REPLY_ID_SUFFIX}"]`);
      const toolGroups = reply.getByRole("button", {name: /^Tool activity:/});
      await expect(toolGroups.first()).toBeVisible({timeout: RENDER_TIMEOUT_MS});
      for (const group of await toolGroups.all()) await group.click();
      const command = reply.locator('li[data-tool="run_command"]').filter({hasText: `cat ${restoreProofFile}`}).first();
      await command.getByRole("button", {expanded: false}).first().click();
      await expect(command.getByLabel("Command result")).toContainText(restoreProofLine);
      await expect(command.locator("[data-command-outcome]")).toHaveText("exit 0");
      await captureFleetReceipt(command, info, `live-restore-command-${width}`);
    }
  });
});

replay(proof(3), {tag: POST_DEPLOY_TAG}, async ({page, chatProbe}, info) => {
  replay.setTimeout(120_000);
  for (const scenario of ["catalog", "linkwarden"] as const) {
    await verifyFleetToolVisuals(page, chatProbe, info, scenario);
  }
});
