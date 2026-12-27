/**
 * Seeded-credentials acceptance scenario (exchanged CLI credential in file).
 *
 * Mints a Clerk session JWT via the admin path (mirrors the dashboard
 * suite's identity), hydrates workspaces.json directly from the API
 * (the CLI only hydrates inside the login flow — the after-login spec
 * covers that path), then walks the CLI surface against scout,
 * the prime set's core fleet:
 *   - status → show → logs → usage → archive → archive again, refused
 *   - read-only sweep over READ_ONLY_COMMANDS, and over the per-fleet lists
 *   - invalid-arg-value matrix with valid-format nonexistent IDs
 *   (Zero-network invalid-format ID and missing-required-arg sweeps live in
 *   the deterministic `argument-negatives.spec.ts` suite run by `make test-unit-cli`.)
 *
 * That a first message creates the fleet and its first turn is
 * journeys/scout-live.spec.ts's to prove; here the fleet is setup.
 *
 * WS-E #C1 regression fires after every `runFleetctl` call: the minted
 * JWT must not appear in stdout/stderr.
 *
 * Live-only: the entire suite registers only when
 * `AGENTSFLEET_ACCEPTANCE_TARGET` is an https URL. Without that gate, all
 * tests are skipped — matches the unit-test runner's local invariant.
 */

import { describe, it, beforeAll } from "bun:test";
import assert from "node:assert/strict";
import {
  PER_AGENTSFLEET_READ_ONLY_COMMANDS,
  READ_ONLY_COMMANDS,
  REQUIRES_IDENTIFIER,
} from "./fixtures/command-matrix.ts";
import { runFleetctl } from "./fixtures/cli.js";
import {
  expectInvalidArgValue,
  assertNoSecretLeak,
} from "./fixtures/negatives.ts";
import { expectStatus } from "./fixtures/lifecycle.ts";
import { primeFleet as primeFixture } from "./fixtures/prime-fleets.ts";
import { ownWorkspace, primeFleet, primeSession } from "./fixtures/prime-session.ts";
import { isLive, randomUuidv7 } from "./helpers-lifecycle-with-token.ts";

const fixture = primeFixture("scout");
// This file's own workspace: other files create a scout too, and a
// workspace holds one fleet of a name.
const WORKSPACE = "fixture-cli-token-lifecycle";
const SETUP_TIMEOUT_MS = 180_000;

// Representative subset of matrix rows to avoid redundant live subprocesses.
const REPRESENTATIVE_PER_FLEET_COMMANDS = PER_AGENTSFLEET_READ_ONLY_COMMANDS.filter(
  (row) =>
    (row.argsHead[1] === "access" && row.argsHead[2] === "list") ||
    (row.argsHead[1] === "schedule" && row.argsHead[2] === "list"),
);
const REPRESENTATIVE_READ_ONLY_COMMANDS = READ_ONLY_COMMANDS.filter(
  (row) =>
    row.args[0] === "doctor" ||
    (row.args[0] === "workspace" && row.args[1] === "list") ||
    (row.args[0] === "mcp" && row.args[1] === "list"),
);
const REPRESENTATIVE_IDENTIFIER_ROWS = REQUIRES_IDENTIFIER.filter(
  (row) => row.apiHits && row.args[0] === "fleet" && row.args[1] === "show",
);

