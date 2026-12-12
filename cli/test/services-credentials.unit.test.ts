// Credentials service tests — exercise getAccessToken / snapshot /
// saveAccessToken / clearAccessToken against a tempdir-backed state store.

import { describe, expect, test } from "bun:test";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { Cause, Effect, Exit, Option, Redacted } from "effect";
import { Credentials, credentialsLayer } from "../src/services/credentials.ts";
import { UnexpectedError } from "../src/errors/index.ts";
import { FIXTURE_CREDENTIAL, useFreshStateDir } from "./helpers-cli-state.ts";

const ROUNDTRIP_TOKEN = FIXTURE_CREDENTIAL;
const ROUNDTRIP_REFRESH = "rt_roundtrip_fixture";

const stateDir = useFreshStateDir();

const provideEffect = async <A, E>(
  effect: Effect.Effect<A, E, Credentials>,
): Promise<A> => Effect.runPromise(Effect.provide(effect, credentialsLayer(process.env)));

describe("Credentials service", () => {
  test("getAccessToken returns Option.none on empty store", async () => {
    const result = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        return yield* c.getAccessToken;
      }),
    );
    expect(Option.isNone(result)).toBe(true);
  });

  test("saveAccessToken then getAccessToken roundtrips a Redacted OIDC token", async () => {
    const result = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        yield* c.saveAccessToken({
          token: Redacted.make(ROUNDTRIP_TOKEN),
          refreshToken: Redacted.make(ROUNDTRIP_REFRESH),
          expiresAt: 1_900_000_000_000,
          issuer: "https://clerk.test.local",
          clientId: "cli_123",
          apiUrl: "https://api.test.local",
        });
        return yield* c.getAccessToken;
      }),
    );
    expect(Option.isSome(result)).toBe(true);
    if (Option.isSome(result)) {
      expect(Redacted.value(result.value)).toBe(ROUNDTRIP_TOKEN);
    }
  });

  test("an unbound record still loads — binding is the guard's question", async () => {
    const snap = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        yield* c.saveAccessToken({
          token: Redacted.make(ROUNDTRIP_TOKEN),
          refreshToken: Redacted.make(ROUNDTRIP_REFRESH),
          issuer: "https://clerk.test.local",
          clientId: "cli_123",
          apiUrl: undefined,
        });
        return yield* c.snapshot;
      }),
    );
    expect(Option.isSome(snap.accessToken)).toBe(true);
    expect(snap.apiUrl).toBeNull();
    expect(Option.isSome(snap.refreshToken)).toBe(true);
  });

  test("snapshot returns every persisted field from one read", async () => {
    const snap = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        yield* c.saveAccessToken({
          token: Redacted.make(ROUNDTRIP_TOKEN),
          refreshToken: Redacted.make(ROUNDTRIP_REFRESH),
          expiresAt: 1_900_000_000_000,
          issuer: "https://clerk.test.local",
          clientId: "cli_123",
          apiUrl: "https://api.test.local",
        });
        return yield* c.snapshot;
      }),
    );
    expect(typeof snap.savedAt).toBe("number");
    expect(snap.expiresAt).toBe(1_900_000_000_000);
    expect(snap.issuer).toBe("https://clerk.test.local");
    expect(snap.clientId).toBe("cli_123");
    expect(Option.isSome(snap.accessToken)).toBe(true);
    expect(Option.isSome(snap.refreshToken)).toBe(true);
    if (Option.isSome(snap.accessToken)) {
      expect(Redacted.value(snap.accessToken.value)).toBe(ROUNDTRIP_TOKEN);
    }
  });

  test("clearAccessToken clears token, refresh token, and OIDC metadata", async () => {
    const snap = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        yield* c.saveAccessToken({
          token: Redacted.make(ROUNDTRIP_TOKEN),
          refreshToken: Redacted.make(ROUNDTRIP_REFRESH),
          expiresAt: 1_900_000_000_000,
          issuer: "https://clerk.test.local",
          clientId: "cli_123",
          apiUrl: "https://x",
        });
        yield* c.clearAccessToken;
        return yield* c.snapshot;
      }),
    );
    expect(Option.isNone(snap.accessToken)).toBe(true);
    expect(Option.isNone(snap.refreshToken)).toBe(true);
    expect(snap.expiresAt).toBeNull();
    expect(snap.issuer).toBeNull();
    expect(snap.clientId).toBeNull();
  });

  test("malformed non-JWT token in credentials.json is rejected on load", async () => {
    const snap = await provideEffect(
      Effect.gen(function* () {
        const c = yield* Credentials;
        yield* c.saveAccessToken({
          token: Redacted.make("not-a-jwt"),
          apiUrl: undefined,
        });
        return yield* c.snapshot;
      }),
    );
    expect(Option.isNone(snap.accessToken)).toBe(true);
    expect(Option.isNone(snap.refreshToken)).toBe(true);
  });

  test("getAccessToken surfaces UnexpectedError when credentials.json is a directory", async () => {
    mkdirSync(join(stateDir(), "credentials.json"));
    const exit = await Effect.runPromiseExit(
      Effect.provide(
        Effect.gen(function* () {
          const c = yield* Credentials;
          return yield* c.getAccessToken;
        }),
        credentialsLayer(process.env),
      ),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(UnexpectedError);
      const ue = err as UnexpectedError;
      expect(ue.detail).toMatch(/credentials load failed/);
      expect(ue.suggestion).toMatch(/permissions/);
    }
  });
});
