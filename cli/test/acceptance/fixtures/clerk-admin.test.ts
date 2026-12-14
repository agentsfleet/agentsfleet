import { afterEach, beforeEach, describe, expect, it } from "bun:test";

import { accountsPortalOrigin, attachJwt, createSignInTicket, dropScopes, provisionUser } from "./clerk-admin.ts";
import { ACCEPTANCE_TARGET_ENV, IS_TEST_FIXTURE_METADATA_KEY } from "./constants.ts";

// The harness checks that guard something outside the harness: a real
// dev-tenant user the suite does not own, another fixture's platform
// permissions, the generated password in CI logs, and platform scopes left on
// a standing identity. The fixture's other behaviour shows up as live-lane
// failures.
const CLERK_SECRET = "fixture-clerk-secret";
const FIXTURE_EMAIL = "cli-fixture@example.test";
const EXISTING_USER_ID = "user_existing";
const REDACTED_VALUE = "[REDACTED]";
const HTTP_OK = 200;
const HTTP_NOT_FOUND = 404;
const HTTP_UNAVAILABLE = 503;

interface CapturedRequest {
  readonly url: string;
  readonly init: RequestInit | undefined;
}

let originalFetch: typeof globalThis.fetch;
let requests: CapturedRequest[];

function jsonResponse(value: unknown, status = HTTP_OK): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function installFetch(
  responder: (request: CapturedRequest, index: number) => Response | Promise<Response>,
): void {
  globalThis.fetch = Object.assign(
    async (
      input: Parameters<typeof fetch>[0],
      init?: Parameters<typeof fetch>[1],
    ): Promise<Response> => {
      const request = { url: String(input), init };
      requests.push(request);
      return responder(request, requests.length - 1);
    },
    { preconnect: originalFetch.preconnect },
  );
}

function requestBody(request: CapturedRequest): Record<string, unknown> {
  expect(typeof request.init?.body).toBe("string");
  return JSON.parse(request.init?.body as string) as Record<string, unknown>;
}

beforeEach(() => {
  originalFetch = globalThis.fetch;
  requests = [];
});

afterEach(() => {
  globalThis.fetch = originalFetch;
});

describe("CLI fixture Clerk identity safety", () => {
  it("refuses to add platform permissions to an owned fixture with another role", async () => {
    installFetch(() => jsonResponse([{
      id: EXISTING_USER_ID,
      public_metadata: {[IS_TEST_FIXTURE_METADATA_KEY]: true, owner: "acceptance-e2e-suite", role: "regular"},
    }]));
    await expect(provisionUser(CLERK_SECRET, {email: FIXTURE_EMAIL, role: "cli-platform", scopes: ["runner:write"]}))
      .rejects.toThrow("fixture role mismatch");
    expect(requests).toHaveLength(1);
  });

  it("refuses an existing identity without the suite ownership marker", async () => {
    installFetch(() => jsonResponse([{
      id: EXISTING_USER_ID,
      public_metadata: {
        [IS_TEST_FIXTURE_METADATA_KEY]: false,
        owner: "somebody-else",
      },
    }]));

    await expect(
      provisionUser(CLERK_SECRET, { email: FIXTURE_EMAIL }),
    ).rejects.toThrow("fixture ownership mismatch");
    expect(requests).toHaveLength(1);
  });

  it("redacts the generated credential when Clerk echoes it in a create failure", async () => {
    let generatedPassword = "";
    installFetch((request, index) => {
      if (index === 0) return jsonResponse([]);
      generatedPassword = requestBody(request).password as string;
      return new Response(`invalid password ${generatedPassword}`, { status: HTTP_NOT_FOUND });
    });

    let caught: unknown;
    try {
      await provisionUser(CLERK_SECRET, { email: FIXTURE_EMAIL });
    } catch (error: unknown) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(Error);
    expect((caught as Error).message).toContain(REDACTED_VALUE);
    expect((caught as Error).message).not.toContain(generatedPassword);
  });

  it("takes back only the suite's platform scopes and keeps the identity's others", async () => {
    installFetch((_, index) => index === 0
      ? jsonResponse({id: EXISTING_USER_ID, public_metadata: {scopes: "runner:read runner:write model:admin"}})
      : jsonResponse({id: EXISTING_USER_ID}));

    await dropScopes(CLERK_SECRET, EXISTING_USER_ID, ["runner:write", "model:admin"]);

    expect(requests).toHaveLength(2);
    expect(requests[1]?.init?.method).toBe("PATCH");
    expect(requests[1]?.url).toEndWith(`/users/${EXISTING_USER_ID}/metadata`);
    expect(requestBody(requests[1] as CapturedRequest)).toEqual({public_metadata: {scopes: "runner:read"}});
  });

  it("fails loudly when Clerk refuses to take the platform scopes back", async () => {
    installFetch((_, index) => index === 0
      ? jsonResponse({id: EXISTING_USER_ID, public_metadata: {scopes: ["runner:write"]}})
      : new Response("unavailable", {status: HTTP_UNAVAILABLE}));

    await expect(dropScopes(CLERK_SECRET, EXISTING_USER_ID, ["runner:write"]))
      .rejects.toThrow(`Clerk PATCH /users/${EXISTING_USER_ID}/metadata → ${HTTP_UNAVAILABLE}`);
  });
});

