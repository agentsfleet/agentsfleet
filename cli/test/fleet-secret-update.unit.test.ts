// `agentsfleet secrets update` — whole-body replace over one PUT.
//
// The value under test is a credential, so the assertions are as much about
// what does NOT happen as what does: no request on a rejected invocation, no
// secret bytes in either renderer's output, and exactly one PUT on the happy
// path — a preflight GET or a DELETE+POST pair would each reopen the window
// the command exists to remove.

import { describe, test, expect, mock } from "bun:test";
import { Effect, Exit, Layer } from "effect";

import { secretUpdateEffectFromFlags } from "../src/commands/secret/secret.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { ServerError, ValidationError, type CliError } from "../src/errors/index.ts";
import {
  failureOf,
  newCapture,
  runWith,
  workspacesLayer,
  type CapturedOutput,
} from "./helpers-memory-layers.ts";

const WS_ID = "ws_unit_update_test";
const SECRET_NAME = "acme";
const NEW_TOKEN = "ghp-updated-DO-NOT-LEAK-4b7f";
const ITEM_PATH = `/v1/workspaces/${WS_ID}/secrets/${SECRET_NAME}`;

interface Sent {
  readonly path: string;
  readonly method?: string | undefined;
  readonly body?: unknown;
}

/** Records every request the command issues, so a test can assert the ledger
 *  is exactly what it should be — including that it is empty. */
const makeRecordingHttp = (
  sent: Sent[],
  responder?: () => Effect.Effect<unknown, CliError>,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: ((input: Sent) => {
      sent.push({ path: input.path, method: input.method, body: input.body });
      return responder ? responder() : Effect.succeed({ name: SECRET_NAME });
    }) as HttpClient["request"],
  });

const runUpdate = async (
  flags: Parameters<typeof secretUpdateEffectFromFlags>[0],
  opts: {
    jsonMode?: boolean;
    responder?: () => Effect.Effect<unknown, CliError>;
  } = {},
): Promise<{ exit: Exit.Exit<void, CliError>; cap: CapturedOutput; sent: Sent[] }> => {
  const cap = newCapture();
  const sent: Sent[] = [];
  const exit = await runWith(secretUpdateEffectFromFlags(flags), {
    jsonMode: opts.jsonMode,
    http: makeRecordingHttp(sent, opts.responder),
    cap,
    workspaces: workspacesLayer(WS_ID),
  });
  return { exit, cap, sent };
};

const withStdin = async <T>(text: string, fn: () => Promise<T>): Promise<T> => {
  const original = Bun.stdin.text.bind(Bun.stdin);
  Bun.stdin.text = mock(() => Promise.resolve(text));
  try {
    return await fn();
  } finally {
    Bun.stdin.text = original;
  }
};

describe("test_secret_update_sends_single_put", () => {
  test("issues exactly one PUT carrying the whole body, prints no secret bytes, and issues no read/delete around it", async () => {
    const { exit, cap, sent } = await runUpdate({
      name: SECRET_NAME,
      data: `{"token":"${NEW_TOKEN}"}`,
    });

    expect(Exit.isSuccess(exit)).toBe(true);
    // The ledger is the assertion. A preflight GET or a DELETE+POST pair would
    // each reopen the window this command exists to close.
    expect(sent.map((s) => `${s.method} ${s.path}`)).toEqual([`PUT ${ITEM_PATH}`]);
    expect(sent[0]?.body).toEqual({ data: { token: NEW_TOKEN } });
    expect(cap.successes.join("\n")).toMatch(/updated/i);
    expect(JSON.stringify(cap)).not.toContain(NEW_TOKEN);
  });

  test("the typed custom-endpoint flags compose the same replacement body create composes", async () => {
    const { exit, sent } = await runUpdate({
      name: SECRET_NAME,
      provider: "openai-compatible",
      baseUrl: "https://gw.example.com/v1",
      model: "kimi-k2.6",
      apiKey: NEW_TOKEN,
    });

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(sent[0]?.body).toEqual({
      data: {
        provider: "openai-compatible",
        base_url: "https://gw.example.com/v1",
        model: "kimi-k2.6",
        api_key: NEW_TOKEN,
      },
    });
  });
});

describe("test_secret_update_body_sources_and_validation", () => {
  test.each([
    {
      label: "an absent --data (and no typed flags) fails before anything is sent",
      flags: { name: SECRET_NAME },
      suggestion: null,
    },
    {
      label: "an absent name fails before anything is sent",
      flags: { data: '{"k":"v"}' },
      suggestion: /secrets update/,
    },
    {
      label: "a non-object --data fails before anything is sent",
      flags: { name: SECRET_NAME, data: '"just-a-string"' },
      suggestion: null,
    },
    {
      label: "--data together with the typed flags is rejected, and nothing is sent",
      flags: { name: SECRET_NAME, data: '{"k":"v"}', provider: "anthropic", apiKey: "x", model: "m" },
      suggestion: null,
    },
  ])("$label", async ({ flags, suggestion }) => {
    const { exit, sent } = await runUpdate(flags);
    expect(Exit.isFailure(exit)).toBe(true);
    if (suggestion !== null) {
      const err = failureOf(exit);
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.suggestion).toMatch(suggestion);
      }
    }
    expect(sent).toEqual([]);
  });

  test("--data=@- reads the replacement body from stdin", async () => {
    await withStdin(`{"token":"${NEW_TOKEN}"}`, async () => {
      const { exit, sent } = await runUpdate({ name: SECRET_NAME, data: "@-" });
      expect(Exit.isSuccess(exit)).toBe(true);
      expect(sent[0]?.body).toEqual({ data: { token: NEW_TOKEN } });
    });
  });
});

describe("test_secret_update_output_modes_omit_secret", () => {
  test("JSON mode emits status and name only — never the body", async () => {
    const { exit, cap } = await runUpdate(
      { name: SECRET_NAME, data: `{"token":"${NEW_TOKEN}"}` },
      { jsonMode: true },
    );

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons[0]).toEqual({ status: "updated", name: SECRET_NAME });
    expect(JSON.stringify(cap)).not.toContain(NEW_TOKEN);
  });
});

describe("test_secret_update_renders_missing_secret", () => {
  test("a UZ-VAULT-003 from the route fails the command after exactly one attempt", async () => {
    const { exit, cap, sent } = await runUpdate(
      { name: SECRET_NAME, data: `{"token":"${NEW_TOKEN}"}` },
      {
        responder: () =>
          Effect.fail(
            new ServerError({
              status: 404,
              code: "UZ-VAULT-003",
              detail: "secret not found in this workspace",
              suggestion: "list available with: agentsfleet secrets list",
              requestId: null,
            }),
          ),
      },
    );

    expect(Exit.isFailure(exit)).toBe(true);
    // The PUT was attempted exactly once; a failure must not become a retry
    // loop against a credential endpoint.
    expect(sent).toHaveLength(1);
    expect(cap.successes.join("\n")).not.toMatch(/updated/i);
  });
});
