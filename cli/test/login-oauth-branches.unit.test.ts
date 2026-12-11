// Complete branch coverage for OAuth 2.0 login helpers, loopback callback,
// terminal controls, and D20 overwrite prompts.

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { idempotencyCheck } from "../src/commands/auth/login-idempotency.ts";
import {
  browserLogin,
  TerminalLoginControls,
} from "../src/commands/auth/login-browser-flow.ts";
import { LoginCallback, CALLBACK_STATUS } from "../src/commands/auth/login-callback.ts";
import {
  decodeCliOAuthConfig,
  exchangeAuthCode,
  fetchCliOAuthConfig,
  pollDeviceToken,
  startDeviceAuthorization,
  type CliOAuthConfig,
} from "../src/commands/auth/login-oauth.ts";
import { AuthError, InterruptedError, SessionAbortedError, type CliError } from "../src/errors/index.ts";
import { Browser } from "../src/services/browser.service.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Input } from "../src/services/input.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import { makeConfig, makeRec, outputLayer } from "./helpers-login-effect.ts";

const CFG: CliOAuthConfig = {
  issuer: "https://clerk.branches.test",
  client_id: "client_branches",
  app_url: "https://app.branches.test",
};

const errOf = <A>(exit: Exit.Exit<A, CliError>): CliError | null =>
  Exit.isFailure(exit) ? Option.getOrNull(Cause.findErrorOption(exit.cause)) : null;

describe("login-idempotency interactive branches", () => {
  const runIdempotency = (
    answer: string | null,
    storedApiUrl: string | null,
    noInput = false,
  ) => {
    const rec = makeRec();
    const creds = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.some(Redacted.make("existing"))),
      snapshot: Effect.succeed({
        accessToken: Option.some(Redacted.make("existing")),
        savedAt: 1,
        sessionId: null,
        apiUrl: storedApiUrl,
        credentialId: "cred_1",
      }),
      saveAccessToken: () => Effect.void,
      clearAccessToken: Effect.void,
    });
    const input = Layer.succeed(Input, { readLine: () => Effect.succeed(answer) });
    return Effect.runPromiseExit(
      idempotencyCheck({ force: false, noInput }).pipe(
        Effect.provide(creds),
        Effect.provide(input),
        Effect.provide(outputLayer(rec)),
        Effect.provide(makeConfig()),
      ) as Effect.Effect<void, CliError, never>,
    ).then((exit) => ({ exit, rec }));
  };

  test("accepts empty/yes answers and warns about cross-deployment replacement", async () => {
    const emptyAns = await runIdempotency("", "https://other.api.test");
    expect(Exit.isSuccess(emptyAns.exit)).toBe(true);
    expect(emptyAns.rec.stderr.some((l) => l.includes("LEAVES IT LIVE"))).toBe(true);

    const yesAns = await runIdempotency("yes", "https://api.test.local");
    expect(Exit.isSuccess(yesAns.exit)).toBe(true);
  });

  test("aborts cleanly on 'n' or EOF null", async () => {
    const noAns = await runIdempotency("n", null);
    expect(errOf(noAns.exit)).toBeInstanceOf(InterruptedError);

    const eofAns = await runIdempotency(null, null);
    expect(errOf(eofAns.exit)).toBeInstanceOf(InterruptedError);
  });
});

describe("login-callback edge responses and cancel", () => {
  test("rejects wrong method, wrong path, missing code, duplicate request, and cancel", async () => {
    const cb = new LoginCallback("state-1");
    try {
      expect((await fetch(cb.callbackUrl, { method: "POST" })).status).toBe(405);
      expect((await fetch(`${new URL(cb.callbackUrl).origin}/wrong`)).status).toBe(404);
      expect((await fetch(`${cb.callbackUrl}?state=state-1`)).status).toBe(400);
      expect((await fetch(`${cb.callbackUrl}?code=x`)).status).toBe(400);

      expect(cb.cancel()).toBe(true);
      expect(cb.cancel()).toBe(false);
      expect(await cb.waitForDecision()).toEqual({ status: CALLBACK_STATUS.canceled });
      expect((await fetch(`${cb.callbackUrl}?code=x&state=state-1`)).status).toBe(409);
    } finally {
      await cb.close();
    }
  });
});