// A reply that fails to decode can still carry a live ticket elsewhere in its
// body, so the failure names the reply in a fixed sentence and never quotes it.
describe("Clerk replies that do not decode", () => {
  const TICKET_ELSEWHERE = "ticket-in-another-field";

  it("names a sign-in token without its ticket and keeps the body out of the message", async () => {
    installFetch(() => jsonResponse({ url: `https://portal.example.test/sign-in?__clerk_ticket=${TICKET_ELSEWHERE}` }));
    const caught = await createSignInTicket(CLERK_SECRET, EXISTING_USER_ID).then(() => null, (error: unknown) => error);
    expect(String(caught)).toContain("Clerk returned a sign-in token without its ticket");
    expect(String(caught)).not.toContain(TICKET_ELSEWHERE);
  });

  it("names a session token without its jwt, keeps the body out and revokes the session", async () => {
    const target = process.env[ACCEPTANCE_TARGET_ENV];
    // With no acceptance target the tenant bootstrap is a no-op (bootstrap.ts), so only Clerk is asked.
    delete process.env[ACCEPTANCE_TARGET_ENV];
    const owned = {
      id: EXISTING_USER_ID,
      public_metadata: { [IS_TEST_FIXTURE_METADATA_KEY]: true, owner: "acceptance-e2e-suite", tenant_id: "tenant-fixture" },
    };
    installFetch(({ url }) => {
      const path = new URL(url).pathname.replace(/^\/v1/, "");
      if (path === "/users") return jsonResponse([owned]);
      if (path === `/users/${EXISTING_USER_ID}`) return jsonResponse(owned);
      if (path === "/sessions") return jsonResponse({ id: "sess_minted" });
      if (path.startsWith("/sessions/sess_minted/tokens")) return jsonResponse({ token_value: TICKET_ELSEWHERE });
      return jsonResponse({});
    });
    try {
      const caught = await attachJwt(CLERK_SECRET, { email: FIXTURE_EMAIL }).then(() => null, (error: unknown) => error);
      expect(String(caught)).toContain("Clerk returned a session token without its jwt");
      expect(String(caught)).not.toContain(TICKET_ELSEWHERE);
      expect(requests.map((request) => new URL(request.url).pathname)).toContain("/v1/sessions/sess_minted/revoke");
    } finally {
      if (target === undefined) delete process.env[ACCEPTANCE_TARGET_ENV];
      else process.env[ACCEPTANCE_TARGET_ENV] = target;
    }
  });

  it("names a domain list without its data", async () => {
    installFetch(() => jsonResponse({ domains: [{ accounts_portal_url: TICKET_ELSEWHERE }] }));
    const caught = await accountsPortalOrigin(CLERK_SECRET, "fapi.example.test").then(() => null, (error: unknown) => error);
    expect(String(caught)).toContain("Clerk's domain list did not decode");
    expect(String(caught)).not.toContain(TICKET_ELSEWHERE);
  });
});
