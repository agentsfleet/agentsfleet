import { Effect, Layer, Option, Redacted } from "effect";
import { workspaceAddEffect } from "../src/commands/workspace/workspace.ts";
import { Analytics } from "../src/services/telemetry/analytics.service.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { OUTPUT_FORMAT } from "../src/services/output.ts";
import { Workspaces, type WorkspacesValue } from "../src/services/workspaces.ts";
import type { NetworkError, ServerError } from "../src/errors/index.ts";
import { configLayer, outputLayer, runWith } from "./helpers-effect.ts";

export { configLayer, expectFailure, outputLayer, runWith } from "./helpers-effect.ts";

export const WS_ID = "0195b4ba-8d3a-7f13-8abc-000000000010";
export const WS_ID_2 = "0195b4ba-8d3a-7f13-8abc-000000000011";
export const TENANT_ID = "0195b4ba-8d3a-7f13-8abc-000000000001";
export const OTHER_TENANT_ID = "0195b4ba-8d3a-7f13-8abc-000000000002";
export const HTTP_STATUS_CONFLICT = 409;
export const LOCAL_REMOVAL_STEM = "workspace removed from local state";
export const SERVER_DELETION_STEM = "workspace deleted";

export interface Recorder {
  readonly stdout: string[];
  readonly stderr: string[];
  readonly events: Array<{
    event: string;
    properties: Record<string, unknown>;
  }>;
}

export const makeRecorder = (): Recorder => ({ stdout: [], stderr: [], events: [] });

export const analyticsLayer = (rec: Recorder): Layer.Layer<Analytics> =>
  Layer.succeed(Analytics, {
    capture: (event, properties = {}) =>
      Effect.sync(() => {
        rec.events.push({ event, properties });
      }),
    identify: () => Effect.void,
    alias: () => Effect.void,
    groupIdentify: () => Effect.void,
  });

export const workspacesLayer = (state: {
  value: WorkspacesValue;
}): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.sync(() => state.value),
    save: (next) =>
      Effect.sync(() => {
        state.value = { ...next, items: [...next.items] };
      }),
  });

export interface FakeCredsState {
  token: Option.Option<Redacted.Redacted<string>>;
}

export const credentialsLayer = (state: FakeCredsState): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.sync(() => state.token),
    snapshot: Effect.sync(() => ({
      accessToken: state.token,
      refreshToken: Option.none(),
      expiresAt: null,
      issuer: null,
      clientId: null,
      savedAt: null,
      apiUrl: null,
    })),
    saveAccessToken: () => Effect.void,
    clearAccessToken: Effect.void,
  });

export const httpClientLayer = (
  responder: (
    path: string,
    method: string | undefined,
    input: HttpRequestInput,
  ) => Effect.Effect<unknown, NetworkError | ServerError>,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: (input) =>
      responder(input.path, input.method, input) as Effect.Effect<
        never,
        ServerError | never
      >,
  });

export interface RunWorkspaceAddOptions {
  readonly jsonMode?: boolean;
  readonly token?: Option.Option<Redacted.Redacted<string>>;
  readonly initialWorkspaces?: WorkspacesValue;
  readonly respond?: (
    path: string,
    method: string | undefined,
    input: HttpRequestInput,
  ) => Effect.Effect<unknown, NetworkError | ServerError>;
}

export const runWorkspaceAdd = async (
  name: string | undefined,
  opts: RunWorkspaceAddOptions = {},
) => {
  const rec = makeRecorder();
  const workspacesState = {
    value: opts.initialWorkspaces ?? ({ current_workspace_id: null, items: [] } as WorkspacesValue),
  };
  const credsState: FakeCredsState = {
    token: opts.token ?? Option.some(Redacted.make("test-token")),
  };
  const requests: Array<{ path: string; method: string | undefined; input: HttpRequestInput }> = [];
  const respond = opts.respond ?? (() => Effect.succeed({}));
  const jsonMode = opts.jsonMode ?? false;
  const program = workspaceAddEffect(name).pipe(
    Effect.provide(configLayer({ jsonMode })),
    Effect.provide(credentialsLayer(credsState)),
    Effect.provide(
      httpClientLayer((path, method, input) => {
        requests.push({ path, method, input });
        return respond(path, method, input);
      }),
    ),
    Effect.provide(workspacesLayer(workspacesState)),
    Effect.provide(outputLayer(rec, jsonMode ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text)),
    Effect.provide(analyticsLayer(rec)),
  );
  const exit = await runWith(program);
  return { exit, rec, workspacesState, requests };
};
