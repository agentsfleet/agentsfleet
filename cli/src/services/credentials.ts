// Credentials service. Tokens and refresh tokens are wrapped in `Redacted` so
// they flow through Effects without leaking into stringification, log output,
// or accidental console.error. Reveal at the wire build site only.
//
// Backed by the on-disk `credentials.json` store in `lib/state.ts` (mode 0o600),
// storing standard Clerk OIDC `id_token` + rotating `refresh_token` metadata.

import { Effect, Layer, Option, Redacted, Context } from "effect";
import { isSafeEndpointUrl } from "../commands/auth/login-oauth-endpoint.ts";
import { isRecord } from "../lib/guards.ts";
import {
  STATE_STORE_SUGGESTION,
  acquireCredentialsLock,
  loadCredentials as loadCredsRaw,
  saveCredentials as saveCredsRaw,
  clearCredentials as clearCredsRaw,
  type Credentials as CredentialsRecord,
} from "../lib/state.ts";
import { OIDC_TOKEN_PATTERN } from "../constants/cli-credential.ts";
import { UnexpectedError } from "../errors/index.ts";

export interface SaveAccessTokenInput {
  readonly token: Redacted.Redacted<string>;
  readonly refreshToken?: Redacted.Redacted<string> | null;
  readonly expiresAt?: number | null;
  readonly issuer?: string | null;
  readonly clientId?: string | null;
  readonly tokenEndpoint?: string | null;
  readonly revocationEndpoint?: string | null;
  readonly apiUrl: string | undefined;
}

// Every persisted field of the record, materialized from ONE disk read so
// refresh and logout always see a consistent snapshot.
export interface CredentialsSnapshot {
  readonly accessToken: Option.Option<Redacted.Redacted<string>>;
  readonly refreshToken: Option.Option<Redacted.Redacted<string>>;
  readonly expiresAt: number | null;
  readonly issuer: string | null;
  readonly clientId: string | null;
  readonly tokenEndpoint?: string | null;
  readonly revocationEndpoint?: string | null;
  readonly savedAt: number | null;
  readonly apiUrl: string | null;
}

export interface CredentialsShape {
  readonly getAccessToken: Effect.Effect<Option.Option<Redacted.Redacted<string>>, UnexpectedError>;
  readonly snapshot: Effect.Effect<CredentialsSnapshot, UnexpectedError>;
  readonly saveAccessToken: (input: SaveAccessTokenInput) => Effect.Effect<void, UnexpectedError>;
  readonly clearAccessToken: Effect.Effect<void, UnexpectedError>;
  readonly withRefreshLock?: <A, E, R>(
    effect: Effect.Effect<A, E, R>,
  ) => Effect.Effect<A, E | UnexpectedError, R>;
}

export type Credentials = CredentialsShape;
export const Credentials = Context.Service<Credentials>(
  "agentsfleet/auth/Credentials",
);

export const runWithRefreshLock = <A, E, R>(
  credentials: CredentialsShape,
  effect: Effect.Effect<A, E, R>,
): Effect.Effect<A, E | UnexpectedError, R> =>
  credentials.withRefreshLock ? credentials.withRefreshLock(effect) : effect;

export const credentialsLayer = (
  env: NodeJS.ProcessEnv,
): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, Credentials.of(makeLive(env)));

function unexpected(op: string): (cause: unknown) => UnexpectedError {
  return (cause: unknown): UnexpectedError =>
    new UnexpectedError({
      detail: `credentials ${op} failed: ${cause instanceof Error ? cause.message : String(cause)}`,
      suggestion: STATE_STORE_SUGGESTION,
    });
}

function loadRecord(
  env: NodeJS.ProcessEnv,
): Effect.Effect<CredentialsRecord, UnexpectedError> {
  return Effect.tryPromise({ try: () => loadCredsRaw(env), catch: unexpected("load") });
}

// Refused on load: only a well-formed compact JWS (`header.payload.signature`)
// is surfaced as usable OIDC session material.
function isPersistable(token: string): boolean {
  return OIDC_TOKEN_PATTERN.test(token);
}

function tokenOf(rec: unknown): Option.Option<Redacted.Redacted<string>> {
  return isRecord(rec) && typeof rec["token"] === "string" && isPersistable(rec["token"])
    ? Option.some(Redacted.make(rec["token"]))
    : Option.none<Redacted.Redacted<string>>();
}

function refreshOf(rec: unknown): Option.Option<Redacted.Redacted<string>> {
  return isRecord(rec) && typeof rec["refresh_token"] === "string" && rec["refresh_token"].length > 0
    ? Option.some(Redacted.make(rec["refresh_token"]))
    : Option.none<Redacted.Redacted<string>>();
}

function parseSnapshot(raw: unknown): CredentialsSnapshot {
  const rec = isRecord(raw) ? raw : {};
  return {
    accessToken: tokenOf(rec),
    refreshToken: refreshOf(rec),
    expiresAt:
      typeof rec["expires_at"] === "number" && Number.isFinite(rec["expires_at"])
        ? rec["expires_at"]
        : null,
    issuer:
      typeof rec["issuer"] === "string" && isSafeEndpointUrl(rec["issuer"])
        ? rec["issuer"]
        : null,
    clientId:
      typeof rec["client_id"] === "string" && rec["client_id"].length > 0
        ? rec["client_id"]
        : null,
    tokenEndpoint:
      typeof rec["token_endpoint"] === "string" && isSafeEndpointUrl(rec["token_endpoint"])
        ? rec["token_endpoint"]
        : null,
    revocationEndpoint:
      typeof rec["revocation_endpoint"] === "string" &&
      isSafeEndpointUrl(rec["revocation_endpoint"])
        ? rec["revocation_endpoint"]
        : null,
    savedAt:
      typeof rec["saved_at"] === "number" && Number.isFinite(rec["saved_at"])
        ? rec["saved_at"]
        : null,
    apiUrl:
      typeof rec["api_url"] === "string" && rec["api_url"].length > 0 ? rec["api_url"] : null,
  };
}

function makeLive(env: NodeJS.ProcessEnv): CredentialsShape {
  return {
    getAccessToken: loadRecord(env).pipe(Effect.map(tokenOf)),
    snapshot: loadRecord(env).pipe(Effect.map(parseSnapshot)),
    saveAccessToken: (input) =>
      Effect.tryPromise({
        try: () =>
          saveCredsRaw(env, {
            token: Redacted.value(input.token),
            refresh_token: input.refreshToken ? Redacted.value(input.refreshToken) : null,
            expires_at: input.expiresAt ?? null,
            issuer: input.issuer ?? null,
            client_id: input.clientId ?? null,
            token_endpoint: input.tokenEndpoint ?? null,
            revocation_endpoint: input.revocationEndpoint ?? null,
            saved_at: Date.now(),
            api_url: input.apiUrl ?? null,
          }),
        catch: unexpected("save"),
      }),
    clearAccessToken: Effect.tryPromise({
      try: () => clearCredsRaw(env),
      catch: unexpected("clear"),
    }),
    withRefreshLock: <A, E, R>(effect: Effect.Effect<A, E, R>) =>
      Effect.acquireUseRelease(
        Effect.tryPromise({
          try: () => acquireCredentialsLock(env),
          catch: unexpected("lock"),
        }),
        () => effect,
        (release) => Effect.promise(release),
      ),
  };
}
