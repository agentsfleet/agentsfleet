import { afterEach, beforeEach, describe, expect, it } from "bun:test";

import { type PortalPage, type PortalSignIn, signInOnPortal } from "./browser.ts";
import { ClerkRequestError } from "./clerk-request.ts";

interface ClerkReplies {
  /** The domains `/domains` lists; by default a foreign instance's, then this run's. */
  readonly domains?: ReadonlyArray<Record<string, string>>;
  /** The status `/sign_in_tokens` fails with; by default it mints `TICKET`. */
  readonly signInTokenStatus?: number;
}

interface PageFailures {
  /** A navigation that carries the ticket fails quoting its URL, as Playwright's call log does. */
  readonly ticketNavigation?: boolean;
  /** Leaving for the blank page is interrupted by the ticketed navigation, which Playwright names. */
  readonly blankNavigation?: boolean;
  /** The outcome the app sign-in handoff wait resolves with before Clerk's portal client id is read. */
  readonly appHandoffOutcome?: string;
}

// A one-time sign-in ticket sent to another Clerk instance signs in there, so
// these checks pin where a ticket may go and that a failed sign-in hides it.
const TICKET = "fixture-sign-in-ticket.body_x";
const TIMEOUT_MS = 1_000;
const CLIENT_ID = "client_portal";
const PORTAL_SESSION = "sess_portal";
const DASHBOARD_ORIGIN = "https://app.example.test";
const APP_SIGN_IN_REDIRECT = `${DASHBOARD_ORIGIN}/sign-in?redirect_url=https%3A%2F%2Ffapi.example.test%2Foauth%2Fauthorize-with-immediate-redirect`;
const PORTAL_ORIGIN = "https://portal.example.test";
const PORTAL_SIGN_IN = `${PORTAL_ORIGIN}/sign-in?redirect_url=%2Foauth%2Fconsent`;
const BLANK_PAGE = "about:blank";
const SETTLE_CLERK = "settle Clerk";
const HTTP_UNAVAILABLE = 503;
const TICKETED_PORTAL_SIGN_IN = `${PORTAL_SIGN_IN}&__clerk_ticket=${TICKET}`;
const OTHER_DOMAIN = { frontend_api_url: "https://other-fapi.example.test", accounts_portal_url: "https://other-portal.example.test" };
const PORTAL: PortalSignIn = {
  clerkSecret: "fixture-clerk-secret",
  clerkUserId: "user_fixture",
  dashboardOrigin: DASHBOARD_ORIGIN,
  frontendApi: "fapi.example.test",
  timeoutMs: TIMEOUT_MS,
};

let originalFetch: typeof globalThis.fetch;
/** Every Clerk call and page navigation, in the order they happened. */
let events: string[];

function jsonResponse(value: unknown): Response {
  return new Response(JSON.stringify(value), { headers: { "Content-Type": "application/json" } });
}

/** Answers Clerk's Backend API for one portal sign-in; the second session list holds the portal session. */
function installClerk(replies: ClerkReplies = {}): void {
  const domains = replies.domains
    ?? [OTHER_DOMAIN, { frontend_api_url: `https://${PORTAL.frontendApi}`, accounts_portal_url: PORTAL_ORIGIN }];
  let listed = 0;
  globalThis.fetch = Object.assign(
    async (input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]): Promise<Response> => {
      const url = new URL(String(input));
      const path = url.pathname.replace(/^\/v1/, "");
      events.push(`${init?.method ?? "GET"} ${path}`);
      if (path === "/domains") return jsonResponse({ data: domains });
      if (path === "/sessions") return jsonResponse(listed++ === 0 ? [] : [{ id: PORTAL_SESSION }]);
      if (path === "/sign_in_tokens") {
        return replies.signInTokenStatus === undefined ? jsonResponse({ token: TICKET })
          : new Response("unavailable", { status: replies.signInTokenStatus });
      }
      return jsonResponse({});
    },
    { preconnect: originalFetch.preconnect },
  );
}

