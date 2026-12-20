// `whoami` — the render, the refusal, and the two ways a server can disappoint.

import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";
import { whoamiEffect } from "../src/commands/auth/whoami.ts";
import { USERS_ME_PATH } from "../src/lib/api-paths.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { AuthError, ServerError, type CliError } from "../src/errors/index.ts";
import {
  configLayer,
  credentialsLayer,
  failureOf,
  newCapture,
  runWith,
  type CapturedOutput,
} from "./helpers-memory-layers.ts";

const API_URL = "https://api.test.local";
const FILE_TOKEN = [
  Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
  Buffer.from(JSON.stringify({ sub: "user_whoami" })).toString("base64url"),
  "whoami_sig",
].join(".");
const ENV_TOKEN = "ak_from_env";

const IDENTITY = {
  user_id: "0193c5e1-0000-7000-8000-00000000abcd",
  email: "ada@example.com",
  display_name: "Ada Lovelace",
  tenant_id: "0193c5e0-0000-7000-8000-000000001234",
  tenant_name: "Ada's Workshop",
  credential: "session_token",
  scopes: ["fleet:read", "secret:read"],
} as const;

const httpLayer = (
  paths: string[],
  tokens: string[],
  responder: () => Effect.Effect<unknown, ServerError>,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: ((input: HttpRequestInput) => {
      paths.push(input.path);
      if (input.token) tokens.push(Redacted.value(input.token));
      return responder();
    }) as HttpClient["request"],
  });

interface RunInput {
  readonly jsonMode?: boolean;
  readonly fileToken?: string | null;
  readonly envToken?: string | null;
  readonly responder?: () => Effect.Effect<unknown, ServerError>;
}

const run = async (
  input: RunInput = {},
): Promise<{
  exit: Exit.Exit<void, CliError>;
  cap: CapturedOutput;
  paths: string[];
  tokens: string[];
}> => {
  const cap = newCapture();
  const paths: string[] = [];
  const tokens: string[] = [];
  const jsonMode = input.jsonMode ?? false;
  const responder = input.responder ?? (() => Effect.succeed(IDENTITY));
  const exit = await runWith(whoamiEffect, {
    jsonMode,
    cap,
    config: configLayer(jsonMode, {
      apiUrl: API_URL,
      accessToken:
        input.envToken === undefined || input.envToken === null
          ? Option.none()
          : Option.some(Redacted.make(input.envToken)),
    }),
    credentials: credentialsLayer(
      input.fileToken === undefined ? FILE_TOKEN : input.fileToken,
    ),
    http: httpLayer(paths, tokens, responder),
  });
  return { exit, cap, paths, tokens };
};

const hasNoStdout = (cap: CapturedOutput): boolean =>
  cap.sections.length === 0 &&
  cap.keyValues.length === 0 &&
  cap.jsons.length === 0 &&
  cap.infos.length === 0 &&
  cap.successes.length === 0;

describe("whoamiEffect", () => {
  test("reads the identity route with the stored credential and renders person, tenant, and class", async () => {
    const { exit, cap, paths, tokens } = await run();

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(paths).toEqual([USERS_ME_PATH]);
    expect(tokens).toEqual([FILE_TOKEN]);
    expect(cap.sections).toContain("Identity");
    expect(cap.keyValues[0]).toMatchObject({
      email: "ada@example.com",
      name: "Ada Lovelace",
      tenant: `Ada's Workshop (${IDENTITY.tenant_id})`,
      credential: "signed-in session",
      api_url: API_URL,
      scopes: "fleet:read, secret:read",
    });
  });

  test("an exported service key wins over the credential on disk", async () => {
    const { cap, tokens } = await run({ envToken: ENV_TOKEN });

    expect(tokens).toEqual([ENV_TOKEN]);
    expect(cap.keyValues[0]?.source).toBe("environment");
  });

  test("a missing display name renders the placeholder, never a guess", async () => {
    const { display_name: _absent, ...rest } = IDENTITY;
    const { cap } = await run({ responder: () => Effect.succeed(rest) });

    expect(cap.keyValues[0]?.name).toBe("—");
  });

  test("a person holding no capability still reads their own identity", async () => {
    const { exit, cap } = await run({
      responder: () => Effect.succeed({ ...IDENTITY, scopes: [] }),
    });

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.keyValues[0]?.scopes).toBe("none");
  });

  test("an unrecognised credential class renders as itself", async () => {
    const { cap } = await run({
      responder: () => Effect.succeed({ ...IDENTITY, credential: "future_class" }),
    });

    expect(cap.keyValues[0]?.credential).toBe("future_class");
  });

  test("--json prints the server's fields plus the resolved target", async () => {
    const { exit, cap } = await run({ jsonMode: true });

    expect(Exit.isSuccess(exit)).toBe(true);
    const payload = (cap.jsons[0] ?? {}) as Record<string, unknown>;
    expect(payload["authenticated"]).toBe(true);
    expect(payload["email"]).toBe(IDENTITY.email);
    expect(payload["tenant_name"]).toBe(IDENTITY.tenant_name);
    expect(payload["credential"]).toBe(IDENTITY.credential);
    expect(payload["api_url"]).toBe(API_URL);
  });

  test("nothing signed in refuses locally, naming login, with no request sent", async () => {
    const { exit, cap, paths } = await run({ fileToken: null });

    expect(failureOf(exit)).toBeInstanceOf(AuthError);
    expect(paths).toEqual([]);
    expect(cap.stderr.join("\n")).toContain("agentsfleet login");
  });

  test("nothing signed in answers JSON when asked for JSON", async () => {
    const { exit, cap } = await run({ fileToken: null, jsonMode: true });

    expect(Exit.isFailure(exit)).toBe(true);
    const payload = (cap.jsons[0] ?? {}) as Record<string, unknown>;
    expect(payload["authenticated"]).toBe(false);
    expect(payload["api_url"]).toBe(API_URL);
  });

  test("a server refusal fails rather than rendering a partial identity", async () => {
    const { exit, cap } = await run({
      responder: () =>
        Effect.fail(
          new ServerError({
            detail: "Authenticated subject has no user record",
            suggestion: "sign in again",
            code: "UZ-AUTH-001",
            status: 403,
            requestId: "req_xyz",
          }),
        ),
    });

    expect(Exit.isFailure(exit)).toBe(true);
    expect(hasNoStdout(cap)).toBe(true);
  });

  test("a 404 travels out with the server's own code", async () => {
    const { exit, cap } = await run({
      responder: () =>
        Effect.fail(
          new ServerError({
            detail: "not found",
            suggestion: "verify the request payload and retry",
            code: "HTTP_404",
            status: 404,
            requestId: "req_404",
          }),
        ),
    });

    expect(Exit.isFailure(exit)).toBe(true);
    const failure = failureOf(exit) as InstanceType<typeof ServerError>;
    expect(failure.code).toBe("HTTP_404");
    expect(failure.detail).toBe("not found");
    expect(failure.requestId).toBe("req_404");
    expect(hasNoStdout(cap)).toBe(true);
  });

  test("a 200 carrying no readable identity renders nothing", async () => {
    const { exit, cap } = await run({ responder: () => Effect.succeed({ email: 1 }) });

    expect(Exit.isFailure(exit)).toBe(true);
    expect(hasNoStdout(cap)).toBe(true);
  });
});
