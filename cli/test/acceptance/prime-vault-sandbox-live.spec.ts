// The vault-sandbox journey, from a terminal: workspace secret auto-approval,
// grant revocation, denial after revoke, and disposable sandbox tool receipts.
// Reads `tests/fixtures/fleets/vault-sandbox.json`.

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";

import { restoreProofFile, restoreProofLine } from "../../../tests/fixtures/linkwarden-restore-probe.ts";
import { ACCEPTANCE_TARGET_ENV, AGENTSFLEET_STATUS } from "./fixtures/constants.ts";
import {
  GRANT_KIND,
  GRANT_STATUS,
  accessCards,
  awaitSettledOrResumed,
  decide,
  grantFor,
  raisedCard,
  resumedTurn,
  showCard,
} from "./fixtures/grant-ops.ts";
import { getStatus } from "./fixtures/lifecycle.ts";
import { refusalCode } from "./fixtures/negatives.ts";
import { entry, primeFleet as primeFixture, said } from "./fixtures/prime-fleets.ts";
import { isLive, ownWorkspace, primeFleet, primeSession, storeSecret } from "./fixtures/prime-session.ts";
import { TURN_WAITING, awaitTurn, processed, steerTurn } from "./fixtures/prime-turns.ts";
import { randomUuidv7 } from "./helpers-lifecycle-with-token.ts";
import { GATE_STATUS } from "../../src/constants/approvals.ts";
import { EXIT_CODE } from "../../src/errors/index.ts";

const fixture = primeFixture("vault-sandbox");
const secretFollowUp = entry(fixture.follow_ups, 0, "secret follow-up");
const restoreFollowUp = entry(fixture.follow_ups, 1, "restore follow-up");
const secret = entry(fixture.asks_for, 0, "secret access");
const WORKSPACE = `fixture-cli-${fixture.journey}`;
const JOURNEY_TIMEOUT_MS = 720_000;
const CODE_GATE_NOT_FOUND = "UZ-APPROVAL-002";
const APPROVALS = ["fleet", "approvals"] as const;

if (!isLive) {
  describe("prime-vault-sandbox-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else {
  describe("vault-sandbox: secret consent, revocation, and disposable sandbox receipts", () => {
    const session = primeSession(ownWorkspace(WORKSPACE));
    let fleetId = "";

    beforeAll(async () => {
      await storeSecret(session, secret.name, { token: crypto.randomBytes(24).toString("hex"), host: "example.com" });
      const created = await primeFleet(session, fixture);
      fleetId = created.fleet_id;
      await awaitTurn(session, fleetId, processed((turn) => turn.turn_id === created.turn_id), "first turn settled");
    }, JOURNEY_TIMEOUT_MS);

    it("first secret request auto-approves by workspace consent with zero pending cards, and revokes cleanly", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const prompt = said(secretFollowUp, `The secret is named ${secret.name}. Call request_access and no other tool. A secret the workspace approved is one you hold; send it nowhere. Never print its value.`);
      const asked = await steerTurn(session, fleetId, prompt);
      await awaitSettledOrResumed(session, fleetId, asked.turn_id, "auto-approved secret turn");

      const grant = await grantFor(session, fleetId, secret.name);
      assert.equal(grant.kind, GRANT_KIND.secret);
      assert.equal(grant.status, GRANT_STATUS.approved);
      assert.ok(grant.approved_at, `approved grant must carry approved_at: ${JSON.stringify(grant)}`);
      const cards = await accessCards(session, fleetId);
      assert.deepEqual(cards.filter((card) => card.status === GATE_STATUS.pending), []);

      const revoked = await session.run(["fleet", "grants", "revoke", grant.id, "--fleet", fleetId]);
      assert.equal(revoked.code, 0, `fleet grants revoke exited ${revoked.code}: ${revoked.stderr}`);
      assert.equal((await grantFor(session, fleetId, secret.name)).status, GRANT_STATUS.revoked);

      const refused = await session.run([...APPROVALS, "show", randomUuidv7(), "--json"]);
      assert.equal(refused.code, EXIT_CODE.ServerError);
      assert.equal(refusalCode(refused), CODE_GATE_NOT_FOUND);
    }, JOURNEY_TIMEOUT_MS);

    it("requesting a revoked secret pauses for human consent and `approvals deny` resumes without it", async () => {
      assert.ok(fleetId, "the fleet was not created");
      const prompt = said(secretFollowUp, `The secret is named ${secret.name}. Call request_access and no other tool. A secret the workspace approved is one you hold; send it nowhere. Never print its value.`);
      const sent = await steerTurn(session, fleetId, prompt);
      assert.equal(sent.status, TURN_WAITING, `revoked secret request should wait for consent: ${JSON.stringify(sent)}`);
      const asked = await raisedCard(session, fleetId, sent.turn_id);
      const decision = await decide(session, "deny", asked.card.gate_id);
      assert.equal(decision.outcome, GATE_STATUS.denied);
      assert.equal((await showCard(session, asked.card.gate_id)).status, GATE_STATUS.denied);
      assert.equal((await grantFor(session, fleetId, secret.name)).status, GRANT_STATUS.revoked);
      await resumedTurn(session, fleetId, asked.waiting);
      assert.equal((await getStatus(session.env(), fleetId)).status, AGENTSFLEET_STATUS.active);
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
  });
}
