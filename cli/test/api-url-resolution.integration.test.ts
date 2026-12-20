import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { saveCredentials } from "../src/lib/state.ts";
import {
  bufferStream,
  FIXTURE_CREDENTIAL,
  withFreshStateDir,
  cliEnv,
} from "./helpers-cli-state.ts";
import {
  asFetchOverride,
  makeHeaders,
  type ResponseLike,
} from "./helpers.ts";

const API_URL_DEV = "https://api-dev.agentsfleet.net";
const APP_URL_DEV = "https://app-dev.agentsfleet.net";
const OAUTH_ISSUER = "https://clerk.test.local";
const OAUTH_CLIENT_ID = "cli_client_fixture";

interface RecordedCall { url: string; method: string }
interface FetchRecorder {
  calls: RecordedCall[];
  fetchImpl: (url: string, options?: RequestInit) => Promise<ResponseLike>;
}

const mockResponse = (status: number, body: unknown): ResponseLike => ({
  ok: status >= 200 && status < 300,
  status,
  statusText: "",
  headers: makeHeaders([]),
  text: async () => JSON.stringify(body),
});

// An interactive-terminal stdin so `login` takes the device flow (the path
// these URL-resolution cases drive); a non-TTY login is refused before any
// fetch.
const ttyStdin = { isTTY: true } as unknown as NodeJS.ReadableStream;

function makeFetchRecorder(recorderOptions: { appUrl?: string } = {}): FetchRecorder {
  const calls: RecordedCall[] = [];
  const fetchImpl = async (
    url: string,
    options?: RequestInit,
  ): Promise<ResponseLike> => {
    calls.push({ url, method: options?.method ?? "GET" });
    if (url.endsWith("/v1/auth/cli-config")) {
      return mockResponse(200, {
        issuer: OAUTH_ISSUER,
        client_id: OAUTH_CLIENT_ID,
        app_url: recorderOptions.appUrl ?? APP_URL_DEV,
      });
    }
    if (url.endsWith("/oauth/device_authorization")) {
      return mockResponse(200, {
        device_code: "dev_code_resolution",
        user_code: "ABCD-EFGH",
        verification_uri: `${recorderOptions.appUrl ?? APP_URL_DEV}/oauth/device`,
        expires_in: 60,
        interval: 1,
      });
    }
    return mockResponse(400, { error: "access_denied" });
  };
  return { calls, fetchImpl };
}

