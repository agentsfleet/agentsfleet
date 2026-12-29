import { describe, it, beforeAll, afterAll } from "bun:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { ACCEPTANCE_RUN_PREFIX, ACCEPTANCE_TARGET_ENV } from "./fixtures/constants.ts";
import { composeEnv, runFleetctl } from "./fixtures/cli.js";
import type { RunResult } from "./fixtures/cli.js";
import { assertNoSecretLeak } from "./fixtures/negatives.ts";
import { resolveAcceptanceEnv, resolveClerkSecret, resolveFixtureEmail } from "./global-setup.ts";
import { attachJwt } from "./fixtures/clerk-admin.ts";
import { hydrateWorkspacesForToken } from "./fixtures/workspace-hydration.ts";
import { createProbeFleet } from "./fixtures/seed.ts";
import { cleanWorkspaceFleets } from "./fixtures/teardown.ts";
import {
  FLAG_WORKSPACE,
  WORKSPACE_LOCAL_REMOVAL_FIELD,
} from "./fixtures/workspace-ops.ts";
import { assertReferencedSecretProtected, probeModel } from "./fixtures/referential-ops.ts";
import { API_URL_ENV, NO_COLOR_ENV, STATE_DIR_ENV } from "../../src/constants/env.ts";

const target = process.env[ACCEPTANCE_TARGET_ENV] ?? "";
const isLive = target.startsWith("https://");

// --- command / flag / key wire literals (RULE UFS) -------------------------
const CMD_SECRET = "secrets" as const;
const CMD_WORKSPACE = "workspace" as const;
const CMD_FLEET = "fleet" as const;
const CMD_LIST = "list" as const;
const SUB_CREATE = "create" as const;
const SUB_DELETE = "delete" as const;
const FLAG_DATA = "--data" as const;
const FLAG_KIND = "--kind" as const;
const KIND_PROVIDER_KEY = "provider_key" as const;
const FLAG_JSON = "--json" as const;

const NO_COLOR_ON = "1" as const;
const STATE_DIR_PREFIX = "agentsfleet-refint-" as const;

const SECRET_PAYLOAD_PREFIX = "sk-ref-" as const;

const INSTALL_TIMEOUT_MS = 120_000;
const SCENARIO_TIMEOUT_MS = 150_000;

const refName = (label: string): string => `${ACCEPTANCE_RUN_PREFIX}-${label}`;

const secretPayload = (): string =>
  JSON.stringify({
    provider: "anthropic",
    api_key: `${SECRET_PAYLOAD_PREFIX}${crypto.randomBytes(12).toString("hex")}`,
  });

function parseJson<T>(stdout: string, label: string): T {
  const trimmed = stdout.trim();
  assert.ok(trimmed.length > 0, `${label}: empty stdout`);
  return JSON.parse(trimmed) as T;
}

interface FleetListEnvelope {
  readonly items?: ReadonlyArray<{ readonly id?: string; readonly fleet_id?: string }>;
}

