import { afterEach, beforeEach, describe, expect, it } from "bun:test";

import { ClerkRequestError } from "./clerk-request.ts";
import {
  MintedSessions,
  withClientSessionSweep,
  withClientSessionSweepOnFailure,
  withSessionRevocation,
} from "./clerk-sessions.ts";

interface CapturedRequest {
  readonly url: URL;
  readonly method: string;
}

type Responder = (request: CapturedRequest) => Response;

/** One session-list answer: the ids on the client, or the HTTP status Clerk fails with. */
type SessionList = ReadonlyArray<string> | number;

// A session a fixture leaves active stays signed in on the live dev tenant, and
// no live-lane assertion sees it, so these checks pin which sessions get revoked.
const CLERK_SECRET = "fixture-clerk-secret";
const CLIENT_ID = "client_portal";
const OLD_SESSION = "sess_old";
const NEW_SESSION = "sess_new";
const HTTP_OK = 200;
const HTTP_BAD_REQUEST = 400;
const HTTP_NOT_FOUND = 404;
const HTTP_UNAVAILABLE = 503;
const SWEEP_FAILED = "browser handoff and session sweep both failed";
const REVOCATION_FAILED = "browser handoff and session revocation both failed";
const SESSION_NOT_FOUND_BODY = { errors: [{ code: "resource_not_found" }] };

let originalFetch: typeof globalThis.fetch;
let requests: CapturedRequest[];

function jsonResponse(value: unknown, status = HTTP_OK): Response {
  return new Response(JSON.stringify(value), { status, headers: { "Content-Type": "application/json" } });
}

function installFetch(responder: Responder): void {
  globalThis.fetch = Object.assign(
    async (input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]): Promise<Response> => {
      const request = { url: new URL(String(input)), method: init?.method ?? "GET" };
      requests.push(request);
      return responder(request);
    },
    { preconnect: originalFetch.preconnect },
  );
}

/** Answers the nth session list with `lists[n]` and each revoke with `revokeStatus`. */
function sessionsApi(lists: ReadonlyArray<SessionList>, revokeStatus = HTTP_OK): Responder {
  let listed = 0;
  return ({ method }) => {
    if (method === "GET") {
      const list = lists[listed++];
      if (list === undefined) throw new Error(`the test answers ${lists.length} session lists, not ${listed}`);
      return typeof list === "number" ? new Response("unavailable", { status: list })
        : jsonResponse(list.map((id) => ({ id })));
    }
    if (revokeStatus === HTTP_OK) return jsonResponse({});
    return revokeStatus === HTTP_NOT_FOUND ? jsonResponse(SESSION_NOT_FOUND_BODY, HTTP_NOT_FOUND)
      : new Response("unavailable", { status: revokeStatus });
  };
}

function revokedIds(): ReadonlyArray<string> {
  return requests.filter((request) => request.url.pathname.endsWith("/revoke"))
    .map((request) => request.url.pathname.split("/").at(-2) ?? "");
}

function aggregateOf(error: unknown): AggregateError {
  if (!(error instanceof AggregateError)) throw new Error(`expected an AggregateError, got ${String(error)}`);
  return error;
}

function clerkErrorOf(error: unknown): ClerkRequestError {
  if (!(error instanceof ClerkRequestError)) throw new Error(`expected a ClerkRequestError, got ${String(error)}`);
  return error;
}

async function rejectionOf(promise: Promise<unknown>): Promise<unknown> {
  try {
    await promise;
  } catch (error: unknown) {
    return error;
  }
  throw new Error("expected a rejection");
}

beforeEach(() => {
  originalFetch = globalThis.fetch;
  requests = [];
});

afterEach(() => {
  globalThis.fetch = originalFetch;
});

describe("withClientSessionSweep", () => {
  it("revokes only the sessions the operation opened when it succeeds", async () => {
    installFetch(sessionsApi([[OLD_SESSION], [OLD_SESSION, NEW_SESSION]]));
    expect(await withClientSessionSweep(CLERK_SECRET, CLIENT_ID, async () => "approved")).toBe("approved");
    expect(revokedIds()).toEqual([NEW_SESSION]);
    expect(requests[0]?.url.searchParams.get("client_id")).toBe(CLIENT_ID);
  });

  it("fails a successful operation when the sweep finds no session it opened", async () => {
    installFetch(sessionsApi([[OLD_SESSION], [OLD_SESSION]]));
    const caught = await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, async () => "approved"));
    expect(String(caught)).toContain(`found no session opened on client ${CLIENT_ID}`);
    expect(revokedIds()).toEqual([]);
  });

  it("sweeps, then rethrows the operation's own error when it fails", async () => {
    installFetch(sessionsApi([[], [NEW_SESSION]]));
    const failure = new Error("consent never appeared");
    expect(await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, () => Promise.reject(failure))))
      .toBe(failure);
    expect(revokedIds()).toEqual([NEW_SESSION]);
  });

  it("rethrows a failed operation's own error when it opened no session", async () => {
    installFetch(sessionsApi([[OLD_SESSION], [OLD_SESSION]]));
    const failure = new Error("ticket navigation failed");
    expect(await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, () => Promise.reject(failure))))
      .toBe(failure);
  });

  it("reports both errors when the operation and the sweep fail", async () => {
    installFetch(sessionsApi([[], HTTP_UNAVAILABLE]));
    const failure = new Error("consent never appeared");
    const caught = await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, () => Promise.reject(failure)));
    const both = aggregateOf(caught);
    expect(both.message).toBe(SWEEP_FAILED);
    expect(both.errors[0]).toBe(failure);
    expect(clerkErrorOf(both.errors[1]).status).toBe(HTTP_UNAVAILABLE);
  });

  it("throws the sweep's error when only the sweep fails", async () => {
    installFetch(sessionsApi([[], HTTP_UNAVAILABLE]));
    const caught = await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, async () => "approved"));
    expect(clerkErrorOf(caught).status).toBe(HTTP_UNAVAILABLE);
  });

  it("refuses a session list that is not an array", async () => {
    installFetch(() => jsonResponse({ data: [] }));
    expect(String(await rejectionOf(withClientSessionSweep(CLERK_SECRET, CLIENT_ID, async () => "approved"))))
      .toContain("not an array of sessions");
  });
});