describe("api url resolution drives every fetch from runCli", () => {
  test.each([
    {
      label: "dispatches the cli-config GET to the production default when no env or flag is set",
      args: ["login", "--device-auth", "--no-input"],
      env: {} as NodeJS.ProcessEnv,
      expectedUrl: "https://api.agentsfleet.net/v1/auth/cli-config",
      expectedOut: null as string | null,
    },
    {
      label: "honors the --api=<url> equals form at the fetch boundary",
      args: ["--api=http://localhost:4100", "login", "--device-auth", "--no-input"],
      env: {} as NodeJS.ProcessEnv,
      expectedUrl: "http://localhost:4100/v1/auth/cli-config",
      expectedOut: null,
    },
    {
      label: "honors AGENTSFLEET_API_URL env override at the fetch boundary",
      args: ["login", "--device-auth", "--no-input"],
      env: { AGENTSFLEET_API_URL: "http://localhost:3000" } as NodeJS.ProcessEnv,
      expectedUrl: "http://localhost:3000/v1/auth/cli-config",
      expectedOut: null,
    },
    {
      label: "honors --api flag over AGENTSFLEET_API_URL env at the fetch boundary",
      args: ["--api", API_URL_DEV, "login", "--device-auth", "--no-input"],
      env: { AGENTSFLEET_API_URL: "http://localhost:3000" } as NodeJS.ProcessEnv,
      expectedUrl: `${API_URL_DEV}/v1/auth/cli-config`,
      expectedOut: `${APP_URL_DEV}/oauth/device?user_code=ABCD-EFGH`,
    },
    {
      label: "strips trailing slashes from --api before composing the request URL",
      args: ["--api", "https://api.agentsfleet.net//", "login", "--device-auth", "--no-input"],
      env: {} as NodeJS.ProcessEnv,
      expectedUrl: "https://api.agentsfleet.net/v1/auth/cli-config",
      expectedOut: null,
    },
  ])("$label", async ({ args, env, expectedUrl, expectedOut }) => {
    await withFreshStateDir(async () => {
      const out = bufferStream();
      const err = bufferStream();
      const { calls, fetchImpl } = makeFetchRecorder();
      const code = await runCli(args, {
        stdout: out.stream,
        stderr: err.stream,
        stdin: ttyStdin,
        env: cliEnv(env),
        fetchImpl: asFetchOverride(fetchImpl),
      });
      expect(code).toBe(1);
      expect(calls[0]).toEqual({ url: expectedUrl, method: "GET" });
      if (expectedOut !== null) expect(out.read()).toContain(expectedOut);
    });
  });

  test("renders the API-provided app_url for device verification", async () => {
    await withFreshStateDir(async () => {
      const out = bufferStream();
      const err = bufferStream();
      const apiOwnedAppUrl = "https://app.api-owned.test";
      const { calls, fetchImpl } = makeFetchRecorder({ appUrl: apiOwnedAppUrl });
      const code = await runCli(
        [
          "--api", API_URL_DEV,
          "login", "--device-auth", "--no-input",
        ],
        {
          stdout: out.stream,
          stderr: err.stream,
          stdin: ttyStdin,
          env: cliEnv(),
          fetchImpl: asFetchOverride(fetchImpl),
        },
      );
      expect(code).toBe(1);
      expect(calls[0]).toEqual({ url: `${API_URL_DEV}/v1/auth/cli-config`, method: "GET" });
      expect(out.read()).toContain(`${apiOwnedAppUrl}/oauth/device?user_code=ABCD-EFGH`);
    });
  });

  // Full precedence-chain matrix. The bug fixed in bb1ca7c9 lived in the
  // cross-module short-circuit between the global-arg parser and creds
  // resolution — unit tests on the parser alone could not catch it. This
  // 16-case matrix walks every combination of (--api flag, AGENTSFLEET_API_URL
  // env, ambient unprefixed API_URL env, creds.api_url persisted) and asserts
  // the resolved URL drives the actual outbound fetch through runCli dispatch.
  //
  // `aenv` sets a bare API_URL. It is NOT a resolution source — the
  // unprefixed alias was removed as off-brand — so these cases double as the
  // regression guard that an ambient API_URL is ignored, never resolved.
  describe("full precedence matrix", () => {
    const FLAG = "https://flag.example";
    const ZENV = "https://fleet-env.example";
    const AENV = "https://api-url-env.example";
    const CREDS = "https://saved-creds.example";
    const DEFAULT = "https://api.agentsfleet.net";

    interface MatrixCase {
      set: { flag: 0 | 1; zenv: 0 | 1; aenv: 0 | 1; creds: 0 | 1 };
      expected: string;
    }

    const cases: MatrixCase[] = [
      // Flag set → flag wins regardless of all four other inputs.
      { set: { flag: 1, zenv: 1, aenv: 1, creds: 1 }, expected: FLAG },
      { set: { flag: 1, zenv: 1, aenv: 1, creds: 0 }, expected: FLAG },
      { set: { flag: 1, zenv: 1, aenv: 0, creds: 1 }, expected: FLAG },
      { set: { flag: 1, zenv: 1, aenv: 0, creds: 0 }, expected: FLAG },
      { set: { flag: 1, zenv: 0, aenv: 1, creds: 1 }, expected: FLAG },
      { set: { flag: 1, zenv: 0, aenv: 1, creds: 0 }, expected: FLAG },
      { set: { flag: 1, zenv: 0, aenv: 0, creds: 1 }, expected: FLAG },
      { set: { flag: 1, zenv: 0, aenv: 0, creds: 0 }, expected: FLAG },
      // Flag unset, AGENTSFLEET_API_URL set → it wins; the ambient API_URL
      // alongside it is ignored either way.
      { set: { flag: 0, zenv: 1, aenv: 1, creds: 1 }, expected: ZENV },
      { set: { flag: 0, zenv: 1, aenv: 1, creds: 0 }, expected: ZENV },
      { set: { flag: 0, zenv: 1, aenv: 0, creds: 1 }, expected: ZENV },
      { set: { flag: 0, zenv: 1, aenv: 0, creds: 0 }, expected: ZENV },
      // Flag + AGENTSFLEET_API_URL unset, only a bare API_URL set → the alias
      // is ignored, so resolution falls through to creds.api_url, then DEFAULT.
      { set: { flag: 0, zenv: 0, aenv: 1, creds: 1 }, expected: CREDS },
      { set: { flag: 0, zenv: 0, aenv: 1, creds: 0 }, expected: DEFAULT },
      // Only creds set → creds.api_url wins over default. (This is the leg
      // the original bug short-circuited.)
      { set: { flag: 0, zenv: 0, aenv: 0, creds: 1 }, expected: CREDS },
      // Nothing explicit set → DEFAULT_API_URL.
      { set: { flag: 0, zenv: 0, aenv: 0, creds: 0 }, expected: DEFAULT },
    ];

    for (const c of cases) {
      const setNames = Object.entries(c.set)
        .filter(([, v]) => v === 1)
        .map(([k]) => k);
      const label = setNames.length === 0 ? "nothing set" : setNames.join(" + ");
      test(`${label} → ${c.expected}`, async () => {
        await withFreshStateDir(async () => {
          await saveCredentials(process.env, {
            token: FIXTURE_CREDENTIAL,
            refresh_token: null,
            expires_at: null,
            issuer: null,
            client_id: null,
            saved_at: Date.now(),
            api_url: c.set.creds === 1 ? CREDS : null,
          });
          const env: NodeJS.ProcessEnv = cliEnv();
          if (c.set.zenv === 1) env.AGENTSFLEET_API_URL = ZENV;
          if (c.set.aenv === 1) env.API_URL = AENV;
          const argv = c.set.flag === 1 ? ["--api", FLAG, "doctor"] : ["doctor"];

          const out = bufferStream();
          const err = bufferStream();
          const calls: { url: string }[] = [];
          const fetchImpl = async (url: string): Promise<ResponseLike> => {
            calls.push({ url });
            return mockResponse(200, { status: "ok" });
          };

          await runCli(argv, {
            stdout: out.stream,
            stderr: err.stream,
            env,
            fetchImpl: asFetchOverride(fetchImpl),
          });
          expect(calls.length).toBeGreaterThan(0);
          expect(calls[0]?.url).toBe(`${c.expected}/healthz`);
        });
      });
    }
  });
});
