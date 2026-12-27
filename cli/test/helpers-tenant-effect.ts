import type { ServerError } from "../src/errors/index.ts";
import { Effect, Layer } from "effect";
import { Workspaces } from "../src/services/workspaces.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { NANOS_PER_USD, PROVIDER_MODE } from "../src/constants/billing.ts";

export { configLayer, credentialsLayer, expectFailure, outputLayer, runWith } from "./helpers-effect.ts";

export const TENANT_PROVIDER_PATH = "/v1/tenants/me/provider";
export const TENANT_BILLING_PATH = "/v1/tenants/me/billing";
export const ONE_CENT_NANOS = NANOS_PER_USD / 100;

export interface HttpCall {
  readonly path: string;
  readonly method: string;
  readonly body: unknown;
}

export interface Recorder {
  readonly stdout: string[];
  readonly stderr: string[];
  readonly httpCalls: HttpCall[];
}

export const makeRecorder = (): Recorder => ({ stdout: [], stderr: [], httpCalls: [] });

export const httpClientLayer = (
  responder: (path: string, method: string) => Effect.Effect<unknown, ServerError>,
  rec: Recorder,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: (input) => {
      const method = input.method ?? "GET";
      rec.httpCalls.push({ path: input.path, method, body: input.body ?? null });
      return responder(input.path, method) as Effect.Effect<never, ServerError | never>;
    },
  });

export const MODEL_WORKSPACE = "0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b";
export const PLATFORM_PROVIDER = {
  mode: PROVIDER_MODE.platform,
  provider: "fireworks",
  model: "kimi-k2.6",
  context_cap_tokens: 256000,
  platform_default_available: true,
} as const;

export const modelWorkspaceLayer = (workspaceId: string | null = MODEL_WORKSPACE): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.succeed({current_workspace_id: workspaceId, items: []}),
    save: () => Effect.die("model activation must not change the selected workspace"),
  });
