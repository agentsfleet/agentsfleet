// End-to-end config-precedence coverage observed AT THE WIRE.
//
// The pure resolvers are already unit/integration-tested in isolation and
// this file deliberately does NOT re-walk them:
//   - test/services-http-client.unit.test.ts → resolveToken (the pure
//     env-API-key-vs-stored-login precedence picker).
//   - test/api-url-resolution.integration.test.ts → the 16-case
//     (--api / AGENTSFLEET_API_URL / API_URL / creds.api_url / default)
//     API-URL matrix, driven through `doctor` /healthz.
//
// What this file pins instead is the *cross-layer* behaviour a pure resolver
// test can't see — what the other command surfaces actually emit once every
// layer composes (cli.ts global resolve → ctx → Effect CliConfig override →
// workspace-guards.resolveAuthToken → HttpClient). The mock records every
// inbound request (host + Authorization header + path), so each precedence
// rung is asserted on the actual side effect.
//
//   (a) API URL: flag > AGENTSFLEET_API_URL env > API_URL env > creds.api_url
//       > default — observed on an *authed, workspace-scoped* command (`list`,
//       cli-tree-fleet.ts) via the inbound Host header, not just the `doctor`
//       probe. (resolveGlobalApiUrl in cli.ts L91, normalizeApiUrl in url.ts.)
//   (b) Auth token: which Bearer the CLI actually sends. The headline
//       behaviour is non-obvious: the Effect-layer
//       `resolveToken(config.accessToken, storedToken)`
//       (services/http-client.ts) is env-first, so the env-slot service
//       API key (AGENTSFLEET_API_KEY) WINS over the on-disk login token at
//       the wire. The on-disk login token reaches the wire only when no env
//       API key is set.
//   (c) Active workspace: the --workspace flag overrides the persisted
//       current_workspace_id in the request path; absent the flag the
//       persisted id is used.
//
// `list` makes exactly one `http.request` (no client-side pagination loop —
// src/commands/fleet/list.ts), so every test pins `calls` to length 1: the
// side-effect ledger is asserted in full, not just `calls[0]`, so a stray
// retry or duplicate request can't hide behind a first-element check.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { saveCredentials, saveWorkspaces } from "../src/lib/state.ts";
import { FIXTURE_CREDENTIAL, bufferStream, withAuthedStateDir, withFreshStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

// `list` (top-level, cli-tree-fleet.ts) is the authed, workspace-scoped
// surface under test — it GETs /v1/workspaces/<wsId>/fleets with a Bearer
// header and honours --workspace.
const LIST = "list" as const;
const FLEET = "fleet" as const;
const FLAG_API = "--api" as const;
const FLAG_WORKSPACE = "--workspace" as const;

// Persisted (current_workspace_id) vs the --workspace override target.
// Both are real uuidv7 values — parseIdOption (src/program/validators.ts)
// rejects anything else, so a malformed id would fail before the wire.
const WS_PERSISTED = "01900000-0000-7000-8000-0000000ab1de";
const WS_OVERRIDE = "01900000-0000-7000-8000-0000000fffff";

// The on-disk value is an OIDC id_token JWT shape
// services/credentials.ts validates on load. Built programmatically so this
// file holds no high-entropy literal.
const DISK_TOKEN = FIXTURE_CREDENTIAL;
const ENV_API_KEY = "ak_envkey_fixture";

// A creds.api_url that can never answer: if a precedence rung wrongly lets it
// win, the request never reaches the mock and `calls` is empty — a louder,
// more specific failure than a wrong-host assertion.
const UNROUTABLE_CREDS_URL = "http://127.0.0.1:1/stale-creds";
// An AGENTSFLEET_API_URL / API_URL value that must lose to a higher rung.
// Same unroutable trick: if it wrongly wins, the mock sees nothing.
const UNROUTABLE_ENV_URL = "http://127.0.0.1:1/stale-env";

const AUTH_HEADER = "authorization" as const;
const HOST_HEADER = "host" as const;
const BEARER_PREFIX = "Bearer " as const;
const EMPTY_LIST = { items: [], next_cursor: null } as const;

// Single source of the wire path for a `list` against a workspace — used
// both to register the mock route and to assert the inbound path, so the
// route key and the expectation can never drift apart.
const fleetsPath = (wsId: string): string => `/v1/workspaces/${wsId}/fleets`;
const bearer = (token: string): string => `${BEARER_PREFIX}${token}`;

// Routes that answer a `list` against an arbitrary workspace id with an
// empty fleet set, so the command exits 0 and we can read the side-effect
// ledger rather than an error path.
function listRoutes(...wsIds: ReadonlyArray<string>): MockRoutes {
  const routes: MockRoutes = {};
  for (const wsId of wsIds) {
    routes[`GET ${fleetsPath(wsId)}`] = () => jsonResponse(200, EMPTY_LIST);
  }
  return routes;
}

async function seedCreds(apiUrl: string | null): Promise<void> {
  await saveCredentials(process.env, {
    token: DISK_TOKEN,
    refresh_token: null,
    expires_at: null,
    issuer: null,
    client_id: null,
    saved_at: Date.now(),
    api_url: apiUrl,
  });
}

const runList = (opts: {
  wsIds?: ReadonlyArray<string>;
  buildArgs?: (apiUrl: string) => string[];
  buildEnv?: (apiUrl: string) => NodeJS.ProcessEnv;
  credsApiUrl?: (apiUrl: string) => string | null;
}) =>
  withAuthedStateDir({ workspaceId: WS_PERSISTED, token: DISK_TOKEN }, () =>
    withMockApi(listRoutes(...(opts.wsIds ?? [WS_PERSISTED])), async (apiUrl, calls) => {
      if (opts.credsApiUrl !== undefined) await seedCreds(opts.credsApiUrl(apiUrl));
      const out = bufferStream();
      const err = bufferStream();
      const code = await runCli(opts.buildArgs ? opts.buildArgs(apiUrl) : [FLEET, LIST], {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv(opts.buildEnv ? opts.buildEnv(apiUrl) : { AGENTSFLEET_API_URL: apiUrl }),
      });
      return { code, apiUrl, calls };
    }),
  );

describe("config precedence — API URL at the wire (authed list)", () => {
  test.each([
    {
      label: "creds.api_url drives the request host when no --api flag and no env override",
      credsApiUrl: (apiUrl: string) => apiUrl,
      buildArgs: () => [FLEET, LIST],
      buildEnv: () => ({}),
    },
    {
      label: "AGENTSFLEET_API_URL env beats a stale creds.api_url at the wire",
      credsApiUrl: () => UNROUTABLE_CREDS_URL,
      buildArgs: () => [FLEET, LIST],
      buildEnv: (apiUrl: string) => ({ AGENTSFLEET_API_URL: apiUrl }),
    },
    {
      label: "AGENTSFLEET_API_URL env beats API_URL env at the wire",
      credsApiUrl: () => UNROUTABLE_CREDS_URL,
      buildArgs: () => [FLEET, LIST],
      buildEnv: (apiUrl: string) => ({ AGENTSFLEET_API_URL: apiUrl, API_URL: UNROUTABLE_ENV_URL }),
    },
    {
      label: "--api flag beats both env vars and a stale creds.api_url at the wire",
      credsApiUrl: () => UNROUTABLE_CREDS_URL,
      buildArgs: (apiUrl: string) => [FLAG_API, apiUrl, FLEET, LIST],
      buildEnv: () => ({ AGENTSFLEET_API_URL: UNROUTABLE_ENV_URL, API_URL: UNROUTABLE_ENV_URL }),
    },
  ])("$label", async ({ credsApiUrl, buildArgs, buildEnv }) => {
    const { code, apiUrl, calls } = await runList({ credsApiUrl, buildArgs, buildEnv });
    expect(code).toBe(0);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.headers[HOST_HEADER]).toBe(new URL(apiUrl).host);
    expect(calls[0]?.path).toBe(fleetsPath(WS_PERSISTED));
  });
});

