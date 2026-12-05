import { describe, it } from "bun:test";
import assert from "node:assert/strict";
import { restoreProofFile, restoreProofLine } from "../../../tests/fixtures/linkwarden-restore-probe.ts";
import { ACCEPTANCE_TARGET_ENV } from "./fixtures/constants.ts";
import { entry, primeFleet as fixtureNamed } from "./fixtures/prime-fleets.ts";
import { isLive, ownWorkspace, primeFleet, primeSession } from "./fixtures/prime-session.ts";
import { awaitTurn, processed } from "./fixtures/prime-turns.ts";

if (!isLive) {
  it.skip(`live restore probe requires ${ACCEPTANCE_TARGET_ENV} to be an HTTPS URL`, () => {});
} else {
  describe("live Linkwarden restore evidence", () => {
    const session = primeSession(ownWorkspace("fixture-cli-linkwarden-restore"));

    it("prints the file receipt and independently checks the restored contents by command", async () => {
      const fixture = fixtureNamed("linkwarden-restore");
      const fleet = await primeFleet(session, fixture);
      await awaitTurn(session, fleet.fleet_id, processed(turn => turn.turn_id === fleet.turn_id), "first turn settled");

      const message = entry(fixture.follow_ups, 0, "restore check");
      const result = await session.run(["fleet", "steer", fleet.fleet_id, message], 240_000);
      assert.equal(result.code, 0, result.stderr || result.stdout);
      for (const tool of ["file_write", "file_read", "shell"]) {
        assert.ok(result.stdout.includes(`[tool] ${tool} succeeded`), `missing successful ${tool} receipt`);
      }
      assert.ok(result.stdout.includes(restoreProofFile), "missing changed filename");
      assert.ok(result.stdout.includes(restoreProofLine), "missing recorded output");
      assert.ok(result.stdout.includes("Exit 0"), "missing recorded command exit");
    }, 420_000);
  });
}
