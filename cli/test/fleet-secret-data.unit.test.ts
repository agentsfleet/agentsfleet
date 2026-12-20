// Unit tests for parseDataObject error paths and resolveDataSource missing-data
// path in fleet_secret.ts. Also covers the JSON-mode already-exists skip output
// path, driven by the endpoint's `UZ-VAULT-005` rather than by a preflight read.

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer } from "effect";

import { secretAddEffectFromFlags } from "../src/commands/secret/secret.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { ServerError, ValidationError } from "../src/errors/index.ts";
import {
  failureOf,
  httpLayerFailing,
  httpLayerReturning,
  newCapture,
  runWith,
} from "./helpers-memory-layers.ts";

const runAdd = (
  flags: Parameters<typeof secretAddEffectFromFlags>[0],
  opts: { jsonMode?: boolean; http?: Layer.Layer<HttpClient> } = {},
) => {
  const cap = newCapture();
  return runWith(secretAddEffectFromFlags(flags), {
    jsonMode: opts.jsonMode,
    http: opts.http ?? httpLayerReturning({}),
    cap,
  }).then((exit) => ({ exit, cap }));
};

// ---------------------------------------------------------------------------
// parseDataObject & resolveDataSource ValidationError paths
// ---------------------------------------------------------------------------

describe("parseDataObject and resolveDataSource validation", () => {
  test.each([
    { label: "--data is invalid JSON", data: "not-json", detail: /not valid JSON/i },
    { label: "--data is a JSON string scalar", data: '"just-a-string"', detail: /JSON object/i },
    { label: "--data is a JSON array", data: "[1,2,3]", detail: /JSON object/i },
    { label: "--data is a JSON null", data: "null", detail: /JSON object/i },
    { label: "--data is an empty JSON object", data: "{}", detail: /non-empty/i },
    { label: "data flag is absent", data: undefined, detail: /missing|--data/i },
    { label: "data flag is empty string", data: "", detail: /missing|--data/i },
  ])("fails with ValidationError when $label", async ({ data, detail }) => {
    const { exit } = await runAdd({ name: "k", data });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(detail);
    }
  });
});

// ---------------------------------------------------------------------------
// JSON-mode already-exists skip and stored paths
// ---------------------------------------------------------------------------

describe("secretAddEffectFromFlags JSON-mode already-exists", () => {
  test("emits JSON skipped payload when the endpoint reports the name taken", async () => {
    const { exit, cap } = await runAdd(
      { name: "k", data: '{"x":1}' },
      {
        jsonMode: true,
        http: httpLayerFailing(
          new ServerError({
            detail: "Secret name already taken",
            suggestion: "verify the request payload and retry",
            code: "UZ-VAULT-005",
            status: 409,
            requestId: null,
          }),
        ),
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons[0]).toEqual({ status: "skipped", name: "k", reason: "already_exists" });
  });

  test("emits JSON stored payload after posting a new secret", async () => {
    const methods: string[] = [];
    const http = Layer.succeed(HttpClient, {
      request: ((input: HttpRequestInput) => {
        methods.push(input.method ?? "GET");
        return Effect.succeed({});
      }) as HttpClient["request"],
    });
    const { exit, cap } = await runAdd({ name: "k", data: '{"x":1}' }, { jsonMode: true, http });
    expect(Exit.isSuccess(exit)).toBe(true);
    // One round-trip: the preflight read is gone, so a free name costs a
    // single POST and a taken one costs the same POST plus a 409.
    expect(methods).toEqual(["POST"]);
    expect(cap.jsons[0]).toEqual({ status: "stored", name: "k" });
  });
});

describe("secret --host, --kind, and --replace validation", () => {
  test("refuses giving both --host and a host field inside --data", async () => {
    const { exit } = await runAdd({
      name: "k",
      host: "a.example",
      data: '{"token":"t","host":"b.example"}',
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/not both/i);
    }
  });

  test("refuses blank --host, blank --replace, and --replace on non-custom kinds", async () => {
    for (const flags of [
      { name: "k", host: "   ", data: '{"token":"t"}' },
      { name: "k", replace: "   ", data: '{"token":"t"}' },
      { name: "k", kind: "webhook_secret", replace: "old", data: '{"secret":"s"}' },
      { name: "k", provider: "anthropic", apiKey: "sk-1", model: "claude", host: "api.anthropic.com" },
      { name: "k", provider: "anthropic", apiKey: "sk-1", model: "claude", kind: "custom_secret" },
    ]) {
      const { exit } = await runAdd(flags);
      expect(Exit.isFailure(exit)).toBe(true);
    }
  });

  test("posts explicit --kind platform_key without replaces", async () => {
    const bodies: unknown[] = [];
    const http = Layer.succeed(HttpClient, {
      request: ((input: { body?: unknown }) => {
        bodies.push(input.body);
        return Effect.succeed({});
      }) as HttpClient["request"],
    });
    const { exit } = await runAdd(
      { name: "mail-smtp", kind: "platform_key", data: '{"token":"t"}' },
      { http },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(bodies).toEqual([{ name: "mail-smtp", kind: "platform_key", data: { token: "t" } }]);
  });
});
