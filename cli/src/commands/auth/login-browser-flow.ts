// Browser PKCE loopback login flow (RFC 7636 + RFC 8252).

import type { CliError } from "../../errors/index.ts";
import type { CallbackDecision } from "./login-callback.ts";
import type { CliOAuthConfig, OAuthTokens } from "./login-oauth.ts";

import { Effect } from "effect";
import { InterruptedError, SessionAbortedError } from "../../errors/index.ts";
import { SIGINT } from "../../constants/signals.ts";
import { Browser } from "../../services/browser.service.ts";
import { CliConfig } from "../../services/config.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import {
  buildAuthorizeUrl,
  exchangeAuthCode,
  generatePkcePair,
} from "./login-oauth.ts";
import { CALLBACK_STATUS, LoginCallback } from "./login-callback.ts";
import { withSigintAbort } from "./login-helpers.ts";

interface TerminalInput {
  readonly isTTY?: boolean;
  readonly isRaw?: boolean;
  setRawMode(mode: boolean): unknown;
  isPaused(): boolean;
  on(event: string, listener: (chunk: Buffer | string) => void): unknown;
  removeListener(event: string, listener: (chunk: Buffer | string) => void): unknown;
  pause(): unknown;
}

interface SignalSource {
  on(event: string, listener: () => void): unknown;
  removeListener(event: string, listener: () => void): unknown;
}

const RETRY_LOGIN = "retry `agentsfleet login`";
const INPUT_EVENT = "data";
const CANCEL_KEY = { escape: "\u001b", interrupt: "\u0003" } as const;

export class TerminalLoginControls {
  readonly #input: TerminalInput;
  readonly #signals: SignalSource;
  readonly #rawBefore: boolean;
  readonly #pausedBefore: boolean;
  readonly #cancel: () => void;
  readonly #onData: (chunk: Buffer | string) => void;
  #reading = false;

  constructor(
    callback: LoginCallback,
    input: TerminalInput = process.stdin,
    signals: SignalSource = process,
  ) {
    this.#input = input;
    this.#signals = signals;
    this.#rawBefore = Boolean(input.isRaw);
    this.#pausedBefore = input.isPaused();
    this.#cancel = () => {
      callback.cancel();
    };
    this.#onData = (chunk) => {
      const key = typeof chunk === "string" ? chunk : chunk.toString("utf8");
      if (key === CANCEL_KEY.escape || key === CANCEL_KEY.interrupt) this.#cancel();
    };
    signals.on(SIGINT, this.#cancel);
    try {
      if (input.isTTY) {
        this.#reading = true;
        input.setRawMode(true);
        input.on(INPUT_EVENT, this.#onData);
      }
    } catch (error) {
      this.close();
      throw error;
    }
  }

  stopReading(): void {
    if (!this.#reading) return;
    this.#reading = false;
    this.#input.removeListener(INPUT_EVENT, this.#onData);
    this.#input.setRawMode(this.#rawBefore);
    if (this.#pausedBefore) this.#input.pause();
  }

  close(): void {
    try {
      this.stopReading();
    } finally {
      this.#signals.removeListener(SIGINT, this.#cancel);
    }
  }
}

export const browserLogin = <A, E, R>(
  oauthConfig: CliOAuthConfig,
  complete: (tokens: OAuthTokens) => Effect.Effect<A, E, R>,
  createCallback: (state: string) => LoginCallback = (state) => new LoginCallback(state),
  createControls: (callback: LoginCallback) => TerminalLoginControls = (callback) =>
    new TerminalLoginControls(callback),
): Effect.Effect<A, CliError | E, Browser | CliConfig | Output | R> => {
  const pkce = generatePkcePair();
  return Effect.acquireUseRelease(
    Effect.try({
      try: () => createCallback(pkce.state),
      catch: () =>
        new SessionAbortedError({
          detail: "could not start the local authorization listener",
          suggestion: "retry or run `agentsfleet login --device-auth` to approve on another device",
        }),
    }),
    (callback) => runBrowserCallback(oauthConfig, pkce, callback, complete, createControls),
    (callback) => Effect.promise(() => callback.close()),
  );
};

function decisionFailure(decision: CallbackDecision): CliError {
  if (decision.status === CALLBACK_STATUS.canceled) {
    return new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN });
  }
  return new SessionAbortedError({
    detail: "login was denied in your browser",
    suggestion: RETRY_LOGIN,
  });
}

const announceBrowserLogin = Effect.fnUntraced(function* (url: string) {
  const output = yield* Output;
  if (output.format !== OUTPUT_FORMAT.text) return;
  yield* output.printSection("Sign in to the agentsfleet CLI");
  yield* output.info("Open this link in a browser on this computer.");
  yield* output.printKeyValue({ login_url: url });
  yield* output.info("Waiting for authorization… (Esc to cancel)");
});

const finalizeBrowserApproval = <A, E, R>(
  oauthConfig: CliOAuthConfig,
  pkce: ReturnType<typeof generatePkcePair>,
  callback: LoginCallback,
  code: string,
  complete: (tokens: OAuthTokens) => Effect.Effect<A, E, R>,
): Effect.Effect<A, CliError | E, CliConfig | Output | R> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const output = yield* Output;
    if (output.format === OUTPUT_FORMAT.text) yield* output.info("Finalizing sign-in…");
    const fetchFn = config.fetchImpl ?? fetch;
    const tokens = yield* withSigintAbort((signal) =>
      exchangeAuthCode(fetchFn, oauthConfig, {
        code,
        verifier: pkce.verifier,
        redirectUri: callback.callbackUrl,
        signal,
      }),
    );
    const result = yield* complete(tokens);
    callback.finish(true);
    return result;
  });

const runBrowserCallback = <A, E, R>(
  oauthConfig: CliOAuthConfig,
  pkce: ReturnType<typeof generatePkcePair>,
  callback: LoginCallback,
  complete: (tokens: OAuthTokens) => Effect.Effect<A, E, R>,
  createControls: (callback: LoginCallback) => TerminalLoginControls,
): Effect.Effect<A, CliError | E, Browser | CliConfig | Output | R> =>
  Effect.acquireUseRelease(
    Effect.try({
      try: () => createControls(callback),
      catch: () =>
        new SessionAbortedError({
          detail: "could not read terminal cancellation keys",
          suggestion: RETRY_LOGIN,
        }),
    }),
    (controls) =>
      Effect.gen(function* () {
        const output = yield* Output;
        const browser = yield* Browser;
        const authorizeUrl = buildAuthorizeUrl(oauthConfig, callback.callbackUrl, pkce);
        yield* announceBrowserLogin(authorizeUrl);
        const opened = yield* browser.open(authorizeUrl);
        if (output.format === OUTPUT_FORMAT.text) {
          yield* output.info(
            opened
              ? "browser: opened"
              : "Browser not opened. Use the link on this computer, or restart with --device-auth for another device.",
          );
        }
        const decision = yield* Effect.promise(() => callback.waitForDecision());
        controls.close();
        if (decision.status !== CALLBACK_STATUS.approved) {
          return yield* Effect.fail(decisionFailure(decision));
        }
        return yield* finalizeBrowserApproval(
          oauthConfig,
          pkce,
          callback,
          decision.code,
          complete,
        );
      }),
    (controls) => Effect.sync(() => controls.close()),
  );
