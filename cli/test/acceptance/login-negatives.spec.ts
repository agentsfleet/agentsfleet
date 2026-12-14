/**
 * Login negative + alternate-auth acceptance scenarios for `agentsfleet`.
 *
 * Covers the failure and non-browser auth paths the happy-path login spec
 * (`lifecycle-after-login.spec.ts`) does not:
 *
 *   1. `login --token` → rejected as an unknown option (the flag is gone;
 *      AGENTSFLEET_API_KEY serves unattended callers).
 *   2. piped-stdin seeding → also removed; a non-TTY login fails fast and
 *      names the environment variable.
 *   3. `login --no-input` while already authed → aborts loudly (exit 130),
 *      existing credential untouched.
 *   4. `logout` after a token login → a subsequent read command is
 *      auth-required (non-zero).
 *   5. `whoami` before login → unauthenticated; after → shows identity and source.
 *
 * Live-only: the whole suite registers only when AGENTSFLEET_ACCEPTANCE_TARGET
 * is an https URL — the token paths validate against the live /me probe. Without the gate
 * every test skips cleanly (matches the unit-test runner's local invariant).
 *
 * WS-E #C1 regression: assertNoSecretLeak fires after every spawn.
 */

import { describe, it, beforeAll, afterAll, beforeEach } from "bun:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { composeEnv, runFleetctl } from "./fixtures/cli.js";
import type { RunResult } from "./fixtures/cli.js";
import { assertNoSecretLeak } from "./fixtures/negatives.ts";
import { resolveAcceptanceEnv, resolveClerkSecret, resolveFixtureEmail } from "./global-setup.ts";
import { attachJwt } from "./fixtures/clerk-admin.ts";
import {
  CREDENTIALS_FILENAME,
  credentialHasToken,
  credentialsExist,
  readCredentials,
} from "./fixtures/login-negatives-ops.ts";

const target = process.env.AGENTSFLEET_ACCEPTANCE_TARGET ?? "";
const isLive = target.startsWith("https://");

const AUTH_REQUIRED_RE = /not authenticated|UZ-AUTH|run .*login/i;

// Argv verbs + flags hoisted per RULE UFS (any literal used >= 2x is a
// named const). The subcommand names + flag spellings are the wire contract
// asserted against src/program/cli-tree.ts.
const CMD_LOGIN = "login" as const;
const CMD_LOGOUT = "logout" as const;
const CMD_WHOAMI = "whoami" as const;
const CMD_WORKSPACE = "workspace" as const;
const SUB_LIST = "list" as const;
const FLAG_JSON = "--json" as const;
const FLAG_TOKEN = "--token" as const;
const FLAG_NO_INPUT = "--no-input" as const;
const AUTH_REQUIRED_CODE = "AUTH_REQUIRED" as const;
const SOURCE_FILE = "file" as const;