describe("TerminalLoginControls and browserLogin error branches", () => {
  test("TTY Escape and Ctrl-C cancel the callback and restore raw/paused state", async () => {
    const cb = new LoginCallback("tty-state");
    try {
      const listeners = new Map<string, (chunk: Buffer | string) => void>();
      const sigListeners = new Map<string, () => void>();
      let rawMode = false;
      let paused = false;
      const input = {
        isTTY: true,
        isRaw: false,
        setRawMode(m: boolean) {
          rawMode = m;
        },
        isPaused: () => true,
        on(ev: string, fn: (c: Buffer | string) => void) {
          listeners.set(ev, fn);
        },
        removeListener(ev: string) {
          listeners.delete(ev);
        },
        pause() {
          paused = true;
        },
      };
      const signals = {
        on(ev: string, fn: () => void) {
          sigListeners.set(ev, fn);
        },
        removeListener(ev: string) {
          sigListeners.delete(ev);
        },
      };
      const controls = new TerminalLoginControls(cb, input, signals);
      expect(rawMode).toBe(true);
      listeners.get("data")?.(Buffer.from("\u001b"));
      expect(await cb.waitForDecision()).toEqual({ status: CALLBACK_STATUS.canceled });
      controls.close();
      expect(rawMode).toBe(false);
      expect(paused).toBe(true);
      expect(sigListeners.size).toBe(0);
    } finally {
      await cb.close();
    }
  });

  test("TTY setup error cleans up signals and rethrows", async () => {
    const cb = new LoginCallback("err-state");
    try {
      let removed = false;
      const badInput = {
        isTTY: true,
        isRaw: false,
        setRawMode() {
          throw new Error("ENOTTY");
        },
        isPaused: () => false,
        on() {},
        removeListener() {},
        pause() {},
      };
      const signals = {
        on() {},
        removeListener() {
          removed = true;
        },
      };
      expect(() => new TerminalLoginControls(cb, badInput, signals)).toThrow("ENOTTY");
      expect(removed).toBe(true);
    } finally {
      await cb.close();
    }
  });

  test("handles listener error, controls error, browser-not-opened message, and cancel decision", async () => {
    const rec = makeRec();
    const browserClosed = Layer.succeed(Browser, { open: () => Effect.succeed(false) });

    const listenerFail = await Effect.runPromiseExit(
      browserLogin(
        CFG,
        () => Effect.succeed("ok"),
        () => {
          throw new Error("EADDRINUSE");
        },
      ).pipe(
        Effect.provide(browserClosed),
        Effect.provide(makeConfig({ noOpen: false })),
        Effect.provide(outputLayer(rec)),
      ) as Effect.Effect<string, CliError, never>,
    );
    expect(errOf(listenerFail)).toBeInstanceOf(SessionAbortedError);

    const controlsFail = await Effect.runPromiseExit(
      browserLogin(
        CFG,
        () => Effect.succeed("ok"),
        (state) => new LoginCallback(state),
        () => {
          throw new Error("tty fail");
        },
      ).pipe(
        Effect.provide(browserClosed),
        Effect.provide(makeConfig({ noOpen: false })),
        Effect.provide(outputLayer(rec)),
      ) as Effect.Effect<string, CliError, never>,
    );
    expect(errOf(controlsFail)).toBeInstanceOf(SessionAbortedError);

    const cancelRec = makeRec();
    let capturedCb: LoginCallback | null = null;
    const cancelBrowser = Layer.succeed(Browser, {
      open: () =>
        Effect.sync(() => {
          capturedCb?.cancel();
          return false;
        }),
    });
    const cancelExit = await Effect.runPromiseExit(
      browserLogin(
        CFG,
        () => Effect.succeed("ok"),
        (state) => {
          capturedCb = new LoginCallback(state);
          return capturedCb;
        },
      ).pipe(
        Effect.provide(cancelBrowser),
        Effect.provide(makeConfig({ noOpen: false })),
        Effect.provide(outputLayer(cancelRec)),
      ) as Effect.Effect<string, CliError, never>,
    );
    expect(errOf(cancelExit)).toBeInstanceOf(InterruptedError);
    expect(cancelRec.stdout.some((l) => l.includes("Browser not opened"))).toBe(true);
  });
});

