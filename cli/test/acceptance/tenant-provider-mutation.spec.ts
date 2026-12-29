// The provider is shared by the tenant. Check each rejected write against the
// exact snapshot and restore the original selection even if a check fails.
import type { AuthContext } from "./fixtures/native-api.ts";
import type { PlatformBaseline } from "./fixtures/tenant-provider-ops.ts";
import { describe, it, beforeAll, beforeEach, afterAll } from "bun:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { composeEnv } from "./fixtures/cli.js";
import { ACCEPTANCE_TARGET_ENV, ACCEPTANCE_RUN_PREFIX } from "./fixtures/constants.ts";
import { resolveAcceptanceEnv, resolveClerkSecret, resolveFixtureEmail } from "./global-setup.ts";
import { attachJwt } from "./fixtures/clerk-admin.ts";
import { refusalCode } from "./fixtures/negatives.ts";
import { hydrateWorkspacesForToken } from "./fixtures/workspace-hydration.ts";
import {
  createCustomEndpointSecret, createProvider, deleteProvider, platformBaseline, cleanupCustomEndpoint, showProvider,
} from "./fixtures/tenant-provider-ops.ts";

const target = process.env[ACCEPTANCE_TARGET_ENV] ?? "";
const MISSING_SECRET = `acc-prov-${crypto.randomBytes(4).toString("hex")}`;
const CUSTOM_SECRET_NAME = `${ACCEPTANCE_RUN_PREFIX}-custom-endpoint`;
const CUSTOM_BASE_URL = "https://vllm.acceptance.example/v1";
const CUSTOM_API_KEY = "sk-acceptance-custom-do-not-log";

if (!target.startsWith("https://")) {
  describe("tenant-provider-mutation.spec.ts", () => {
    it.skip("requires AGENTSFLEET_ACCEPTANCE_TARGET to be an https URL", () => {});
  });
} else {
  describe("tenant provider selection", () => {
    let sessionJwt = "";
    let stateDir = "";
    let env: Record<string, string> = {};
    let baseline: PlatformBaseline;
    let context: AuthContext;
    let customAttempted = false;

    beforeAll(async () => {
      const apiUrl = resolveAcceptanceEnv().apiUrl;
      sessionJwt = (await attachJwt(resolveClerkSecret(), { email: resolveFixtureEmail("admin") })).sessionJwt;
      stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-tenant-provider-"));
      env = composeEnv({ AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_STATE_DIR: stateDir, NO_COLOR: "1" });
      const hydrated = await hydrateWorkspacesForToken({ apiUrl, token: sessionJwt, stateDir });
      context = { apiUrl, token: sessionJwt, workspaceId: hydrated.currentWorkspaceId };
      baseline = await platformBaseline(env, sessionJwt);
    });

    beforeEach(async () => {
      assert.deepEqual(await platformBaseline(env, sessionJwt), baseline);
    });

    afterAll(async () => {
      try {
        if (customAttempted) await cleanupCustomEndpoint(env, context, baseline, CUSTOM_SECRET_NAME);
      } finally {
        if (stateDir) await fs.rm(stateDir, { recursive: true, force: true });
      }
    });

    it("rejects an absent credential without changing the provider", async () => {
      const added = await createProvider(env, sessionJwt, { secret: MISSING_SECRET, model: "probe" });
      assert.equal(refusalCode(added), "UZ-PROVIDER-002");
      assert.deepEqual(await showProvider(env, sessionJwt), baseline);
    }, 30_000);

    it("distinguishes an unpriced custom model from a missing credential", async () => {
      // Creation may commit before the command decodes its reply.
      customAttempted = true;
      await createCustomEndpointSecret(env, sessionJwt, {
        name: CUSTOM_SECRET_NAME, baseUrl: CUSTOM_BASE_URL, apiKey: CUSTOM_API_KEY,
      });
      assert.deepEqual(await platformBaseline(env, sessionJwt), baseline);
      const added = await createProvider(env, sessionJwt, { secret: CUSTOM_SECRET_NAME });
      assert.equal(refusalCode(added), "UZ-PROVIDER-004");
      assert.deepEqual(await showProvider(env, sessionJwt), baseline);
    }, 30_000);

    it("reset is idempotent and reads back platform mode without a workspace or secret", async () => {
      const reset = await deleteProvider(env, sessionJwt);
      assert.deepEqual(reset, baseline);
      assert.deepEqual(await showProvider(env, sessionJwt), reset);
      assert.deepEqual(await deleteProvider(env, sessionJwt), reset);
    }, 30_000);
  });
}