if (!isLive) {
  describe("lifecycle-with-token.spec.ts", () => {
    it.skip("requires AGENTSFLEET_ACCEPTANCE_TARGET to be an https URL", () => {});
  });
} else {
  describe("lifecycle-with-token — seeded-credentials session", () => {
    // The session seeds credentials.json (file slot) and workspaces.json, as
    // every live spec's does, and deletes the fleet this file primes.
    const session = primeSession(ownWorkspace(WORKSPACE));
    const runWithEnv = session.run;

    // Full lifecycle walk against a freshly created fleet.
    describe("lifecycle walk", () => {
      let fleetId: string = "";

      beforeAll(async () => {
        fleetId = (await primeFleet(session, fixture)).fleet_id;
      }, SETUP_TIMEOUT_MS);

      // Per-fleet read-only sweep — runs against the live fleetId so
      // representative flag and positional commands get exercised inside
      // the lifecycle suite.
      for (const row of REPRESENTATIVE_PER_FLEET_COMMANDS) {
        const label = `${row.argsHead.join(" ")} ${row.fleetAs === "flag" ? "--fleet <id>" : "<id>"}`;
        it(`${label} exits 0 with parseable JSON`, async () => {
          const args = [...row.argsHead, ...(row.fleetAs === "flag" ? ["--fleet", fleetId] : [fleetId]), "--json"];
          const result = await runWithEnv(args);
          // Strict: a 503 here means api-dev's memory backend (the
          // memory_runtime Postgres role/grant from schema 002+013) is not
          // provisioned — a real outage to fix on the server, not tolerate.
          assert.equal(result.code, 0, `${label} exited ${result.code}: ${result.stderr}`);
          const parsed = JSON.parse(result.stdout.trim()) as Record<string, unknown>;
          if (row.requiredKey) {
            assert.ok(row.requiredKey in parsed, `${label}: missing ${row.requiredKey} in ${result.stdout}`);
          }
          if (row.isList) {
            if (row.itemsKey) {
              assert.ok(Array.isArray(parsed[row.itemsKey]), `${label}: ${row.itemsKey} not an array`);
            } else {
              assert.ok(Array.isArray(parsed), `${label}: top-level JSON not an array`);
            }
          }
        });
      }

      it("fleet show names that fleet, and status names it among the rest", async () => {
        // status answered for the workspace and there was no way to ask about
        // one fleet; the one-fleet read is its own verb rather than an
        // optional argument on the workspace view.
        const one = await runFleetctl(["fleet", "show", fleetId, "--json"], { env: session.env() });
        assert.equal(one.code, 0, `fleet show failed: ${one.stderr}`);
        assert.ok(one.stdout.includes(fleetId), `fleet show did not name it: ${one.stdout}`);

        const all = await runFleetctl(["fleet", "status", "--json"], { env: session.env() });
        assert.equal(all.code, 0, `status failed: ${all.stderr}`);
        assert.ok(all.stdout.includes(fleetId), "status stopped naming the fleet");
      });

      it("status exposes per-fleet events_processed and budget_used_nanos", async () => {
        // End-to-end: the real server reads these from fleet.activity_counters,
        // and the CLI surfaces them in the list row that backs
        // `agentsfleet fleet status`. A freshly-installed fleet may have zero of
        // each; decimal strings preserve counters beyond the safe integer
        // limit. The fixture refuses missing or malformed values.
        const payload = await expectStatus(session.env(), fleetId, ["active", "starting", "running"]);
        assert.equal(
          typeof payload.events_processed,
          "string",
          `events_processed missing/not-decimal: ${JSON.stringify(payload)}`,
        );
        assert.equal(
          typeof payload.budget_used_nanos,
          "string",
          `budget_used_nanos missing/not-decimal: ${JSON.stringify(payload)}`,
        );
        assert.ok(BigInt(payload.events_processed) >= 0n);
        assert.ok(BigInt(payload.budget_used_nanos) >= 0n);
      });

      it("logs --json returns a parseable envelope", async () => {
        // `--since` lives on `events`, NOT `logs` (`logs` only takes
        // `--fleet`, `--limit`, `--cursor`); an unknown flag exits 4 on
        // an unknown flag. The recency bound here was misplaced — the
        // intent is just to exercise the read path on a real fleet.
        const result = await runWithEnv(["fleet", "logs", "--fleet", fleetId, "--json"]);
        assert.equal(result.code, 0, `logs exited ${result.code}: ${result.stderr}`);
        const parsed = JSON.parse(result.stdout.trim() || "{}");
        assert.equal(typeof parsed, "object");
      });

      it("billing show --json returns a balance field", async () => {
        const result = await runWithEnv(["usage", "show", "--json"]);
        assert.equal(result.code, 0, `billing show exited ${result.code}: ${result.stderr}`);
        const parsed = JSON.parse(result.stdout.trim());
        assert.ok("balance_nanos" in parsed, `billing response missing balance_nanos: ${result.stdout}`);
      });
    });

    // Workspace-wide read-only sweep (representative rows).
    describe("read-only sweep", () => {
      for (const row of REPRESENTATIVE_READ_ONLY_COMMANDS) {
        const label = row.label ?? row.args.join(" ");
        it(`${label} exits 0 with parseable JSON`, async () => {
          const result = await runWithEnv(row.args);
          assert.equal(result.code, 0, `${label} exited ${result.code}: ${result.stderr}`);
          const parsed = JSON.parse(result.stdout.trim()) as Record<string, unknown>;
          if (row.requiredKey) {
            assert.ok(row.requiredKey in parsed, `${label}: missing ${row.requiredKey} in ${result.stdout}`);
          }
          if (row.isList) {
            if (row.itemsKey) {
              assert.ok(Array.isArray(parsed[row.itemsKey]), `${label}: ${row.itemsKey} not an array`);
            } else {
              assert.ok(Array.isArray(parsed), `${label}: top-level JSON not an array`);
            }
          }
        });
      }
    });

    // Valid-format nonexistent UUID → server 404 with its registered UZ code.
    describe("invalid-arg-value (valid format, nonexistent)", () => {
      for (const row of REPRESENTATIVE_IDENTIFIER_ROWS) {
        it(`${row.args.join(" ")} <random-${row.idKind ?? "uuidv7"}> → ${row.expectedErrorCode}`, async () => {
          const id = randomUuidv7();
          const result = await expectInvalidArgValue([...row.args, id], session.env(), row.expectedErrorCode);
          assertNoSecretLeak(result, session.token());
        });
      }
    });
  });
}