/** A page whose `url()` answers `urls` in turn, keeping the last, and that records each navigation and Clerk wait. */
function pageAt(...urls: string[]): PortalPage {
  return portalPage(urls, {});
}

function portalPage(urls: ReadonlyArray<string>, failures: PageFailures): PortalPage {
  let read = 0;
  let handoffConsumed = false;
  return {
    url: () => urls[Math.min(read++, urls.length - 1)] ?? "",
    goto: async (url: string): Promise<null> => {
      events.push(`goto ${url}`);
      if (failures.ticketNavigation === true && url.includes(TICKET)) {
        throw new Error(`page.goto: net::ERR_ABORTED at ${url}`);
      }
      if (failures.blankNavigation === true && url === BLANK_PAGE) {
        throw new Error(`page.goto: Navigation to "${url}" is interrupted by another navigation to "${TICKETED_PORTAL_SIGN_IN}"`);
      }
      return null;
    },
    waitForFunction: async () => {
      if (!handoffConsumed && failures.appHandoffOutcome !== undefined) {
        handoffConsumed = true;
        const outcome = failures.appHandoffOutcome;
        events.push(`handoff ${outcome}`);
        return { jsonValue: async (): Promise<unknown> => outcome };
      }
      events.push(SETTLE_CLERK);
      return { jsonValue: async (): Promise<unknown> => CLIENT_ID };
    },
  };
}

async function errorOf(promise: Promise<unknown>): Promise<unknown> {
  try {
    await promise;
  } catch (error: unknown) {
    return error;
  }
  throw new Error("expected a rejection");
}

async function rejectionOf(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (error: unknown) {
    return String(error);
  }
  throw new Error("expected a rejection");
}

beforeEach(() => {
  originalFetch = globalThis.fetch;
  events = [];
});

afterEach(() => {
  globalThis.fetch = originalFetch;
});

