// Standard RFC 8252 loopback OAuth 2.0 callback listener (`http://127.0.0.1:<port>/callback`).

import { createHash, timingSafeEqual } from "node:crypto";
import { callbackPage, PAGE_STATUS } from "./login-callback-page.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";

export const LOOPBACK_HOST = "127.0.0.1" as const;
export const CALLBACK_PATH = "/callback" as const;
export const CALLBACK_STATUS = {
  approved: "approved",
  denied: "denied",
  canceled: "canceled",
} as const;

export type CallbackDecision =
  | { readonly status: typeof CALLBACK_STATUS.approved; readonly code: string }
  | { readonly status: typeof CALLBACK_STATUS.denied; readonly error: string }
  | { readonly status: typeof CALLBACK_STATUS.canceled };

const STAGE = { waiting: "waiting", finalizing: "finalizing", closed: "closed" } as const;
// limit: CL03
const IDLE_TIMEOUT_SECONDS = 30;
const REFUSAL = "This terminal cannot accept that authorization. Start a new sign-in.";

export class LoginCallback {
  readonly #server: Bun.Server<undefined>;
  readonly #expectedState: string;
  readonly #decision = Promise.withResolvers<CallbackDecision>();
  readonly #response = Promise.withResolvers<Response>();
  #stage: (typeof STAGE)[keyof typeof STAGE] = STAGE.waiting;

  constructor(expectedState: string) {
    this.#expectedState = expectedState;
    this.#server = Bun.serve({
      hostname: LOOPBACK_HOST,
      port: 0,
      development: false,
      idleTimeout: IDLE_TIMEOUT_SECONDS,
      fetch: (request, server) => this.#handle(request, server),
    });
  }

  get callbackUrl(): string {
    return `http://${LOOPBACK_HOST}:${this.#server.port}${CALLBACK_PATH}`;
  }

  get waiting(): boolean {
    return this.#stage === STAGE.waiting;
  }

  waitForDecision(): Promise<CallbackDecision> {
    return this.#decision.promise;
  }

  cancel(): boolean {
    if (!this.waiting) return false;
    this.#stage = STAGE.closed;
    this.#decision.resolve({ status: CALLBACK_STATUS.canceled });
    return true;
  }

  finish(success: boolean): void {
    if (this.#stage !== STAGE.finalizing) return;
    this.#stage = STAGE.closed;
    this.#response.resolve(
      callbackPage(success ? PAGE_STATUS.success : PAGE_STATUS.failed),
    );
  }

  async close(): Promise<void> {
    this.cancel();
    this.finish(false);
    await this.#server.stop(false);
  }

  #refuse(status = 400): Response {
    return new Response(REFUSAL, {
      status,
      headers: { "Cache-Control": "no-store", Connection: "close" },
    });
  }

  #handle(request: Request, server: Bun.Server<undefined>): Response | Promise<Response> {
    if (!this.waiting) return this.#refuse(409);
    if (request.method !== HTTP_METHOD.get) return this.#refuse(405);
    const url = new URL(request.url);
    if (url.pathname !== CALLBACK_PATH) return this.#refuse(404);
    if (!stateMatches(this.#expectedState, url.searchParams.get("state"))) {
      return this.#refuse(400);
    }
    const oauthError = url.searchParams.get("error");
    if (oauthError) {
      this.#stage = STAGE.closed;
      this.#decision.resolve({ status: CALLBACK_STATUS.denied, error: oauthError });
      return callbackPage(PAGE_STATUS.denied);
    }
    const code = url.searchParams.get("code")?.trim();
    if (!code) return this.#refuse(400);
    this.#stage = STAGE.finalizing;
    this.#decision.resolve({ status: CALLBACK_STATUS.approved, code });
    server.timeout(request, 0);
    return this.#response.promise;
  }
}

function stateMatches(expected: string, actual: string | null): boolean {
  if (actual === null) return false;
  const a = createHash("sha256").update(expected, "utf8").digest();
  const b = createHash("sha256").update(actual, "utf8").digest();
  return timingSafeEqual(a, b);
}
