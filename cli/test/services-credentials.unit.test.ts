// Credentials service tests — exercise getAccessToken / snapshot /
// saveAccessToken / clearAccessToken against a tempdir-backed state store.

import { describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, readdirSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Cause, Effect, Exit, Option, Redacted } from "effect";
import { STATE_DIR_ENV } from "../src/constants/env.ts";
import { Credentials, credentialsLayer } from "../src/services/credentials.ts";
import { UnexpectedError } from "../src/errors/index.ts";
import {
  STATE_FILE_CREDENTIALS_LOCK,
  acquireCredentialsLock,
  saveCredentials,
  emptyCredentials,
} from "../src/lib/state.ts";
import { discoverVisibility } from "../src/program/entry/discovery.ts";
import { buildCommandTree } from "../src/program/tree/index.ts";
import { UNKNOWN_VISIBILITY } from "../src/program/tree/visibility.ts";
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

  test("snapshot rejects non-object JSON, non-finite expires_at, and unsafe cleartext issuer", async () => {
    const file = join(stateDir(), "credentials.json");
    writeFileSync(file, "null");
    const nullSnap = await provideEffect(Effect.flatMap(Credentials, (c) => c.snapshot));
    expect(Option.isNone(nullSnap.accessToken)).toBe(true);
    expect(nullSnap.issuer).toBeNull();

    writeFileSync(
      file,
      JSON.stringify({
        token: ROUNDTRIP_TOKEN,
        refresh_token: ROUNDTRIP_REFRESH,
        expires_at: "not-a-number",
        issuer: "http://evil.example.test",
        client_id: "cli_123",
        saved_at: "bad",
        api_url: 42,
      }),
      { mode: 0o644 },
    );
    chmodSync(file, 0o644);
    const snap = await provideEffect(Effect.flatMap(Credentials, (c) => c.snapshot));
    expect(snap.expiresAt).toBeNull();
    expect(snap.issuer).toBeNull();
    expect(snap.savedAt).toBeNull();
    expect(snap.apiUrl).toBeNull();

    // Atomic rewrite tightens looser 0o644 permissions back to 0o600.
    await saveCredentials(process.env, { ...emptyCredentials(), token: ROUNDTRIP_TOKEN });
    expect(statSync(file).mode & 0o777).toBe(0o600);
  });

  test("writeJson cleans up temp file when target path is a directory", async () => {
    mkdirSync(join(stateDir(), "credentials.json"));
    let caught: unknown;
    try {
      await saveCredentials(process.env, emptyCredentials());
    } catch (err) {
      caught = err;
    }
    const code = typeof caught === "object" && caught !== null && "code" in caught ? caught.code : undefined;
    expect(["EISDIR", "ENOTEMPTY", "EPERM"]).toContain(String(code));
    expect(readdirSync(stateDir())).toEqual(["credentials.json"]);
  });

  test("acquireCredentialsLock serializes, times out, recovers stale locks, and runs withRefreshLock", async () => {
    const lockPath = join(stateDir(), STATE_FILE_CREDENTIALS_LOCK);
    const release = await acquireCredentialsLock(process.env, { retryDelayMs: 5, timeoutMs: 200 });
    await expect(
      acquireCredentialsLock(process.env, { retryDelayMs: 5, timeoutMs: 15, staleMs: 60_000 }),
    ).rejects.toThrow(/timed out/);
    await release();
    // Double release exercises ignoreFsError when already unlinked.
    await release();

    // Stale lock is broken and re-acquired.
    writeFileSync(lockPath, "");
    const past = new Date(Date.now() - 60_000);
    utimesSync(lockPath, past, past);
    const releaseStale = await acquireCredentialsLock(process.env, {
      retryDelayMs: 5,
      timeoutMs: 200,
      staleMs: 1000,
    });
    await releaseStale();

    const out = await provideEffect(
      Effect.flatMap(Credentials, (c) => c.withRefreshLock!(Effect.succeed("ok"))),
    );
    expect(out).toBe("ok");

    // A waiter that acquires after waiting refreshes the lock mtime at link time
    // instead of keeping the stale mtime from when waiting began.
    const holderRelease = await acquireCredentialsLock(process.env, {
      retryDelayMs: 5,
      timeoutMs: 500,
      staleMs: 60_000,
    });
    const waiterPromise = acquireCredentialsLock(process.env, {
      retryDelayMs: 5,
      timeoutMs: 1_000,
      staleMs: 60_000,
    });
    await new Promise<void>((resolve) => setTimeout(resolve, 60));
    const releasedAt = Date.now();
    await holderRelease();
    const waiterRelease = await waiterPromise;
    expect(statSync(lockPath).mtimeMs).toBeGreaterThanOrEqual(releasedAt - 15);
    await waiterRelease();

    // A fresh .reclaim guard paces retries until it expires instead of burning
    // all attempts immediately, then recovers both stale .reclaim and stale lock.
    const reclaimPath = `${lockPath}.reclaim`;
    writeFileSync(lockPath, "999999:dead\n");
    utimesSync(lockPath, past, past);
    writeFileSync(reclaimPath, "");
    const reclaimWaitStarted = Date.now();
    const releaseAfterReclaim = await acquireCredentialsLock(process.env, {
      retryDelayMs: 10,
      timeoutMs: 1_000,
      staleMs: 45,
    });
    expect(Date.now() - reclaimWaitStarted).toBeGreaterThanOrEqual(35);
    await releaseAfterReclaim();
  });

  test("acquireCredentialsLock fails fast on stale directory and non-EEXIST open errors", async () => {
    const lockPath = join(stateDir(), STATE_FILE_CREDENTIALS_LOCK);
    const past = new Date(Date.now() - 60_000);
    mkdirSync(lockPath);
    utimesSync(lockPath, past, past);
    let staleDirErr: unknown;
    try {
      await acquireCredentialsLock(process.env, { retryDelayMs: 5, timeoutMs: 2000, staleMs: 1000 });
    } catch (err) {
      staleDirErr = err;
    }
    const staleCode =
      typeof staleDirErr === "object" && staleDirErr !== null && "code" in staleDirErr
        ? staleDirErr.code
        : undefined;
    expect(["EISDIR", "EPERM"]).toContain(String(staleCode));

    const roDir = join(stateDir(), "ro-state");
    mkdirSync(roDir, { mode: 0o500 });
    chmodSync(roDir, 0o500);
    try {
      let openErr: unknown;
      try {
        await acquireCredentialsLock(
          { ...process.env, [STATE_DIR_ENV]: roDir },
          { retryDelayMs: 5, timeoutMs: 2000, staleMs: 60_000 },
        );
      } catch (err) {
        openErr = err;
      }
      const openCode =
        typeof openErr === "object" && openErr !== null && "code" in openErr
          ? openErr.code
          : undefined;
      expect(openCode).toBe("EACCES");
    } finally {
      chmodSync(roDir, 0o700);
    }
  });

  test("discoverVisibility skips OIDC refresh for expiring tokens and returns UNKNOWN_VISIBILITY", async () => {
    await provideEffect(
      Effect.flatMap(Credentials, (c) =>
        c.saveAccessToken({
          token: Redacted.make(ROUNDTRIP_TOKEN),
          refreshToken: Redacted.make(ROUNDTRIP_REFRESH),
          expiresAt: Date.now() - 10_000,
          issuer: "https://clerk.test.local",
          clientId: "cli_123",
          apiUrl: "https://api.test.local",
        }),
      ),
    );
    let fetchCalls = 0;
    const vis = await Effect.runPromise(
      discoverVisibility({
        argv: ["--help"],
        tree: buildCommandTree(),
        apiUrl: "https://api.test.local",
        apiKey: null,
        config: {
          apiUrl: "https://api.test.local",
          fetchImpl: async () => {
            fetchCalls += 1;
            return new Response("{}", { status: 200 });
          },
        },
        env: process.env,
        stdout: { isTTY: false, write: () => true },
        stderr: { isTTY: false, write: () => true },
        logLevel: undefined,
      }),
    );
    expect(vis).toEqual(UNKNOWN_VISIBILITY);
    expect(fetchCalls).toBe(0);
  });
});
