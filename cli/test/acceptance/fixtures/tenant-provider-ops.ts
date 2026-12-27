import type { AuthContext } from "./native-api.ts";
import type { RunResult } from "./cli.js";
import assert from "node:assert/strict";
import { Schema } from "effect";
import { isValidId } from "@src/lib/id";
import { OPENAI_COMPATIBLE_PROVIDER } from "@src/constants/custom-endpoint";
import { removeOwnedEntry } from "./referential-ops.ts";
import { runFleetctl } from "./cli.js";
import { assertNoSecretLeak } from "./negatives.ts";

type Env = Readonly<Record<string, string>>;
const FLAG_JSON = "--json";
const FLAG_MODEL = "--model";
export const CUSTOM_MODEL = "qwen2.5-acceptance";

const fields = {
  provider: Schema.String,
  model: Schema.String,
  context_cap_tokens: Schema.Number,
  platform_default_available: Schema.Boolean,
};

// Shared tenant state. Refuse a self-managed baseline we could not restore
// before changing anything, even if the original workspace has disappeared.
const Provider = Schema.Union([
  Schema.Struct({
    ...fields, mode: Schema.Literal("platform"),
    secret_ref: Schema.optionalKey(Schema.Never), workspace_id: Schema.optionalKey(Schema.Never),
  }),
  Schema.Struct({
    ...fields, mode: Schema.Literal("self_managed"), model: Schema.NonEmptyString,
    secret_ref: Schema.NonEmptyString, workspace_id: Schema.String.check(Schema.makeFilter(isValidId)),
  }),
]);
type ProviderSnapshot = typeof Provider.Type;
export type PlatformBaseline = Extract<ProviderSnapshot, { mode: "platform" }>;

export async function createCustomEndpointSecret(
  env: Env, sessionJwt: string, opts: { name: string; baseUrl: string; apiKey: string },
): Promise<void> {
  const result = await runFleetctl([
    "secrets", "create", opts.name, "--provider", OPENAI_COMPATIBLE_PROVIDER,
    "--base-url", opts.baseUrl, "--api-key", opts.apiKey, FLAG_MODEL, CUSTOM_MODEL, FLAG_JSON,
  ], { env });
  assertNoSecretLeak(result, sessionJwt);
  assertNoSecretLeak(result, opts.apiKey);
  assert.equal(result.code, 0, `secrets create exited ${result.code}: ${result.stderr}`);
  assert.deepEqual(JSON.parse(result.stdout), { status: "stored", name: opts.name });
}

export async function showProvider(env: Env, sessionJwt: string): Promise<ProviderSnapshot> {
  const result = await runFleetctl(["models", "current", FLAG_JSON], { env });
  assertNoSecretLeak(result, sessionJwt);
  assert.equal(result.code, 0, `models current exited ${result.code}: ${result.stderr}`);
  return Schema.decodeUnknownSync(Provider)(JSON.parse(result.stdout));
}

// A previously selected model might have dropped out of the catalogue.
// Even a complete self-managed snapshot is no guarantee the PUT can replay it.
export async function platformBaseline(env: Env, token: string): Promise<PlatformBaseline> {
  const current = await showProvider(env, token);
  assert.equal(current.mode, "platform", "refusing to change a self-managed provider");
  assert.ok(current.platform_default_available, "reset requires a configured platform default");
  return current;
}

export async function createProvider(
  env: Env, sessionJwt: string, opts: { secret: string; model?: string },
): Promise<RunResult> {
  const args = ["models", "use", "--secret", opts.secret];
  if (opts.model) args.push(FLAG_MODEL, opts.model);
  const result = await runFleetctl([...args, FLAG_JSON], { env });
  assertNoSecretLeak(result, sessionJwt);
  return result;
}

export async function deleteProvider(env: Env, sessionJwt: string): Promise<ProviderSnapshot> {
  const result = await runFleetctl(["models", "reset", FLAG_JSON], { env });
  assertNoSecretLeak(result, sessionJwt);
  assert.equal(result.code, 0, `models reset exited ${result.code}: ${result.stderr}`);
  return Schema.decodeUnknownSync(Provider)(JSON.parse(result.stdout));
}

export async function cleanupCustomEndpoint(
  env: Env, context: AuthContext, baseline: PlatformBaseline, secret: string,
): Promise<void> {
  const { token, workspaceId } = context;
  try {
    const current = await showProvider(env, token);
    if (current.mode === "self_managed") {
      assert.ok(current.workspace_id === workspaceId && current.secret_ref === secret && current.model === CUSTOM_MODEL,
        "another provider was selected during the test, refusing to reset it");
      await deleteProvider(env, token);
      assert.deepEqual(await showProvider(env, token), baseline, "provider restoration did not match baseline");
    } else {
      assert.deepEqual(current, baseline, "platform default changed during the test");
    }
  } finally {
    try {
      await removeOwnedEntry(context, secret, CUSTOM_MODEL);
    } finally {
      const removed = await runFleetctl(["secrets", "delete", secret, FLAG_JSON], { env });
      assertNoSecretLeak(removed, token);
      assert.equal(removed.code, 0, `secret cleanup failed: ${removed.stderr}`);
    }
  }
}
