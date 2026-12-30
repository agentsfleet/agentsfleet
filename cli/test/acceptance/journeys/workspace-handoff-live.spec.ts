import assert from "node:assert/strict";
import { accessCards } from "../fixtures/access-ops.ts";
import { describe, it } from "bun:test";
import { verifyWorkspaceHandoff } from "../../../../tests/fixtures/fleets/workspace-handoff.ts";
import { ACCEPTANCE_TARGET_ENV } from "../fixtures/constants.ts";
import { createFleetFromCli } from "../fixtures/fleet-create.ts";
import { isLive, ownWorkspace, primeSession, removeFleet } from "../fixtures/prime-session.ts";
import { awaitTurn, processed, steer, turnDetail, STEER_TIMEOUT_MS, TURN_TIMEOUT_MS } from "../fixtures/prime-turns.ts";

const WORKSPACE = "fixture-cli-handoff";
const JOURNEY_TIMEOUT_MS = TURN_TIMEOUT_MS + STEER_TIMEOUT_MS;

if (!isLive) {
  it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
} else {
  describe("parallel workspace handoff", () => {
    const session = primeSession(ownWorkspace(WORKSPACE));
    it("two CLI fleets independently retain the same filename across steers", async () => {
      await verifyWorkspaceHandoff(async (name, message) => {
        const created = await createFleetFromCli(session.env(), {name, message, timeoutMs: TURN_TIMEOUT_MS});
        const id = created.fleet_id;
        session.onClose(() => removeFleet(session, id));
        await awaitTurn(session, id, processed(turn => turn.turn_id === created.turn_id), "handoff write");
        const first = await turnDetail(session, id, created.turn_id);
        return {id, first, resume: async followUp => {
          const next = await steer(session, id, followUp);
          assert.deepEqual(await accessCards(session, id), []);
          return turnDetail(session, id, next);
        }};
      });
    }, JOURNEY_TIMEOUT_MS);
  });
}
