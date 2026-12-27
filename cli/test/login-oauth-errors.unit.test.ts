// Validation, transport-security, and error branches for OAuth 2.0 CLI helpers.

import type { CliOAuthConfig } from "../src/commands/auth/login-oauth.ts";
import type { CliError } from "../src/errors/index.ts";
import type { FetchImpl } from "../src/lib/http.ts";

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option } from "effect";
import {
  MAX_OAUTH_RESPONSE_BYTES,
  decodeCliOAuthConfig,
  exchangeAuthCode,
  fetchCliOAuthConfig,
} from "../src/commands/auth/login-oauth.ts";
import {
  pollDeviceToken,
  startDeviceAuthorization,
} from "../src/commands/auth/login-oauth-device.ts";
import { AuthError, InterruptedError } from "../src/errors/index.ts";
import { HttpClient } from "../src/services/http-client.ts";

const CFG: CliOAuthConfig = {
  issuer: "https://clerk.branches.test",
  client_id: "client_branches",
  app_url: "https://app.branches.test",
};

const errOf = <A>(exit: Exit.Exit<A, CliError>): CliError | null =>
  Exit.isFailure(exit) ? Option.getOrNull(Cause.findErrorOption(exit.cause)) : null;

describe("login-oauth validation and error branches", () => {
  test("decodeCliOAuthConfig rejects malformed or unsafe URLs and fetchCliOAuthConfig fails with AuthError", async () => {
    expect(decodeCliOAuthConfig(null)).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "not-a-url", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "ftp://bad", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "http://remote.example", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "https://user:pw@clerk.test", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "https://clerk.test?x=1", client_id: "c", app_url: "https://a.test" })).toBeNull();
    expect(decodeCliOAuthConfig({ issuer: "http://127.0.0.1:4000", client_id: "c", app_url: "http://localhost:3001" })).not.toBeNull();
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
    const networkThrow: FetchImpl = async () => {
      throw new Error("ECONNRESET");
    };
    const nonJson500: FetchImpl = async () => new Response("gateway error", { status: 502 });
    const errorDesc: FetchImpl = async () =>
      new Response(JSON.stringify({ error: "bad", error_description: "detailed failure" }), {
        status: 400,
      });

    const ac = new AbortController();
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
      errOf(await Effect.runPromiseExit(startDeviceAuthorization(networkThrow, CFG, ac.signal))),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(await Effect.runPromiseExit(startDeviceAuthorization(nonJson500, CFG))),
    ).toBeInstanceOf(AuthError);
    expect(
      errOf(
        await Effect.runPromiseExit(
          startDeviceAuthorization(
            async () => new Response(JSON.stringify({ device_code: "" }), { status: 200 }),
            CFG,
          ),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    const completeStart = await Effect.runPromise(
      startDeviceAuthorization(
        async () =>
          new Response(
            JSON.stringify({
              device_code: "d1",
              user_code: "U1",
              verification_uri_complete: "https://app.test/oauth/device?user_code=U1",
            }),
            { status: 200 },
          ),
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

    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(
            async () => new Response(JSON.stringify({ error: "expired_token" }), { status: 400 }),
            CFG,
            baseAuth,
            undefined,
            async () => {},
          ),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    // Permanent 4xx fails immediately without waiting out the device code.
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(
            async () => new Response(JSON.stringify({ error: "invalid_client" }), { status: 400 }),
            CFG,
            baseAuth,
            undefined,
            async () => {},
          ),
        ),
      ),
    ).toBeInstanceOf(AuthError);
    // Transient network errors, 5xx, 429, and 408 slow down and recover instead of aborting.
    const transientSlept: number[] = [];
    let transientCalls = 0;
    const recoveredTokens = await Effect.runPromise(
      pollDeviceToken(
        async () => {
          transientCalls += 1;
          if (transientCalls === 1) throw new Error("ECONNRESET");
          if (transientCalls === 2) return new Response("gateway error", { status: 502 });
          if (transientCalls === 3) return new Response("unavailable", { status: 503 });
          if (transientCalls === 4) return new Response("slow down", { status: 429 });
          if (transientCalls === 5) return new Response("timeout", { status: 408 });
          return new Response(JSON.stringify({ id_token: "tok_recovered" }), { status: 200 });
        },
        CFG,
        baseAuth,
        undefined,
        async (ms) => {
          transientSlept.push(ms);
        },
      ),
    );
    expect(recoveredTokens.idToken).toBe("tok_recovered");
    expect(transientSlept).toEqual([1000, 6000, 11000, 16000, 21000, 26000]);
    // Persistent transient errors expire cleanly once the device code deadline passes.
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(
            nonJson500,
            CFG,
            { ...baseAuth, expires_in: 0.01 },
            undefined,
            async () => {
              await new Promise((resolve) => setTimeout(resolve, 15));
            },
          ),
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
        async () => new Response(JSON.stringify({ id_token: "tok" }), { status: 200 }),
        CFG,
        { ...baseAuth, interval: 0.001 },
      ),
    );
    expect(quick.idToken).toBe("tok");
  });

  test("reads a sign-in reply up to one mebibyte", async () => {
    const reply = (padding: number): FetchImpl => async () =>
      Response.json({ id_token: "tok", padding: "x".repeat(padding) });
    const signIn = (fetchImpl: FetchImpl) => Effect.runPromiseExit(
      exchangeAuthCode(fetchImpl, CFG, { code: "c", verifier: "v", redirectUri: "http://127.0.0.1/cb" }),
    );
    expect(Exit.isSuccess(await signIn(reply(1024 * 1024 - 100)))).toBe(true);
    expect(errOf(await signIn(reply(1024 * 1024)))).toBeInstanceOf(AuthError);
  });

  test("rejects oversized OAuth responses and maps in-flight SIGINT abort to InterruptedError", async () => {
    const oversizedHeader: FetchImpl = async () =>
      new Response("{}", {
        status: 200,
        headers: { "content-length": String(MAX_OAUTH_RESPONSE_BYTES + 1) },
      });
    const oversizedStream: FetchImpl = async () =>
      new Response("x".repeat(MAX_OAUTH_RESPONSE_BYTES + 16), { status: 200 });
    const oversizedBodyless: FetchImpl = async () => {
      const response = new Response("x".repeat(MAX_OAUTH_RESPONSE_BYTES + 16), { status: 200 });
      Object.defineProperty(response, "body", { value: null });
      return response;
    };
    const emptyBody: FetchImpl = async () => new Response(null, { status: 204 });

    for (const fetchImpl of [oversizedHeader, oversizedStream, oversizedBodyless, emptyBody]) {
      expect(
        errOf(
          await Effect.runPromiseExit(
            exchangeAuthCode(fetchImpl, CFG, { code: "c", verifier: "v", redirectUri: "http://127.0.0.1/cb" }),
          ),
        ),
      ).toBeInstanceOf(AuthError);
    }

    const startAbort = new AbortController();
    const abortingFetch: FetchImpl = async () => {
      startAbort.abort();
      throw new DOMException("aborted", "AbortError");
    };
    expect(
      errOf(await Effect.runPromiseExit(startDeviceAuthorization(abortingFetch, CFG, startAbort.signal))),
    ).toBeInstanceOf(InterruptedError);

    const pollAbort = new AbortController();
    const abortingPollFetch: FetchImpl = async () => {
      pollAbort.abort();
      throw new DOMException("aborted", "AbortError");
    };
    const baseAuth = {
      device_code: "d",
      user_code: "u",
      verification_uri: `${CFG.app_url}/oauth/device`,
      expires_in: 60,
      interval: 1,
    };
    expect(
      errOf(
        await Effect.runPromiseExit(
          pollDeviceToken(abortingPollFetch, CFG, baseAuth, pollAbort.signal, async () => {}),
        ),
      ),
    ).toBeInstanceOf(InterruptedError);

    const exchangeAbort = new AbortController();
    const abortingExchange: FetchImpl = async () => {
      exchangeAbort.abort();
      throw new DOMException("aborted", "AbortError");
    };
    expect(
      errOf(
        await Effect.runPromiseExit(
          exchangeAuthCode(abortingExchange, CFG, {
            code: "c",
            verifier: "v",
            redirectUri: "http://127.0.0.1/cb",
            signal: exchangeAbort.signal,
          }),
        ),
      ),
    ).toBeInstanceOf(InterruptedError);
  });
});