describe("config precedence — auth token Bearer at the wire (authed list)", () => {
  test("env AGENTSFLEET_API_KEY WINS over the on-disk login token at the wire", async () => {
    // Both credentials present: a stored login JWT on disk (seeded) plus an
    // exported service API key. resolveToken's env-first precedence sends
    // the API key as the wire Bearer, overriding the on-disk login.
    const { code, calls } = await runList({
      buildEnv: (apiUrl) => ({ AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_API_KEY: ENV_API_KEY }),
    });
    expect(code).toBe(0);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.headers[AUTH_HEADER]).toBe(bearer(ENV_API_KEY));
    expect(calls[0]?.headers[AUTH_HEADER]).not.toBe(bearer(DISK_TOKEN));
  });

  test("the on-disk login token reaches the wire when no API key is set", async () => {
    // Env slot empty → resolveToken falls through to the file-slot login.
    const { code, calls } = await runList({});
    expect(code).toBe(0);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.headers[AUTH_HEADER]).toBe(bearer(DISK_TOKEN));
  });

  test("AGENTSFLEET_API_KEY authenticates the wire with no on-disk login (machine path)", async () => {
    await withFreshStateDir(async () => {
      // Logged-out on disk (no credentials.json token) but a workspace is
      // selected so `list` is workspace-resolvable. The exported API key is
      // the only credential — the env slot carries it to the wire.
      await saveWorkspaces(process.env, {
        current_workspace_id: WS_PERSISTED,
        items: [{ workspace_id: WS_PERSISTED, name: "ws", created_at: new Date().toISOString() }],
      });
      await withMockApi(listRoutes(WS_PERSISTED), async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli([FLEET, LIST], {
          stdout: out.stream,
          stderr: err.stream,
          env: cliEnv({ AGENTSFLEET_API_URL: apiUrl, AGENTSFLEET_API_KEY: ENV_API_KEY }),
        });
        expect(code).toBe(0);
        expect(calls).toHaveLength(1);
        expect(calls[0]?.headers[AUTH_HEADER]).toBe(bearer(ENV_API_KEY));
      });
    });
  });
});

describe("config precedence — active workspace in the request path (authed list)", () => {
  test("--workspace flag overrides the persisted current_workspace_id in the path", async () => {
    // Mock both ids so a wrong-precedence call still resolves (200) and
    // the assertion — not a 404 — is what fails on regression.
    const { code, calls } = await runList({
      wsIds: [WS_PERSISTED, WS_OVERRIDE],
      buildArgs: () => [FLEET, LIST, FLAG_WORKSPACE, WS_OVERRIDE],
    });
    expect(code).toBe(0);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.path).toBe(fleetsPath(WS_OVERRIDE));
    // The persisted id must NOT have been used.
    expect(calls.every((c) => c.path !== fleetsPath(WS_PERSISTED))).toBe(true);
  });
});
