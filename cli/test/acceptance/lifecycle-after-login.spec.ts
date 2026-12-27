/**
 * Real-handshake acceptance scenario — `agentsfleet login` end-to-end
 * against api-dev with a Playwright Chromium browser leg and a real pty.
 *
 * Runs both OAuth 2.0 PKCE loopback (`automatic`) and RFC 8628 Device Grant
 * (`manual`) handshakes concurrently over one shared Chromium instance with
 * isolated `stateDir`s and `BrowserContext`s, asserting `credentials.json`
 * mode 0600, durable OIDC token persistence, `whoami` from file auth, and
 * clean `logout` refresh-token revocation.
 */

import type { RunResult } from "./fixtures/cli.js";
import type { SharedHandoffBrowser } from "./fixtures/browser.ts";
import { afterAll, beforeAll, describe, it } from "bun:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { Schema } from "effect";

import { OIDC_TOKEN_PATTERN } from "../../src/constants/cli-credential.ts";
import { completeCliAuthHandoff, prepareSharedHandoffBrowser } from "./fixtures/browser.ts";
import { attachJwt } from "./fixtures/clerk-admin.ts";
import { composeEnv, runFleetctl } from "./fixtures/cli.js";
import { assertNoSecretLeak } from "./fixtures/negatives.ts";
import { extractLoginUrl, PtyProcess } from "./fixtures/pty.ts";
import {
  resolveAcceptanceEnv,
  resolveClerkSecret,
  resolveDashboardUrl,
  resolveFixtureEmail,
} from "./global-setup.ts";

const target = process.env.AGENTSFLEET_ACCEPTANCE_TARGET ?? "";
const isLive = target.startsWith("https://");

const VERIFICATION_URL_RE = /verification_url(?:\s*[:·])?\s+(https:\/\/\S+)/i;
const USER_CODE_RE = /user_code(?:\s*[:·])?\s+([A-Z0-9-]+)/;
const CREDENTIALS_MODE = 0o600;
const HANDSHAKE_TIMEOUT_MS = 60_000;
const AUTH_SOURCE_FILE = "file" as const;
const CredentialsFileSchema = Schema.Struct({ token: Schema.String });
const WhoamiSchema = Schema.Struct({ authenticated: Schema.Boolean, source: Schema.String });
const LogoutSchema = Schema.Struct({ credential_revoke: Schema.optionalKey(Schema.String) });

function parseLoginUrl(output: string): string {
  const loginUrl = extractLoginUrl(output);
  if (!loginUrl) throw new Error(`could not find login_url in CLI output: ${output.slice(0, 400)}`);
  return loginUrl;
}

