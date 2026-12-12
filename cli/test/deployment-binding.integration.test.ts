// Deployment binding, end to end through runCli.
//
// The credential and the deployment that minted it are one fact, and these
// walk the operator journeys where the two can come apart: logging out and
// back in, switching deployments mid-life, and pointing a command somewhere
// the credential was never issued.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import {
  bufferStream,
  withAuthedStateDir,
  withFreshStateDir,
  cliEnv,
} from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";
import {
  clearCredentials,
  loadCredentials,
  saveCredentials,
} from "../src/lib/state.ts";
import { DEFAULT_API_URL, normalizeApiUrl } from "../src/util/url.ts";

const WS_ID = "01900000-0000-7000-8000-0000005e4e71";
const FLEET_ID = "01900000-0000-7000-8000-0000005e4e72";
const DEV = "https://api-dev.agentsfleet.net";
const CRED = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ1c2VyXzEifQ.sig_one";
const CRED_2 = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ1c2VyXzIifQ.sig_two";

// The ladder as `cli.ts` resolves it, with no flag and no environment set:
// stored deployment, else the built-in default.
const inferredTarget = (storedApiUrl: string | null): string =>
  normalizeApiUrl(storedApiUrl ?? DEFAULT_API_URL);

describe("scenario 3 — logout forgets the deployment, so the next bare login is production", () => {
  test("logout clears the stored deployment", async () => {
    await withFreshStateDir(async () => {
      await saveCredentials(process.env, {
        token: CRED,
        refresh_token: "rt_dev",
        expires_at: null,
        issuer: "https://clerk.dev.test",
        client_id: "cli_dev",
        saved_at: Date.now(),
        api_url: DEV,
      });
      expect((await loadCredentials(process.env)).api_url).toBe(DEV);

      await clearCredentials(process.env);
      expect((await loadCredentials(process.env)).api_url).toBeNull();
    });
  });

  test("with the deployment forgotten, an un-flagged invocation resolves to production", async () => {
    await withFreshStateDir(async () => {
      await saveCredentials(process.env, {
        token: CRED,
        refresh_token: "rt_dev",
        expires_at: null,
        issuer: "https://clerk.dev.test",
        client_id: "cli_dev",
        saved_at: Date.now(),
        api_url: DEV,
      });
      await clearCredentials(process.env);

      // This is what the next bare `agentsfleet login` would dial: nothing
      // names a target and nothing is stored, so the ladder falls to the
      // built-in default. Intended — logout is a full reset, not a
      // deployment-preserving sign-out.
      const stored = (await loadCredentials(process.env)).api_url;
      expect(inferredTarget(stored)).toBe(DEFAULT_API_URL);
    });
  });
});

describe("scenario 4 — switching deployments replaces the whole record", () => {
  test("a second login overwrites token, deployment and refresh token together", async () => {
    await withFreshStateDir(async () => {
      await saveCredentials(process.env, {
        token: CRED,
        refresh_token: "rt_prod",
        expires_at: null,
        issuer: "https://clerk.prod.test",
        client_id: "cli_prod",
        saved_at: Date.now(),
        api_url: DEFAULT_API_URL,
      });

      // What `login --api <dev>` persists on success.
      await saveCredentials(process.env, {
        token: CRED_2,
        refresh_token: "rt_dev",
        expires_at: null,
        issuer: "https://clerk.dev.test",
        client_id: "cli_dev",
        saved_at: Date.now(),
        api_url: DEV,
      });

      const after = await loadCredentials(process.env);
      expect(after.token).toBe(CRED_2);
      expect(after.api_url).toBe(DEV);
      expect(after.refresh_token).toBe("rt_dev");
      expect(after.refresh_token).not.toBe("rt_prod");
    });
  });

  test("after the switch, an un-flagged invocation follows the new deployment", async () => {
    await withFreshStateDir(async () => {
      await saveCredentials(process.env, {
        token: CRED_2,
        refresh_token: "rt_dev",
        expires_at: null,
        issuer: "https://clerk.dev.test",
        client_id: "cli_dev",
        saved_at: Date.now(),
        api_url: DEV,
      });
      const stored = (await loadCredentials(process.env)).api_url;
      expect(inferredTarget(stored)).toBe(DEV);
    });
  });
});

describe("scenario 5 — a named target wins, and a wrong pair fails at the server", () => {
  test("--api sends the request to the named deployment even though the credential came from another", async () => {
    await withAuthedStateDir(
      { workspaceId: WS_ID, sessionId: "sess_bind", apiUrl: DEFAULT_API_URL },
      async () => {
        const routes: MockRoutes = {
          [`GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns`]: () =>
            jsonResponse(401, {
              title: "Unauthorized",
              error_code: "UZ-AUTH-001",
              detail: "credential not recognised by this deployment",
            }),
        };
        await withMockApi(routes, async (apiUrl, calls) => {
          const out = bufferStream();
          const err = bufferStream();
          const code = await runCli(["fleet", "turns", FLEET_ID, "--api", apiUrl], {
            stdout: out.stream,
            stderr: err.stream,
            env: cliEnv(),
          });

          // The guard does NOT refuse: the operator named the target, so the
          // request goes out and the deployment that never issued the
          // credential is the one that rejects it.
          expect(calls.length).toBeGreaterThan(0);
          expect(code).not.toBe(0);

          // And the operator is told where to look.
          const text = `${out.read()}${err.read()}`;
          expect(text).toContain("agentsfleet login");
          expect(text).toContain("AGENTSFLEET_API_URL");
        });
      },
    );
  });
});