if (!isLive) {
  describe("referential-integrity.spec.ts", () => {
    it.skip(`requires ${ACCEPTANCE_TARGET_ENV} to be an https URL`, () => {});
  });
} else {
  describe("referential-integrity — cross-resource deletes (seeded-credentials session)", () => {
    let apiUrl = "";
    let sessionJwt = "";
    let stateDir = "";
    let env: Record<string, string> = {};
    let workspaceId = "";
    async function run(args: ReadonlyArray<string>): Promise<RunResult> {
      const result = await runFleetctl(args, { env, stdin: "" });
      assertNoSecretLeak(result, sessionJwt);
      return result;
    }

    beforeAll(async () => {
      apiUrl = resolveAcceptanceEnv().apiUrl;
      const clerkSecret = resolveClerkSecret();
      const email = resolveFixtureEmail("admin");
      const minted = await attachJwt(clerkSecret, { email });
      sessionJwt = minted.sessionJwt;

      stateDir = await fs.mkdtemp(path.join(os.tmpdir(), STATE_DIR_PREFIX));
      env = composeEnv({
        [API_URL_ENV]: apiUrl,
        [STATE_DIR_ENV]: stateDir,
        [NO_COLOR_ENV]: NO_COLOR_ON,
      });
      const hydrated = await hydrateWorkspacesForToken({ apiUrl, token: sessionJwt, stateDir });
      workspaceId = hydrated.currentWorkspaceId;
    });

    afterAll(async () => {
      try { await cleanWorkspaceFleets(env, { workspaceId, runPrefix: ACCEPTANCE_RUN_PREFIX }); }
      catch { /* best-effort fleet cleanup */ }
      if (stateDir) await fs.rm(stateDir, { recursive: true, force: true });
    });

    // ── (a) secret referenced by a registered model, then deleted ──────
    describe("(a) delete a secret a registered model references", () => {
      const secretName = refName("provref");

      it("refuses to delete a secret bound to a registered model", async () => {
        const model = await probeModel(run);
        const remove = () => run([CMD_SECRET, SUB_DELETE, secretName, FLAG_JSON]);
        try {
          const added = await run([
            CMD_SECRET, SUB_CREATE, secretName, FLAG_KIND, KIND_PROVIDER_KEY, FLAG_DATA, secretPayload(), FLAG_JSON,
          ]);
          assert.equal(added.code, 0, `secrets create exited ${added.code}: ${added.stderr}`);
          assert.deepEqual(parseJson(added.stdout, "secret-create"), { status: "stored", name: secretName });
          await assertReferencedSecretProtected({ apiUrl, token: sessionJwt, workspaceId }, secretName, model, remove);
        } finally {
          const cleanup = await remove();
          assert.equal(cleanup.code, 0, `fixture secret cleanup failed: ${cleanup.stderr}`);
        }
      }, SCENARIO_TIMEOUT_MS);
    });

    // ── (b) workspace delete with a live prefix-named fleet inside ────────
    describe("(b) delete a workspace that still has a LIVE prefix-named fleet", () => {
      it("local workspace delete does not orphan the server fleet (documented behaviour)", async () => {
        const deletedWorkspaceId = workspaceId;
        try {
          // Install a live fleet into the current (bootstrap) workspace.
          const fleetId = (await createProbeFleet({ env, timeoutMs: INSTALL_TIMEOUT_MS })).id;

          // `workspace delete` is a LOCAL-store op (no server DELETE route), so
          // it cannot guard against, nor cascade onto, the live fleet. The
          // documented behaviour: the local delete succeeds and the server
          // workspace + its fleet remain reachable via `list --workspace`.
          const del = await run([CMD_WORKSPACE, SUB_DELETE, deletedWorkspaceId, FLAG_JSON]);
          assert.equal(del.code, 0, `workspace delete exited ${del.code}: ${del.stderr}`);
          assert.equal(
            parseJson<Record<string, unknown>>(del.stdout, "ws-del")[WORKSPACE_LOCAL_REMOVAL_FIELD],
            deletedWorkspaceId,
            `workspace delete echoed the wrong id: ${del.stdout}`,
          );

          // Server side is unaffected: the fleet is still listable by id even
          // though the local workspace pointer was removed. `fleet list --workspace`
          // takes the explicit override without requiring the (now-deleted) local
          // store entry (per cli/src/commands/fleet/list.ts).
          const listed = await run([CMD_FLEET, CMD_LIST, FLAG_WORKSPACE, deletedWorkspaceId, FLAG_JSON]);
          assert.equal(listed.code, 0, `fleet list --workspace exited ${listed.code}: ${listed.stderr}`);
          const rows = parseJson<FleetListEnvelope>(listed.stdout, "ws-fleets").items ?? [];
          const survived = rows.some((r) => r.id === fleetId || r.fleet_id === fleetId);
          assert.ok(survived,
            `server fleet ${fleetId} vanished after a LOCAL workspace delete — ` +
            `the documented no-server-DELETE behaviour was breached: ${listed.stdout}`);

        } finally {
          // Re-hydrate even when an assertion fails so later scenarios and
          // teardown retain a usable local workspace pointer.
          const rehydrated = await hydrateWorkspacesForToken({ apiUrl, token: sessionJwt, stateDir });
          workspaceId = rehydrated.currentWorkspaceId;
        }
      }, SCENARIO_TIMEOUT_MS);
    });

  });
}