describe("withClientSessionSweepOnFailure", () => {
  it("leaves the operation's sessions alone when it succeeds", async () => {
    installFetch(sessionsApi([[OLD_SESSION]]));
    expect(await withClientSessionSweepOnFailure(CLERK_SECRET, CLIENT_ID, async () => NEW_SESSION)).toBe(NEW_SESSION);
    expect(requests).toHaveLength(1);
  });

  it("revokes the sessions a failed operation opened and rethrows its error", async () => {
    installFetch(sessionsApi([[OLD_SESSION], [OLD_SESSION, NEW_SESSION]]));
    const failure = new Error("ticket sign-in did not complete");
    expect(await rejectionOf(withClientSessionSweepOnFailure(CLERK_SECRET, CLIENT_ID, () => Promise.reject(failure))))
      .toBe(failure);
    expect(revokedIds()).toEqual([NEW_SESSION]);
  });

  it("reports both errors when the operation and the sweep fail", async () => {
    installFetch(sessionsApi([[], HTTP_UNAVAILABLE]));
    const failure = new Error("sign-in failed");
    const caught = await rejectionOf(withClientSessionSweepOnFailure(CLERK_SECRET, CLIENT_ID, () => Promise.reject(failure)));
    const both = aggregateOf(caught);
    expect(both.message).toBe(SWEEP_FAILED);
    expect(both.errors[0]).toBe(failure);
    expect(clerkErrorOf(both.errors[1]).status).toBe(HTTP_UNAVAILABLE);
  });
});

describe("withSessionRevocation", () => {
  it("revokes the session after the operation succeeds", async () => {
    installFetch(sessionsApi([]));
    expect(await withSessionRevocation(CLERK_SECRET, NEW_SESSION, async () => null)).toBeNull();
    expect(revokedIds()).toEqual([NEW_SESSION]);
  });

  it("treats a session Clerk no longer has as revoked", async () => {
    installFetch(sessionsApi([], HTTP_NOT_FOUND));
    expect(await withSessionRevocation(CLERK_SECRET, NEW_SESSION, async () => null)).toBeNull();
  });

  it("fails a 404 that is not Clerk's missing-session answer", async () => {
    installFetch(({ method }) => method === "POST" ? new Response("no route", { status: HTTP_NOT_FOUND })
      : jsonResponse({}));
    const caught = await rejectionOf(withSessionRevocation(CLERK_SECRET, NEW_SESSION, async () => null));
    expect(clerkErrorOf(caught).status).toBe(HTTP_NOT_FOUND);
  });

  it("fails Clerk's missing-session code when it comes with a status other than 404", async () => {
    installFetch(({ method }) => method === "POST" ? jsonResponse(SESSION_NOT_FOUND_BODY, HTTP_BAD_REQUEST)
      : jsonResponse({}));
    const caught = await rejectionOf(withSessionRevocation(CLERK_SECRET, NEW_SESSION, async () => null));
    expect(clerkErrorOf(caught).status).toBe(HTTP_BAD_REQUEST);
  });

  it("reports both errors when the operation and the revocation fail", async () => {
    installFetch(sessionsApi([], HTTP_UNAVAILABLE));
    const failure = new Error("heading never appeared");
    const caught = await rejectionOf(withSessionRevocation(CLERK_SECRET, NEW_SESSION, () => Promise.reject(failure)));
    const both = aggregateOf(caught);
    expect(both.message).toBe(REVOCATION_FAILED);
    expect(both.errors[0]).toBe(failure);
    expect(clerkErrorOf(both.errors[1]).status).toBe(HTTP_UNAVAILABLE);
  });
});

describe("MintedSessions", () => {
  it("revokes a session it opened at teardown, once", async () => {
    installFetch(({ method }) => method === "POST" && requests.length === 1 ? jsonResponse({ id: NEW_SESSION })
      : jsonResponse({}));
    const minted = new MintedSessions();
    expect(await minted.create(CLERK_SECRET, "user_fixture")).toBe(NEW_SESSION);
    await minted.revokeAll();
    await minted.revokeAll();
    expect(revokedIds()).toEqual([NEW_SESSION]);
  });

  it("forgets a session it revoked early, so teardown does not revoke it again", async () => {
    installFetch(({ method }) => method === "POST" && requests.length === 1 ? jsonResponse({ id: NEW_SESSION })
      : jsonResponse({}));
    const minted = new MintedSessions();
    await minted.revoke(await minted.create(CLERK_SECRET, "user_fixture"));
    await minted.revokeAll();
    expect(revokedIds()).toEqual([NEW_SESSION]);
  });

  it("refuses to revoke a session it did not open", async () => {
    installFetch(() => jsonResponse({}));
    expect(String(await rejectionOf(new MintedSessions().revoke(OLD_SESSION)))).toContain("not minted");
    expect(requests).toEqual([]);
  });

  it.each([
    ["a session object with no id", { object: "session" }],
    ["null", null],
    ["a bare string", NEW_SESSION],
    ["a non-string id", { id: 7 }],
  ])("refuses %s as a created session", async (_shape, body) => {
    installFetch(() => jsonResponse(body));
    expect(String(await rejectionOf(new MintedSessions().create(CLERK_SECRET, "user_fixture")))).toContain("without an id");
  });
});
