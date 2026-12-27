import { Effect, Layer, Option, Redacted } from "effect";
import { Analytics } from "../src/services/telemetry/analytics.service.ts";
import { Credentials } from "../src/services/credentials.ts";

export { configLayer, outputLayer, runWith } from "./helpers-effect.ts";

export interface Recorder {
  readonly stdout: string[];
  readonly stderr: string[];
  readonly events: Array<{ event: string; properties: Record<string, unknown> }>;
  readonly credentialOps: string[];
}

export const makeRecorder = (): Recorder => ({
  stdout: [],
  stderr: [],
  events: [],
  credentialOps: [],
});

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

export interface FakeCredsState {
  token: Option.Option<Redacted.Redacted<string>>;
  refreshToken?: Option.Option<Redacted.Redacted<string>>;
  expiresAt?: number | null;
  issuer?: string | null;
  clientId?: string | null;
  savedAt: number | null;
  apiUrl: string | null;
}

export const credentialsLayer = (
  state: FakeCredsState,
  rec: Recorder,
): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.sync(() => state.token),
    snapshot: Effect.sync(() => ({
      accessToken: state.token,
      refreshToken: state.refreshToken ?? Option.none(),
      expiresAt: state.expiresAt ?? null,
      issuer: state.issuer ?? null,
      clientId: state.clientId ?? null,
      savedAt: state.savedAt,
      apiUrl: state.apiUrl,
    })),
    saveAccessToken: (input) =>
      Effect.sync(() => {
        state.token = Option.some(input.token);
        state.refreshToken = input.refreshToken ? Option.some(input.refreshToken) : Option.none();
        state.expiresAt = input.expiresAt ?? null;
        state.issuer = input.issuer ?? null;
        state.clientId = input.clientId ?? null;
        state.savedAt = Date.now();
        state.apiUrl = input.apiUrl ?? null;
        rec.credentialOps.push("save");
      }),
    clearAccessToken: Effect.sync(() => {
      state.token = Option.none();
      state.refreshToken = Option.none();
      state.expiresAt = null;
      state.issuer = null;
      state.clientId = null;
      state.savedAt = null;
      rec.credentialOps.push("clear");
    }),
  });
