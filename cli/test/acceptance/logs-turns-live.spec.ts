import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";

import { ACCEPTANCE_TARGET_ENV } from "./fixtures/constants.ts";
import { assertNoSecretLeak, expectMissingArg } from "./fixtures/negatives.ts";
import { entry, primeFleet as primeFixture } from "./fixtures/prime-fleets.ts";
import { isLive, ownWorkspace, primeFleet, primeSession } from "./fixtures/prime-session.ts";
import { awaitTurn, processed, steer, STEER_TIMEOUT_MS } from "./fixtures/prime-turns.ts";
import {
  AGENT_FLAG, TURNS_COMMAND, JSON_FLAG, LIMIT_FLAG, LOGS_COMMAND, decodeTurns, walkTurnsCursor,
} from "./fixtures/logs-turns-ops.ts";

const fixture = primeFixture("scout");
// This file's own workspace: other files create a scout too, and a
// workspace holds one fleet of a name.
const WORKSPACE = "fixture-cli-logs-turns";
// The create and its first turn's run.
const SETUP_TIMEOUT_MS = 360_000;

// `logs` is a single bounded HTTP read (not a follow/stream), but cap it
// anyway so a wedged backend surfaces as a `runFleetctl` timeout rather
// than hanging the suite. Generous enough for a cold DEV fleet's first page.
const LOGS_READ_TIMEOUT_MS = 30_000;

// Out-of-bounds limit: TURNS_LIMIT_BOUNDS is {min:1, max:500}, so 0 trips
// the client-side `parseIntOption` validator before any network call.
const OUT_OF_BOUNDS_LIMIT = "0" as const;

const WALK_TIMEOUT_MS = 60_000;
const CURSOR_ROUNDTRIP_TIMEOUT_MS = 30_000;

if (!isLive) {
  describe("logs-turns-live.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else {
  describe("logs-turns-live — logs tail + turns cursor walk", () => {
    const session = primeSession(ownWorkspace(WORKSPACE));
    const runWithEnv = session.run;
    let fleetId = "";
    let firstTurn = "";
    let secondTurn = "";

    beforeAll(async () => {
      const created = await primeFleet(session, fixture);
      fleetId = created.fleet_id;
      firstTurn = created.turn_id;
      await awaitTurn(session, fleetId, processed((turn) => turn.turn_id === created.turn_id), "answered first turn");
      secondTurn = await steer(session, fleetId, entry(fixture.follow_ups, 0, "follow-up"));
      assert.notEqual(secondTurn, firstTurn);
    }, SETUP_TIMEOUT_MS + STEER_TIMEOUT_MS);

    describe("logs tail (bounded)", () => {
      it("fleet logs --fleet <id> --json returns a parseable {items,next_cursor} envelope", async () => {
        const result = await runWithEnv(
          [...LOGS_COMMAND, AGENT_FLAG, fleetId, JSON_FLAG],
          LOGS_READ_TIMEOUT_MS,
        );
        assert.equal(result.code, 0, `logs exited ${result.code}: ${result.stderr}`);
        assert.ok(decodeTurns(JSON.parse(result.stdout)).items.some((row) => row.turn_id === firstTurn));
      });

      it("fleet logs honours --limit and never overruns the cap", async () => {
        const page = decodeTurns(await session.json(
          [...LOGS_COMMAND, AGENT_FLAG, fleetId, LIMIT_FLAG, "1"], LOGS_READ_TIMEOUT_MS,
        ));
        assert.equal(page.items.length, 1);
        assert.ok(page.next_cursor, "another seeded turn should remain");
      });
    });

    it("the default turns page contains the first message", async () => {
      const page = decodeTurns(await session.json([...TURNS_COMMAND, fleetId], CURSOR_ROUNDTRIP_TIMEOUT_MS));
      assert.ok(page.items.some((row) => row.turn_id === firstTurn));
    }, CURSOR_ROUNDTRIP_TIMEOUT_MS);

    it("walks distinct cursor pages to exhaustion and reads both seeded turns", async () => {
      const ids = await walkTurnsCursor(session.env(), fleetId, session.token());
      assert.ok(ids.has(firstTurn), "turns missed the initial message");
      assert.ok(ids.has(secondTurn), "turns missed the follow-up");
    }, WALK_TIMEOUT_MS);

    describe("negative paths (no residue)", () => {
      it("fleet turns with no <fleet_id> is rejected before any request", async () => {
        const result = await expectMissingArg([...TURNS_COMMAND], session.env());
        assertNoSecretLeak(result, session.token());
      });

      it("fleet logs --limit out of bounds is rejected client-side", async () => {
        const result = await runWithEnv(
          [...LOGS_COMMAND, AGENT_FLAG, fleetId, LIMIT_FLAG, OUT_OF_BOUNDS_LIMIT, JSON_FLAG],
        );
        assert.notEqual(result.code, 0,
          `expected non-zero for out-of-bounds --limit; stdout=${result.stdout} stderr=${result.stderr}`);
      });
    });
  });
}
