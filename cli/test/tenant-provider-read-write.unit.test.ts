import { describe, test, expect } from "bun:test";
import { Effect, Exit } from "effect";
import { tenantProviderShowEffect, tenantProviderAddEffectFromArgs } from "../src/commands/tenant/tenant.ts";
import { OUTPUT_FORMAT } from "../src/services/output.ts";
import { EMPTY_CELL } from "../src/output/index.ts";
import { ValidationError } from "../src/errors/index.ts";
import { PROVIDER_MODE } from "../src/constants/billing.ts";
import {
  TENANT_PROVIDER_PATH,
  makeRecorder,
  MODEL_WORKSPACE,
  PLATFORM_PROVIDER,
  modelWorkspaceLayer,
  outputLayer,
  credentialsLayer,
  httpClientLayer,
  configLayer,
  runWith,
  expectFailure,
} from "./helpers-tenant-effect.ts";

const OWN_PROVIDER = {
  ...PLATFORM_PROVIDER,
  mode: PROVIDER_MODE.self_managed,
  workspace_id: MODEL_WORKSPACE,
  secret_ref: "fw-key",
} as const;

describe("tenantProviderShowEffect", () => {
  test("GETs provider config and emits table in text mode", async () => {
    const rec = makeRecorder();
    const program = tenantProviderShowEffect.pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(httpClientLayer(() => Effect.succeed(PLATFORM_PROVIDER), rec)),
      Effect.provide(outputLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.httpCalls).toEqual([
      { path: TENANT_PROVIDER_PATH, method: "GET", body: null },
    ]);
    expect(rec.stdout.some((line) => line.includes("fireworks"))).toBe(true);
    expect(rec.stdout).toContain(JSON.stringify({ field: "mode", value: "platform" }));
    expect(rec.stderr).toEqual([]);
  });

  test("an unreadable context limit does not print a bogus number", async () => {
    const rec = makeRecorder();
    const result = await runWith(tenantProviderShowEffect.pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(httpClientLayer(() => Effect.succeed({ ...PLATFORM_PROVIDER, context_cap_tokens: null }), rec)),
      Effect.provide(outputLayer(rec)),
    ));
    expect(Exit.isSuccess(result)).toBe(true);
    expect(rec.stdout).toContain(JSON.stringify({ field: "context_cap_tokens", value: EMPTY_CELL }));
  });

  test("--json mode prints raw response and preserves the workspace reference", async () => {
    const rec = makeRecorder();
    const program = tenantProviderShowEffect.pipe(
      Effect.provide(configLayer({ jsonMode: true })),
      Effect.provide(credentialsLayer()),
      Effect.provide(httpClientLayer(() => Effect.succeed(OWN_PROVIDER), rec)),
      Effect.provide(outputLayer(rec, OUTPUT_FORMAT.json)),
    );
    await runWith(program);
    expect(rec.stdout[0]).toBe(JSON.stringify(OWN_PROVIDER));
    expect(rec.stderr).toEqual([]);
  });
});

describe("tenantProviderAddEffectFromArgs", () => {
  test("PUTs mode=self_managed with secret_ref and prints tip", async () => {
    const rec = makeRecorder();
    const program = tenantProviderAddEffectFromArgs("fw-key", undefined).pipe(
      Effect.provide(modelWorkspaceLayer()),
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(httpClientLayer(() => Effect.succeed(OWN_PROVIDER), rec)),
      Effect.provide(outputLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.httpCalls).toHaveLength(1);
    const call = rec.httpCalls[0];
    if (!call) throw new Error("expected one http call");
    expect(call.path).toBe(TENANT_PROVIDER_PATH);
    expect(call.method).toBe("PUT");
    expect(call.body).toEqual({
      mode: PROVIDER_MODE.self_managed,
      workspace_id: MODEL_WORKSPACE,
      secret_ref: "fw-key",
    });
    expect(
      rec.stdout.some((line) =>
        /Tip: run a test event to verify the key works against fireworks/.test(line),
      ),
    ).toBe(true);
  });

  test("--model flag forwards as body.model", async () => {
    const rec = makeRecorder();
    const program = tenantProviderAddEffectFromArgs(
      "fw-key",
      "accounts/fireworks/models/kimi-k2.6",
    ).pipe(
      Effect.provide(modelWorkspaceLayer()),
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer(
          () => Effect.succeed({ ...OWN_PROVIDER, model: "accounts/fireworks/models/kimi-k2.6" }),
          rec,
        ),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    const call = rec.httpCalls[0];
    if (!call) throw new Error("expected one http call");
    expect(call.body).toEqual({
      mode: PROVIDER_MODE.self_managed,
      workspace_id: MODEL_WORKSPACE,
      secret_ref: "fw-key",
      model: "accounts/fireworks/models/kimi-k2.6",
    });
  });

  test("--json mode prints raw response and skips tip prose", async () => {
    const rec = makeRecorder();
    const program = tenantProviderAddEffectFromArgs("fw-key", undefined).pipe(
      Effect.provide(modelWorkspaceLayer()),
      Effect.provide(configLayer({ jsonMode: true })),
      Effect.provide(credentialsLayer()),
      Effect.provide(httpClientLayer(() => Effect.succeed(OWN_PROVIDER), rec)),
      Effect.provide(outputLayer(rec, OUTPUT_FORMAT.json)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout[0]).toBe(JSON.stringify(OWN_PROVIDER));
    // The success/tip prose is text-mode only; --json short-circuits before it.
    expect(rec.stdout.some((line) => /Tip: run a test event/.test(line))).toBe(
      false,
    );
  });

  test("missing --secret fails ValidationError without making a request", async () => {
    const rec = makeRecorder();
    const program = tenantProviderAddEffectFromArgs(undefined, undefined).pipe(
      Effect.provide(modelWorkspaceLayer()),
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer(
          () => Effect.succeed({}),
          rec,
        ),
      ),
      Effect.provide(outputLayer(rec)),
    );
    const failure = expectFailure(await runWith(program));
    expect(failure).toBeInstanceOf(ValidationError);
    expect(rec.httpCalls).toEqual([]);
  });
});