if (!isLive) {
  describe("lifecycle-after-login.spec.ts", () => {
    it.skip("requires AGENTSFLEET_ACCEPTANCE_TARGET to be an https URL", () => {});
  });
} else {
  describe("lifecycle-after-login — real login → persisted credentials", () => {
    let apiUrl = "";
    let dashboardUrl = "";
    let sessionJwt = "";
    let clerkUserId = "";
    let sharedBrowser: SharedHandoffBrowser | null = null;

    async function spawnIn(env: Record<string, string>, args: ReadonlyArray<string>): Promise<RunResult> {
      const result = await runFleetctl(args, { env });
      assertNoSecretLeak(result, sessionJwt);
      return result;
    }

    async function runLoginPty(mode: "automatic" | "manual", env: Record<string, string>): Promise<string> {
      if (sharedBrowser === null) throw new Error("shared browser not initialized");
      const manual = mode === "manual";
      const cli = PtyProcess.spawnFleetctl(["login", ...(manual ? ["--device-auth"] : [])], { env });
      try {
        const announced = await cli.waitForLine(
          (line) => (manual ? USER_CODE_RE.test(line) : extractLoginUrl(line) !== null),
          HANDSHAKE_TIMEOUT_MS,
        );
        const handoffUrl = manual ? announced.match(VERIFICATION_URL_RE)?.[1] ?? "" : parseLoginUrl(announced);
        const userCode = manual ? announced.match(USER_CODE_RE)?.[1] : undefined;
        if (manual) {
          assert.ok(handoffUrl, `device flow must print verification_url: ${announced.slice(0, 400)}`);
          assert.ok(userCode, "device flow must display a user code");
        }
        const videoPath = manual ? undefined : process.env.AGENTSFLEET_ACCEPTANCE_VIDEO_PATH;
        await completeCliAuthHandoff({
          loginUrl: handoffUrl,
          dashboardOrigin: dashboardUrl,
          clerkUserId,
          timeoutMs: HANDSHAKE_TIMEOUT_MS,
          shared: sharedBrowser,
          ...(userCode === undefined ? {} : { userCode }),
          ...(videoPath === undefined ? {} : { videoPath }),
        });
        const exitCode = await cli.exited;
        assert.equal(exitCode, 0, `${mode} login exited ${exitCode}; output=${cli.output}`);
        return cli.output;
      } finally {
        cli.kill();
      }
    }

    async function assertPersistedAuth(env: Record<string, string>, credentialsPath: string, ptyOutput: string): Promise<void> {
      const stat = await fs.stat(credentialsPath);
      assert.equal(stat.mode & 0o777, CREDENTIALS_MODE, `credentials.json mode is ${(stat.mode & 0o777).toString(8)} — expected 600`);
      const creds = Schema.decodeUnknownSync(CredentialsFileSchema)(await Bun.file(credentialsPath).json());
      assert.match(creds.token, OIDC_TOKEN_PATTERN, "persisted token is not an OIDC JWT");

      const authStatus = await spawnIn(env, ["whoami", "--json"]);
      assert.equal(authStatus.code, 0, `persisted whoami exited ${authStatus.code}: ${authStatus.stderr}`);
      const status = Schema.decodeUnknownSync(WhoamiSchema)(JSON.parse(authStatus.stdout.trim()));
      assert.equal(status.authenticated, true);
      assert.equal(status.source, AUTH_SOURCE_FILE);
      assertNoSecretLeak({ stdout: ptyOutput, stderr: "" }, sessionJwt);
      assertNoSecretLeak({ stdout: ptyOutput, stderr: "" }, creds.token);
    }

    async function cleanupLoginDir(env: Record<string, string>, stateDir: string, credentialsPath: string): Promise<void> {
      try {
        const credentialExists = await Bun.file(credentialsPath).exists();
        if (credentialExists) {
          const logout = await spawnIn(env, ["logout", "--json"]);
          assert.equal(logout.code, 0, `logout cleanup exited ${logout.code}: ${logout.stderr}`);
          const parsed = Schema.decodeUnknownSync(LogoutSchema)(JSON.parse(logout.stdout.trim()));
          assert.equal(parsed.credential_revoke, "ok", `logout did not revoke refresh token: ${logout.stdout}`);
        }
      } finally {
        await fs.rm(stateDir, { recursive: true, force: true });
      }
    }

    async function verifyHandshake(mode: "automatic" | "manual"): Promise<void> {
      const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), `agentsfleet-login-${mode}-`));
      const credentialsPath = path.join(stateDir, "credentials.json");
      const env = composeEnv({
        AGENTSFLEET_API_URL: apiUrl,
        AGENTSFLEET_DASHBOARD_URL: dashboardUrl,
        AGENTSFLEET_STATE_DIR: stateDir,
        NO_COLOR: "1",
      });
      try {
        const ptyOutput = await runLoginPty(mode, env);
        await assertPersistedAuth(env, credentialsPath, ptyOutput);
      } finally {
        await cleanupLoginDir(env, stateDir, credentialsPath);
      }
    }

    beforeAll(async () => {
      apiUrl = resolveAcceptanceEnv().apiUrl;
      dashboardUrl = resolveDashboardUrl(apiUrl);
      const [mintedResult, browserResult] = await Promise.allSettled([
        attachJwt(resolveClerkSecret(), { email: resolveFixtureEmail("regular") }),
        prepareSharedHandoffBrowser(dashboardUrl).then((prepared) => {
          sharedBrowser = prepared;
          return prepared;
        }),
      ]);
      const failures = [mintedResult, browserResult]
        .filter((r): r is PromiseRejectedResult => r.status === "rejected")
        .map((r) => r.reason);
      if (failures.length > 0) {
        if (sharedBrowser !== null) {
          const browserToClose = sharedBrowser;
          sharedBrowser = null;
          await browserToClose.close().catch(() => undefined);
        }
        if (failures.length === 1) throw failures[0];
        throw new AggregateError(failures, "lifecycle-after-login setup failed");
      }
      if (mintedResult.status === "fulfilled") {
        sessionJwt = mintedResult.value.sessionJwt;
        clerkUserId = mintedResult.value.clerkUserId;
      }
    });

    afterAll(async () => {
      if (sharedBrowser !== null) await sharedBrowser.close();
    });

    describe("handshake", () => {
      it("automatic and manual browser authorization → credentials.json 0600", async () => {
        const results = await Promise.allSettled([verifyHandshake("automatic"), verifyHandshake("manual")]);
        const failures = results.filter((r): r is PromiseRejectedResult => r.status === "rejected").map((r) => r.reason);
        if (failures.length === 1) throw failures[0];
        if (failures.length > 1) throw new AggregateError(failures, "browser authorization handshakes failed");
      }, HANDSHAKE_TIMEOUT_MS * 2);
    });
  });
}
