// The smith journey, from a terminal: workspace-default secret access
// with zero approval cards, per-fleet access restriction, `access_restore`
// human approval/denial, and disposable sandbox tool receipts.
// Reads `tests/fixtures/fleets/smith.json`.

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";

import { sandboxWorkflowPrompt, verifySandboxWorkflow } from "@fleet-fixtures/sandbox-workflow";
import { restoreProofFile, restoreProofLine } from "../../../../tests/fixtures/linkwarden-restore-probe.ts";
import { ACCEPTANCE_TARGET_ENV, AGENTSFLEET_STATUS } from "../fixtures/constants.ts";
import {
  ACCESS_RESOURCE_TYPE,
  ACCESS_STATUS,
  accessCards,
  accessFor,
  allowRestriction,
  awaitSettledOrResumed,
  decide,
  raisedCard,
  restrictResource,
  resumedTurn,
  showCard,
} from "../fixtures/access-ops.ts";
import { getStatus } from "../fixtures/lifecycle.ts";
import { refusalCode } from "../fixtures/negatives.ts";
import { entry, primeFleet as primeFixture, said } from "../fixtures/prime-fleets.ts";
import { isLive, ownWorkspace, primeFleet, primeSession, storeSecret } from "../fixtures/prime-session.ts";
import { TURN_WAITING, awaitTurn, processed, steer, steerTurn, turnDetail } from "../fixtures/prime-turns.ts";
import { randomUuidv7 } from "../helpers-lifecycle-with-token.ts";
import { GATE_STATUS } from "../../../src/constants/approvals.ts";
import { EXIT_CODE } from "../../../src/errors/index.ts";

const fixture = primeFixture("smith");
const secretFollowUp = entry(fixture.follow_ups, 0, "secret follow-up");
const restoreFollowUp = entry(fixture.follow_ups, 1, "restore follow-up");
const secret = entry(fixture.asks_for, 0, "secret access");
const WORKSPACE = `fixture-cli-${fixture.journey}`;
const JOURNEY_TIMEOUT_MS = 720_000;
const CODE_GATE_NOT_FOUND = "UZ-APPROVAL-002";
const APPROVALS = ["fleet", "approvals"] as const;

if (!isLive) {
  describe("journeys/smith-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else {
  describe("smith: workspace-default secret access, restriction, restore, and sandbox receipts", () => {
    const session = primeSession(ownWorkspace(WORKSPACE));
    let fleetId = "";
    let restrictionId = "";

    beforeAll(async () => {
      await storeSecret(session, secret.name, { token: crypto.randomBytes(24).toString("hex"), host: "example.com" });
      const created = await primeFleet(session, fixture);
      fleetId = created.fleet_id;
      await awaitTurn(session, fleetId, processed((turn) => turn.turn_id === created.turn_id), "first turn settled");
    }, JOURNEY_TIMEOUT_MS);

    it("inherits workspace secret by default with zero pending cards, and restricts cleanly", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const prompt = said(secretFollowUp, `The secret is named ${secret.name}. Confirm you already hold access to it without sending it anywhere or printing its value.`);
      const asked = await steerTurn(session, fleetId, prompt);
      await awaitSettledOrResumed(session, fleetId, asked.turn_id, "workspace-default secret turn");

      const allowed = await accessFor(session, fleetId, secret.name);
      assert.equal(allowed.resource_type, ACCESS_RESOURCE_TYPE.secret);
      assert.equal(allowed.status, ACCESS_STATUS.allowed);
      assert.equal(allowed.restriction_id, null);
      const cards = await accessCards(session, fleetId);
      assert.deepEqual(cards.filter((card) => card.status === GATE_STATUS.pending), []);

      const created = await restrictResource(session, fleetId, secret.name);
      restrictionId = created.id;
      const restricted = await accessFor(session, fleetId, secret.name);
      assert.equal(restricted.status, ACCESS_STATUS.restricted);
      assert.equal(restricted.restriction_id, restrictionId);

      const refused = await session.run([...APPROVALS, "show", randomUuidv7(), "--json"]);
      assert.equal(refused.code, EXIT_CODE.ServerError);
      assert.equal(refusalCode(refused), CODE_GATE_NOT_FOUND);
    }, JOURNEY_TIMEOUT_MS);

    it("requesting a restricted secret pauses for human approval, deny keeps restriction, and allow lifts it", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const prompt = said(secretFollowUp, `Access to ${secret.name} is restricted on this fleet. Call request_access with name "${secret.name}" and no other tool. Never print its value.`);
      const sent = await steerTurn(session, fleetId, prompt);
      assert.equal(sent.status, TURN_WAITING, `restricted secret request should wait for restore approval: ${JSON.stringify(sent)}`);
      const asked = await raisedCard(session, fleetId, sent.turn_id);
      const decision = await decide(session, "deny", asked.card.gate_id);
      assert.equal(decision.outcome, GATE_STATUS.denied);
      assert.equal((await showCard(session, asked.card.gate_id)).status, GATE_STATUS.denied);
      assert.equal((await accessFor(session, fleetId, secret.name)).status, ACCESS_STATUS.restricted);
      await resumedTurn(session, fleetId, asked.waiting);
      assert.equal((await getStatus(session.env(), fleetId)).status, AGENTSFLEET_STATUS.active);

      await allowRestriction(session, fleetId, restrictionId);
      assert.equal((await accessFor(session, fleetId, secret.name)).status, ACCESS_STATUS.allowed);
    }, JOURNEY_TIMEOUT_MS);

    it("prints disposable sandbox file and command receipts inline", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const result = await session.run(["fleet", "steer", fleetId, restoreFollowUp], 240_000);
      assert.equal(result.code, 0, result.stderr || result.stdout);
      const receipts = result.stdout.split(/(?=^\[tool\] )/m);
      assert.ok(receipts.some((block) => block.startsWith("[tool] file_write succeeded") && block.includes(`${restoreProofFile} +1`)),
        "missing recorded change to CAUSE.md");
      assert.ok(receipts.some((block) => block.startsWith("[tool] file_read succeeded") && block.includes(restoreProofLine)),
        "missing restored line in the file read");
      assert.ok(receipts.some((block) => block.startsWith("[tool] run_command succeeded") && block.includes(restoreProofLine) && block.includes("Exit 0")),
        "missing restored line and exit code in the run_command receipt");
    }, 420_000);

    it("edits a receipt, commits with git and drives the same background worker through shutdown", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const message = sandboxWorkflowPrompt("CLI-" + restoreProofFile, restoreProofLine);
      const id = await steer(session, fleetId, message, 360_000);
      const receipt = await turnDetail(session, fleetId, id);
      verifySandboxWorkflow(receipt.tool_calls?.calls ?? [], restoreProofLine);
    }, 420_000);
  });
}