if (!isLive) {
  describe("login-negatives.spec.ts", () => {
    it.skip("requires AGENTSFLEET_ACCEPTANCE_TARGET to be an https URL", () => {});
  });
} else {
  describe("login-negatives — failure + alternate-auth paths", () => {
    let apiUrl: string = "";
    let sessionJwt: string = "";
    let fixtureEmail: string = "";
    let stateDir: string = "";
    let baseEnv: Record<string, string> = {};
    let credentialsPath: string = "";

    async function spawn(
      args: ReadonlyArray<string>,
      extra?: { env?: Record<string, string>; stdin?: string },
    ): Promise<RunResult> {
      const env = extra?.env ? { ...baseEnv, ...extra.env } : baseEnv;
      const opts = extra?.stdin !== undefined ? { env, stdin: extra.stdin } : { env };
      const result = await runFleetctl(args, opts);
      assertNoSecretLeak(result, sessionJwt);
      return result;
    }

    async function freshStateDir(): Promise<void> {
      // Each token-path scenario starts from an empty state dir so an
      // earlier persisted credential never masks a missing write.
      await fs.rm(credentialsPath, { force: true });
    }

    // Seeds a persisted credential without going through `login`. The
    // scenarios below used to reach this state with `login --token <jwt>`;
    // that flag is gone, and the device flow needs a human, so the Clerk
    // session JWT is written directly matching pure OIDC login persistence.
    async function seedCredential(): Promise<string> {
      await fs.writeFile(
        credentialsPath,
        JSON.stringify({
          token: sessionJwt,
          refresh_token: null,
          expires_at: null,
          issuer: null,
          client_id: null,
          saved_at: Date.now(),
          api_url: apiUrl,
        }),
        { mode: 0o600 },
      );
      return sessionJwt;
    }

    beforeAll(async () => {
      apiUrl = resolveAcceptanceEnv().apiUrl;
      const clerkSecret = resolveClerkSecret();
      fixtureEmail = resolveFixtureEmail("regular");
      const minted = await attachJwt(clerkSecret, { email: fixtureEmail });
      sessionJwt = minted.sessionJwt;

      stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-login-neg-"));
      credentialsPath = path.join(stateDir, CREDENTIALS_FILENAME);
      baseEnv = composeEnv({
        AGENTSFLEET_API_URL: apiUrl,
        AGENTSFLEET_STATE_DIR: stateDir,
        NO_COLOR: "1",
        // No env API key (AGENTSFLEET_API_KEY) — these scenarios seed
        // credentials.json directly and prove it is the load-bearing auth
        // source, so an env key would mask exactly what they assert.
      });
    });

    afterAll(async () => {
      if (stateDir) await fs.rm(stateDir, { recursive: true, force: true });
    });

    // 5a — `whoami` with no credentials is unauthenticated. The
    // preAction auth-guard exempts only `login`, so `whoami` fails the
    // guard (AUTH_REQUIRED on stderr) before reaching whoamiEffect — the
    // observable "unauthenticated" contract for a credential-less invocation.
    describe("whoami before login", () => {
      beforeEach(freshStateDir);

      it("whoami --json → AUTH_REQUIRED, non-zero", async () => {
        const result = await spawn([CMD_WHOAMI, FLAG_JSON]);
        assert.notEqual(result.code, 0, `whoami should fail unauth; stdout=${result.stdout}`);
        const parsed = JSON.parse(result.stderr.trim()) as { error?: { code?: string } };
        assert.equal(parsed.error?.code, AUTH_REQUIRED_CODE,
          `expected ${AUTH_REQUIRED_CODE} on stderr; got stderr=${result.stderr} stdout=${result.stdout}`);
      });
    });

    // 1 — the retired direct path. `--token` is removed, so the flag must
    // now be refused as an unknown option rather than parsed and ignored,
    // which would look like a successful login that wrote nothing.
    describe("login --token (removed)", () => {
      beforeEach(freshStateDir);

      it("is rejected as an unknown option and persists nothing", async () => {
        const result = await spawn([CMD_LOGIN, FLAG_TOKEN, "ak_whatever", FLAG_JSON]);
        assert.notEqual(result.code, 0, `removed flag must not succeed: ${result.stdout}`);
        // Asserted on the stable `--json` code rather than the parser's English.
        // The invocation asks for JSON, so the code is the contract a caller
        // switches on; the prose beside it is free to be reworded.
        assert.match(result.stderr, /UNKNOWN_OPTION/, `expected the unknown-option code: ${result.stderr}`);
        assert.match(result.stderr, /--token/, `the refusal must name the flag: ${result.stderr}`);
        assert.equal(await credentialsExist(credentialsPath), false,
          "a rejected flag must leave no credential behind");
      });
    });

    // 5b — `whoami` after a token login surfaces the identity and its source.
    describe("whoami after login", () => {
      beforeEach(freshStateDir);

      it("whoami --json → authenticated:true, source file", async () => {
        await seedCredential();
        const result = await spawn([CMD_WHOAMI, FLAG_JSON]);
        assert.equal(result.code, 0, `whoami exited ${result.code}: ${result.stderr}`);
        const parsed = JSON.parse(result.stdout.trim()) as { authenticated?: boolean; source?: string };
        assert.equal(parsed.authenticated, true, `expected authenticated:true; got ${result.stdout}`);
        assert.equal(parsed.source, SOURCE_FILE, `expected source:${SOURCE_FILE}; got ${result.stdout}`);
      });
    });

    // 2 — piped stdin was the second seeding source and went with the flag.
    // A non-TTY login now fails fast pointing at the environment variable.
    describe("login with piped-stdin token (removed)", () => {
      beforeEach(freshStateDir);

      it("seeds nothing and names AGENTSFLEET_API_KEY instead", async () => {
        const result = await spawn([CMD_LOGIN, FLAG_JSON], { stdin: sessionJwt });
        assert.notEqual(result.code, 0, `piped seeding must not succeed: ${result.stdout}`);
        assert.match(`${result.stderr}${result.stdout}`, /AGENTSFLEET_API_KEY/,
          `expected env-var guidance: ${result.stderr}`);
        assert.equal(await credentialsExist(credentialsPath), false,
          "a refused login must leave no credential behind");
      });
    });

    // 3 — already-authed + `--no-input` aborts loudly; existing cred kept.
    describe("login --no-input while already authed", () => {
      beforeEach(freshStateDir);

      it("aborts non-zero and leaves the existing credential untouched", async () => {
        await seedCredential();
        const before = await readCredentials(credentialsPath);
        assert.ok(before?.token, "precondition: a credential must be persisted before the abort test");

        // --no-input + no --force + existing credential → idempotencyCheck
        // refuses to overwrite and exits via InterruptedError (130). Pass an
        // empty stdin so the non-TTY pipe carries no token to resolve.
        const result = await spawn([CMD_LOGIN, FLAG_NO_INPUT], { stdin: "" });
        assert.notEqual(result.code, 0, `already-authed --no-input must abort; got 0: ${result.stdout}`);

        const after = await readCredentials(credentialsPath);
        assert.equal(after?.token, before?.token, "existing credential must survive the aborted re-login");
      });
    });

    // 4 — logout clears the credential; a follow-on read is auth-required.
    describe("logout then read command", () => {
      beforeEach(freshStateDir);

      it("workspace list --json fails auth-required after logout", async () => {
        await seedCredential();

        const logout = await spawn([CMD_LOGOUT, FLAG_JSON]);
        assert.equal(logout.code, 0, `logout exited ${logout.code}: ${logout.stderr}`);
        // `clearCredentials` overwrites the record with token:null rather than
        // unlinking the file — the post-logout contract is "no usable token",
        // not "file gone". Assert token-emptiness, not absence.
        assert.equal(await credentialHasToken(credentialsPath), false,
          "logout must clear the persisted token");

        // With no env API key (AGENTSFLEET_API_KEY) and credentials.json
        // cleared, a protected read must fail the auth guard rather than hit
        // the API.
        const read = await spawn([CMD_WORKSPACE, SUB_LIST, FLAG_JSON]);
        assert.notEqual(read.code, 0, `post-logout read must be auth-required; got 0: ${read.stdout}`);
        assert.match(`${read.stderr}\n${read.stdout}`, AUTH_REQUIRED_RE,
          `expected an auth-required stem; got stderr=${read.stderr} stdout=${read.stdout}`);
      });
    });
  });
}