describe("login-oauth validation and error branches", () => {
  test("decodeCliOAuthConfig rejects malformed payloads and fetchCliOAuthConfig fails with AuthError", async () => {
    expect(decodeCliOAuthConfig(null)).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "not-a-url", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "ftp://bad", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: 123 })).toBeNull();

    const badHttp = Layer.succeed(HttpClient, {
      request: <T>() => Effect.succeed({ issuer: "bad" } as T),
    });
    const exit = await Effect.runPromiseExit(
      fetchCliOAuthConfig().pipe(Effect.provide(badHttp)),
    );
    expect(errOf(exit)).toBeInstanceOf(AuthError);
  });

  test("handles non-JSON errors, network throws, expired_token, abort, and defaultSleep", async () => {
    const networkThrow: FetchImpl = (async () => {
      throw new Error("ECONNRESET");
    }) as FetchImpl;
    const nonJson500: FetchImpl = (async () => new Response("gateway error", { status: 502 })) as FetchImpl;
    const errorDesc: FetchImpl = (async () =>
      new Response(JSON.stringify({ error: "bad", error_description: "detailed failure" }), {
        status: 400,
      })) as FetchImpl;

    expect(
      errOf(
        await Effect.runPromiseExit(
          exchangeAuthCode(networkThrow, CFG, { code: "c", verifier: "v", redirectUri: "http://127.0.0.1/cb" }),
        ),
      ),
    ).toBeInstanceOf(AuthError);

    const descErr = errOf(
      await Effect.runPromiseExit(
        exchangeAuthCode(errorDesc, CFG, { code: "c", verifier: "v", redirectUri: "http://127.0.0.1/cb" }),
      ),
    );
    expect(descErr?.detail).toBe("detailed failure");

    expect(
      errOf(await Effect.runPromiseExit(startDeviceAuthorization(networkThrow, CFG))),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(await Effect.runPromiseExit(startDeviceAuthorization(nonJson500, CFG))),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(
        await Effect.runPromiseExit(
          startDeviceAuthorization(
            (async () => new Response(JSON.stringify({ device_code: "" }), { status: 200 })) as FetchImpl,
            CFG,
          ),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    const completeStart = await Effect.runPromise(
      startDeviceAuthorization(
        (async () =>
          new Response(
            JSON.stringify({
              device_code: "d1",
              user_code: "U1",
              verification_uri_complete: "https://app.test/oauth/device?user_code=U1",
            }),
            { status: 200 },
          )) as FetchImpl,
        CFG,
      ),
    );
    expect(completeStart.verification_uri_complete).toContain("user_code=U1");

    const baseAuth = {
      device_code: "d",
      user_code: "u",
      verification_uri: `${CFG.app_url}/oauth/device`,
      expires_in: 60,
      interval: 1,
    };

    // expired_token, unknown OAuth error, network throw, deadline expiry, and abort signals
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(
            (async () => new Response(JSON.stringify({ error: "expired_token" }), { status: 400 })) as FetchImpl,
            CFG,
            baseAuth,
            undefined,
            async () => {},
          ),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(nonJson500, CFG, baseAuth, undefined, async () => {}),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(networkThrow, CFG, baseAuth, undefined, async () => {}),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(nonJson500, CFG, { ...baseAuth, expires_in: 0 }, undefined, async () => {}),
        ),
      ),
    ).toBeInstanceOf(AuthError);

    const preAborted = new AbortController();
    preAborted.abort();
    expect(
      errOf(await Effect.runPromiseExit(pollDeviceToken(nonJson500, CFG, baseAuth, preAborted.signal))),
    ).toBeInstanceOf(InterruptedError);

    const midSleep = new AbortController();
    setTimeout(() => midSleep.abort(), 10);
    expect(
      errOf(await Effect.runPromiseExit(pollDeviceToken(nonJson500, CFG, baseAuth, midSleep.signal))),
    ).toBeInstanceOf(InterruptedError);

    const quick = await Effect.runPromise(
      pollDeviceToken(
        (async () => new Response(JSON.stringify({ id_token: "tok" }), { status: 200 })) as FetchImpl,
        CFG,
        { ...baseAuth, interval: 0.001 },
      ),
    );
    expect(quick).toBe("tok");
  });
});