describe("signInOnPortal", () => {
  it("runs the approval straight away on a page that is not a sign-in page", async () => {
    installClerk();
    expect(await signInOnPortal(pageAt(`${DASHBOARD_ORIGIN}/oauth/consent`), PORTAL, async () => "approved"))
      .toBe("approved");
    expect(events).toEqual([]);
  });

  it("refuses the app's own sign-in page when no redirect_url is present", async () => {
    installClerk();
    expect(await rejectionOf(signInOnPortal(pageAt(`${DASHBOARD_ORIGIN}/sign-in`), PORTAL, async () => "approved")))
      .toContain("app's own sign-in page");
    expect(events).toEqual([]);
  });

  it("waits for the signed-in app sign-in page to forward to consent and then runs the approval", async () => {
    installClerk();
    const page = portalPage([APP_SIGN_IN_REDIRECT, `${DASHBOARD_ORIGIN}/oauth/consent`], { appHandoffOutcome: "forwarded" });
    expect(await signInOnPortal(page, PORTAL, async () => {
      events.push("approve");
      return "approved";
    })).toBe("approved");
    expect(events).toEqual(["handoff forwarded", "approve"]);
  });

  it("fails fast when Clerk loads signed out on the app sign-in page during handoff", async () => {
    installClerk();
    const page = portalPage([APP_SIGN_IN_REDIRECT], { appHandoffOutcome: "signed-out" });
    expect(await rejectionOf(signInOnPortal(page, PORTAL, async () => "approved")))
      .toContain("Clerk loaded signed out on the app's sign-in page");
    expect(events).toEqual(["handoff signed-out"]);
  });

  it("refuses when the app sign-in handoff settles without leaving the app sign-in page", async () => {
    installClerk();
    const page = portalPage([APP_SIGN_IN_REDIRECT, APP_SIGN_IN_REDIRECT], { appHandoffOutcome: "forwarded" });
    expect(await rejectionOf(signInOnPortal(page, PORTAL, async () => "approved")))
      .toContain("stayed on the app's own sign-in page");
    expect(events).toEqual(["handoff forwarded"]);
  });

  it("continues into Account Portal ticket sign-in if the app sign-in page forwards to the portal", async () => {
    installClerk();
    const page = portalPage([APP_SIGN_IN_REDIRECT, PORTAL_SIGN_IN], { appHandoffOutcome: "forwarded" });
    expect(await signInOnPortal(page, PORTAL, async () => {
      events.push("approve");
      return "approved";
    })).toBe("approved");
    expect(events).toEqual([
      "handoff forwarded",
      "GET /domains",
      SETTLE_CLERK,
      "GET /sessions",
      "POST /sign_in_tokens",
      `goto ${TICKETED_PORTAL_SIGN_IN}`,
      "approve",
      "GET /sessions",
      `POST /sessions/${PORTAL_SESSION}/revoke`,
    ]);
  });

  it("refuses a sign-in page outside the Account Portal Clerk names, before waiting on it", async () => {
    installClerk();
    expect(await rejectionOf(signInOnPortal(pageAt("https://elsewhere.example.test/sign-in"), PORTAL, async () => "approved")))
      .toContain("outside this Clerk instance's Account Portal");
    expect(events).toEqual(["GET /domains"]);
  });

  it("refuses when Clerk names no Account Portal for this run's Frontend API", async () => {
    installClerk({ domains: [OTHER_DOMAIN] });
    expect(await rejectionOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, async () => "approved")))
      .toContain(`names no Account Portal for the Frontend API ${PORTAL.frontendApi}`);
    expect(events).toEqual(["GET /domains"]);
  });

  it("refuses when the settled page stays on the portal but leaves its sign-in page", async () => {
    installClerk();
    expect(await rejectionOf(signInOnPortal(pageAt(PORTAL_SIGN_IN, `${PORTAL_ORIGIN}/sign-up`), PORTAL, async () => "approved")))
      .toContain(`(${PORTAL_ORIGIN}/sign-up)`);
    expect(events).toEqual(["GET /domains", SETTLE_CLERK]);
  });

  it("refuses when the settled page has left the portal's sign-in page", async () => {
    installClerk();
    const moved = pageAt(PORTAL_SIGN_IN, "https://elsewhere.example.test/sign-in");
    expect(await rejectionOf(signInOnPortal(moved, PORTAL, async () => "approved")))
      .toContain("(https://elsewhere.example.test/sign-in)");
    expect(events).toEqual(["GET /domains", SETTLE_CLERK]);
  });

  it("signs in on the portal with a ticket, approves, then revokes the portal session", async () => {
    installClerk();
    expect(await signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, async () => {
      events.push("approve");
      return "approved";
    })).toBe("approved");
    expect(events).toEqual([
      "GET /domains",
      SETTLE_CLERK,
      "GET /sessions",
      "POST /sign_in_tokens",
      `goto ${TICKETED_PORTAL_SIGN_IN}`,
      "approve",
      "GET /sessions",
      `POST /sessions/${PORTAL_SESSION}/revoke`,
    ]);
  });

  it("leaves the ticket page before the sweep lists sessions when the approval fails", async () => {
    installClerk();
    const failure = new Error("consent never appeared");
    expect(await rejectionOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, () => Promise.reject(failure))))
      .toBe(String(failure));
    expect(events.slice(events.indexOf("POST /sign_in_tokens") + 2)).toEqual([
      `goto ${BLANK_PAGE}`,
      "GET /sessions",
      `POST /sessions/${PORTAL_SESSION}/revoke`,
    ]);
  });

  it("leaves a failed ticket page before the sweep and keeps the ticket out of the error", async () => {
    installClerk();
    const failing = portalPage([PORTAL_SIGN_IN], { ticketNavigation: true });
    const failure = await rejectionOf(signInOnPortal(failing, PORTAL, async () => "approved"));
    expect(failure).toContain("net::ERR_ABORTED");
    expect(failure).not.toContain(TICKET);
    expect(events.slice(events.indexOf("POST /sign_in_tokens") + 2)).toEqual([
      `goto ${BLANK_PAGE}`,
      "GET /sessions",
      `POST /sessions/${PORTAL_SESSION}/revoke`,
    ]);
  });

  it("leaves the page and sweeps when Clerk will not mint the ticket", async () => {
    installClerk({ signInTokenStatus: HTTP_UNAVAILABLE });
    const refused = await errorOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, async () => "approved"));
    if (!(refused instanceof ClerkRequestError)) throw new Error(`expected a ClerkRequestError, got ${String(refused)}`);
    expect(refused.status).toBe(HTTP_UNAVAILABLE);
    expect(events).toEqual([
      "GET /domains",
      SETTLE_CLERK,
      "GET /sessions",
      "POST /sign_in_tokens",
      `goto ${BLANK_PAGE}`,
      "GET /sessions",
      `POST /sessions/${PORTAL_SESSION}/revoke`,
    ]);
  });

  it.each([
    ["an Error", (text: string): Error => new Error(text)],
    ["a DOMException, whose message is read-only", (text: string): Error => new DOMException(text, "TimeoutError")],
  ])("keeps the ticket out of %s quoting the ticketed page, and rethrows that error", async (_kind, build) => {
    installClerk();
    const failure = build(`locator.waitFor: Timeout exceeded\n  - navigated to "${TICKETED_PORTAL_SIGN_IN}"`);
    const caught = await errorOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, () => Promise.reject(failure)));
    expect(caught).toBe(failure);
    expect(failure.message).toContain("[REDACTED]");
    expect(failure.message).not.toContain(TICKET);
    expect(failure.stack ?? "").not.toContain(TICKET);
  });

  it("keeps the ticket out of the cause an approval failure wraps", async () => {
    installClerk();
    const timeout = new Error(`locator.waitFor: Timeout exceeded\n  - navigated to "${TICKETED_PORTAL_SIGN_IN}"`);
    const failure = new Error("no consent submit reached the route", { cause: timeout });
    await errorOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, () => Promise.reject(failure)));
    expect(failure.cause).toBe(timeout);
    expect(timeout.message).not.toContain(TICKET);
    expect(timeout.stack ?? "").not.toContain(TICKET);
  });

  it("redacts an error that is its own cause once, without recursing forever", async () => {
    installClerk();
    const failure = new Error(`page.goto: net::ERR_ABORTED at ${TICKETED_PORTAL_SIGN_IN}`);
    failure.cause = failure;
    expect(await errorOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, () => Promise.reject(failure)))).toBe(failure);
    expect(failure.message).not.toContain(TICKET);
  });

  it("keeps the ticket out of each member of an aggregate the approval rejects with", async () => {
    installClerk();
    const member = new Error(`page.goto: net::ERR_ABORTED at ${TICKETED_PORTAL_SIGN_IN}`);
    await errorOf(signInOnPortal(pageAt(PORTAL_SIGN_IN), PORTAL, () => Promise.reject(new AggregateError([member], "both failed"))));
    expect(member.message).toContain("net::ERR_ABORTED");
    expect(member.message).not.toContain(TICKET);
  });

  it("reports both failures, ticket redacted, when the page cannot be left after the approval fails", async () => {
    installClerk();
    const failure = new Error(`locator.waitFor: Timeout exceeded\n  - navigated to "${TICKETED_PORTAL_SIGN_IN}"`);
    const blankFails = portalPage([PORTAL_SIGN_IN], { blankNavigation: true });
    const caught = await errorOf(signInOnPortal(blankFails, PORTAL, () => Promise.reject(failure)));
    if (!(caught instanceof AggregateError)) throw new Error(`expected an AggregateError, got ${String(caught)}`);
    expect(caught.errors[0]).toBe(failure);
    expect(String(caught.errors[1])).toContain("is interrupted by another navigation");
    for (const member of caught.errors) {
      expect(String(member)).not.toContain(TICKET);
      expect(member instanceof Error ? member.stack ?? "" : "").not.toContain(TICKET);
    }
    expect(events.slice(-2)).toEqual(["GET /sessions", `POST /sessions/${PORTAL_SESSION}/revoke`]);
  });
});
