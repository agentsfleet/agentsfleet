/**
 * Real-handshake acceptance scenario — `agentsfleet login` end-to-end
 * against api-dev with a Playwright Chromium browser leg and a real pty.
 *
 *   - handshake: drive default login and `login --device-auth` in a pseudo-terminal (the
 *     device flow refuses a non-TTY stdin). Default login prints login_url, the
 *     Clerk OAuth authorize address; `--device-auth` prints verification_url and
 *     user_code for the device grant. browser.ts approves either in the
 *     signed-in browser, then the test asserts credentials.json mode 0600 +
 *     durable CLI credential shape.
 *   - immediate auth-status proof with no env API key
 *     (AGENTSFLEET_API_KEY), so credentials.json is the load-bearing source.
 *
 * Skip posture:
 *   - Live API target — AGENTSFLEET_ACCEPTANCE_TARGET must be an https URL.
 *   - Dashboard URL is *derived* from the API URL via `resolveDashboardUrl`
 *     — no separate env gate. Override via `AGENTSFLEET_ACCEPTANCE_DASHBOARD_URL`
 *     for `localhost:3000` runs.
 *
 * assertNoSecretLeak runs after every spawn, so no secret reaches the pty.
 */

import { describe, it, beforeAll, beforeEach, afterEach } from "bun:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { composeEnv, runFleetctl } from "./fixtures/cli.js";
import type { RunResult } from "./fixtures/cli.js";
import { extractLoginUrl, PtyProcess } from "./fixtures/pty.ts";
import { assertNoSecretLeak } from "./fixtures/negatives.ts";
import {
  resolveAcceptanceEnv,
  resolveClerkSecret,
  resolveDashboardUrl,
  resolveFixtureEmail,
} from "./global-setup.ts";
import { attachJwt } from "./fixtures/clerk-admin.ts";
import { completeCliAuthHandoff } from "./fixtures/browser.ts";
import { OIDC_TOKEN_PATTERN } from "../../src/constants/cli-credential.ts";

const target = process.env.AGENTSFLEET_ACCEPTANCE_TARGET ?? "";
const isLive = target.startsWith("https://");

const VERIFICATION_URL_RE = /verification_url(?:\s*[:·])?\s+(https:\/\/\S+)/i;
const USER_CODE_RE = /user_code(?:\s*[:·])?\s+([A-Z0-9-]+)/;
const CREDENTIALS_MODE = 0o600;
const HANDSHAKE_TIMEOUT_MS = 60_000;
const AUTH_SOURCE_FILE = "file" as const;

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
    let apiUrl: string = "";
    let dashboardUrl: string = "";
    let sessionJwt: string = "";
    let clerkUserId: string = "";
    let fixtureEmail: string = "";
    let stateDir: string = "";
    let baseEnv: Record<string, string> = {};
    let credentialsPath: string = "";

    async function spawn(args: ReadonlyArray<string>, extraEnv?: Record<string, string>): Promise<RunResult> {
      const env = extraEnv ? { ...baseEnv, ...extraEnv } : baseEnv;
      const result = await runFleetctl(args, { env });
      assertNoSecretLeak(result, sessionJwt);
      return result;
    }

    beforeAll(async () => {
      apiUrl = resolveAcceptanceEnv().apiUrl;
      dashboardUrl = resolveDashboardUrl(apiUrl);
      const clerkSecret = resolveClerkSecret();
      fixtureEmail = resolveFixtureEmail("regular");
      const minted = await attachJwt(clerkSecret, { email: fixtureEmail });
      sessionJwt = minted.sessionJwt;
      clerkUserId = minted.clerkUserId;
    });

    beforeEach(async () => {
      stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-login-"));
      credentialsPath = path.join(stateDir, "credentials.json");
      baseEnv = composeEnv({
        AGENTSFLEET_API_URL: apiUrl,
        AGENTSFLEET_DASHBOARD_URL: dashboardUrl,
        AGENTSFLEET_STATE_DIR: stateDir,
        NO_COLOR: "1",
        // No env API key (AGENTSFLEET_API_KEY) — every spawn proves
        // credentials.json is the load-bearing auth source.
      });
    });

    afterEach(async () => {
      if (!stateDir) return;
      const credentialExists = await fs.stat(credentialsPath).then(() => true).catch(() => false);
      if (credentialExists) {
        const logout = await spawn(["logout", "--json"]);
        assert.equal(logout.code, 0, `logout cleanup exited ${logout.code}: ${logout.stderr}`);
        const parsed: unknown = JSON.parse(logout.stdout.trim());
        const revokeStatus =
          typeof parsed === "object" && parsed !== null && "credential_revoke" in parsed
            ? parsed.credential_revoke
            : undefined;
        assert.equal(revokeStatus, "ok", `logout did not revoke refresh token: ${logout.stdout}`);
      }
      await fs.rm(stateDir, { recursive: true, force: true });
    });

    // Default login uses OAuth 2.0 PKCE loopback; --device-auth uses RFC 8628 Device Grant.
    describe("handshake", () => {
      it.each(["automatic", "manual"] as const)("%s browser authorization → credentials.json 0600", async mode => {
        const manual = mode === "manual";
        const cli = PtyProcess.spawnFleetctl(["login", ...(manual ? ["--device-auth"] : [])], { env: baseEnv });
        try {
          // The device grant prints verification_url before user_code, so the
          // output that holds the code holds both.
          const announced = await cli.waitForLine((line) =>
            manual ? USER_CODE_RE.test(line) : extractLoginUrl(line) !== null, HANDSHAKE_TIMEOUT_MS);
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
            ...(userCode === undefined ? {} : { userCode }),
            ...(videoPath === undefined ? {} : { videoPath }),
          });

          const exitCode = await cli.exited;
          assert.equal(exitCode, 0, `login exited ${exitCode}; output=${cli.output}`);
        } finally {
          cli.kill();
        }

        const stat = await fs.stat(credentialsPath);
        assert.equal(stat.mode & 0o777, CREDENTIALS_MODE, `credentials.json mode is ${(stat.mode & 0o777).toString(8)} — expected 600`);

        const creds = JSON.parse(await fs.readFile(credentialsPath, "utf8")) as { token: string };
        assert.equal(typeof creds.token, "string");
        assert.match(creds.token, OIDC_TOKEN_PATTERN, "persisted token is not an OIDC JWT");

        const authStatus = await spawn(["whoami", "--json"]);
        assert.equal(authStatus.code, 0,
          `persisted whoami exited ${authStatus.code}: ${authStatus.stderr}`);
        const status = JSON.parse(authStatus.stdout.trim()) as {
          authenticated?: boolean;
          source?: string;
        };
        assert.equal(status.authenticated, true);
        assert.equal(status.source, AUTH_SOURCE_FILE);

        // The minted browser-leg JWT must never surface on the pty.
        assertNoSecretLeak({ stdout: cli.output, stderr: "" }, sessionJwt);
        assertNoSecretLeak({ stdout: cli.output, stderr: "" }, creds.token);
      }, HANDSHAKE_TIMEOUT_MS * 2);
    });
  });
}
