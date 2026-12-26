// Mock daemon + OAuth issuer answers for the login acceptance suite.

import type { FetchImpl } from "../src/lib/http.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";

import { Effect, Layer } from "effect";
import { HttpClient } from "../src/services/http-client.ts";
import {
  AUTH_CLI_CONFIG_PATH,
  USERS_ME_PATH,
} from "../src/lib/api-paths.ts";
import { NetworkError, ServerError } from "../src/errors/index.ts";
import {
  IDENTITY,
  TEST_JWT,
  TEST_REFRESH_TOKEN,
} from "./login-acceptance-fixtures.ts";

export const ACCEPTANCE_ISSUER = "https://clerk.acceptance.test";
export const ACCEPTANCE_CLIENT_ID = "pub_cli_acceptance";
export const ACCEPTANCE_APP_URL = "https://app.acceptance.test";

export interface OAuthAcceptanceFixture {
  readonly deviceTokenPolls: { count: number };
}

export const oauthFetchImpl = (
  fixture: OAuthAcceptanceFixture,
  opts: { readonly pendingBeforeApprove?: number; readonly tokenFails?: boolean } = {},
): FetchImpl =>
  async (url: string | URL | Request) => {
    const target = typeof url === "string" ? url : url instanceof URL ? url.toString() : url.url;
    if (target === `${ACCEPTANCE_ISSUER}/oauth/device_authorization`) {
      return new Response(
        JSON.stringify({
          device_code: "dev_code_acceptance",
          user_code: "ACPT-CODE",
          verification_uri: `${ACCEPTANCE_APP_URL}/oauth/device`,
          expires_in: 60,
          interval: 1,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    if (target === `${ACCEPTANCE_ISSUER}/oauth/token`) {
      fixture.deviceTokenPolls.count += 1;
      if (opts.tokenFails) {
        return new Response(JSON.stringify({ error: "expired_token" }), {
          status: 400,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (fixture.deviceTokenPolls.count <= (opts.pendingBeforeApprove ?? 0)) {
        return new Response(JSON.stringify({ error: "authorization_pending" }), {
          status: 400,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(
        JSON.stringify({
          access_token: "oauth_access_acceptance",
          id_token: TEST_JWT,
          refresh_token: TEST_REFRESH_TOKEN,
          token_type: "Bearer",
          expires_in: 300,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    return new Response(JSON.stringify({ error: "not_found" }), { status: 404 });
  };

export const httpLayer = (
  opts: {
    identityFails?: boolean;
    identityNotFound?: boolean;
    identityUnreadable?: boolean;
    identity?: Record<string, unknown>;
  } = {},
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: <T>(input: HttpRequestInput): Effect.Effect<T, NetworkError | ServerError> => {
      const { path, method = "GET" } = input;
      if (method === "GET" && path === AUTH_CLI_CONFIG_PATH) {
        return Effect.succeed({
          issuer: ACCEPTANCE_ISSUER,
          client_id: ACCEPTANCE_CLIENT_ID,
          app_url: ACCEPTANCE_APP_URL,
        } as T);
      }
      if (method === "GET" && path.split("?")[0] === "/v1/tenants/me/workspaces") {
        return Effect.succeed({
          items: [],
          tenant_id: "tenant_login_fixture",
          total: null,
          next_cursor: null,
        } as T);
      }
      if (method === "GET" && path === USERS_ME_PATH) {
        if (opts.identityNotFound) {
          return Effect.fail(
            new ServerError({
              detail: "",
              suggestion: "verify the request payload and retry",
              code: "HTTP_404",
              status: 404,
              requestId: null,
            }),
          );
        }
        if (opts.identityUnreadable) {
          return Effect.succeed({ unexpected: "shape" } as T);
        }
        if (opts.identityFails) {
          return Effect.fail(
            new ServerError({
              detail: "token rejected",
              suggestion: "retry",
              code: "UZ-AUTH-401",
              status: 401,
              requestId: null,
            }),
          );
        }
        return Effect.succeed((opts.identity ?? IDENTITY) as T);
      }
      return Effect.fail(
        new ServerError({
          detail: `unexpected ${method} ${path}`,
          suggestion: "fix the test fixture",
          code: "UZ-TEST",
          status: 500,
          requestId: null,
        }),
      );
    },
  });
