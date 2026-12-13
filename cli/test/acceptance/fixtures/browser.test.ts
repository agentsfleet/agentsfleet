import { afterEach, beforeEach, describe, expect, it } from "bun:test";

import {
  type ApprovalLocator,
  type ApprovalPage,
  type ApprovalRoute,
  type PortalPage,
  type PortalSignIn,
  approveOnPage,
  gotoWithSecret,
  signInOnPortal,
} from "./browser.ts";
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
  /** Leaving for the blank page fails. */
  readonly blankNavigation?: boolean;
}

interface ApprovalScene {
  /** Clicking Allow sends this URL's request through the page's routes. */
  readonly submits?: string;
  readonly headingAppears: boolean;
  readonly bodyText?: string;
}

class NavigationTimeout extends Error {}

// A one-time sign-in ticket in a public CI log signs in as the fixture user
// until it expires, and one sent to another Clerk instance signs in there, so
// these checks pin where a ticket may go and that a failed navigation hides it.
// A ticket keeps to characters percent-encoding leaves alone.
const TICKET = "fixture-sign-in-ticket.body_x";
const SIGN_IN_URL = `https://portal.example.test/sign-in?__clerk_ticket=${TICKET}`;
// Percent-encoding and form-encoding change these characters, and differently.
const ENCODED_SECRET = "base64/secret+padding== a~b!c(d)'e";
const TIMEOUT_MS = 1_000;
const CLIENT_ID = "client_portal";
const PORTAL_SESSION = "sess_portal";
const DASHBOARD_ORIGIN = "https://app.example.test";
const PORTAL_ORIGIN = "https://portal.example.test";
const PORTAL_SIGN_IN = `${PORTAL_ORIGIN}/sign-in?redirect_url=%2Foauth%2Fconsent`;
const BLANK_PAGE = "about:blank";
const SETTLE_CLERK = "settle Clerk";
const HTTP_UNAVAILABLE = 503;
const USER_CODE = "WXYZ-1234";
const CONSENT_SUBMIT_URL = `https://${"fapi.example.test"}/v1/me/oauth/consent/client_cli`;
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
  return {
    url: () => urls[Math.min(read++, urls.length - 1)] ?? "",
    goto: async (url: string): Promise<null> => {
      events.push(`goto ${url}`);
      if (failures.ticketNavigation === true && url.includes(TICKET)) {
        throw new Error(`page.goto: net::ERR_ABORTED at ${url}`);
      }
      if (failures.blankNavigation === true && url === BLANK_PAGE) throw new Error("page.goto: Target page closed");
      return null;
    },
    waitForFunction: async () => {
      events.push(SETTLE_CLERK);
      return { jsonValue: async (): Promise<unknown> => CLIENT_ID };
    },
  };
}

async function failureOf(navigation: (url: string) => unknown, url = SIGN_IN_URL, secret = TICKET): Promise<Error> {
  const page = {
    goto: async (target: string): Promise<null> => {
      throw navigation(target);
    },
  };
  try {
    await gotoWithSecret(page, url, secret, TIMEOUT_MS);
  } catch (error: unknown) {
    if (error instanceof Error) return error;
    throw new Error(`expected an Error, got ${String(error)}`);
  }
  throw new Error("expected the navigation to fail");
}

/** A consent or device page: Allow is visible, and clicking it sends `submits` through the page's routes. */
function approvalPage(scene: ApprovalScene): ApprovalPage {
  const routes: { matches: (url: URL) => boolean; handle: (route: ApprovalRoute) => Promise<void> }[] = [];
  const passThrough: ApprovalRoute = { continue: async () => {} };
  const button: ApprovalLocator = {
    waitFor: async () => {},
    click: async () => {
      if (scene.submits === undefined) return;
      const submitted = new URL(scene.submits);
      for (const route of routes) if (route.matches(submitted)) await route.handle(passThrough);
    },
    first: () => button,
  };
  const heading: ApprovalLocator = {
    waitFor: async () => {
      if (!scene.headingAppears) throw new NavigationTimeout("locator.waitFor: Timeout exceeded");
    },
    click: async () => {},
    first: () => heading,
  };
  return {
    getByRole: (role) => role === "button" ? button : heading,
    locator: () => ({ textContent: async () => scene.bodyText ?? "" }),
    route: async (matches, handle) => {
      routes.push({ matches, handle });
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

describe("gotoWithSecret", () => {
  it("keeps the ticket out of a timed-out navigation and keeps the error's class", async () => {
    const failure = await failureOf((url) =>
      new NavigationTimeout(`page.goto: Timeout ${TIMEOUT_MS}ms exceeded.\nCall log:\n  - navigating to "${url}"`));
    expect(failure).toBeInstanceOf(NavigationTimeout);
    expect(failure.message).toContain("[REDACTED]");
    expect(failure.message).not.toContain(TICKET);
    expect(failure.stack ?? "").not.toContain(TICKET);
  });

  it("keeps a percent-encoded secret out of a network failure", async () => {
    const url = `${PORTAL_ORIGIN}/sign-in?__clerk_ticket=${encodeURIComponent(ENCODED_SECRET)}`;
    const failure = await failureOf((target) => new Error(`page.goto: net::ERR_FAILED at ${target}`), url, ENCODED_SECRET);
    expect(failure.message).toContain("net::ERR_FAILED");
    expect(failure.message).not.toContain(encodeURIComponent(ENCODED_SECRET));
  });

  it("keeps a secret out of an error quoting the URL searchParams built", async () => {
    const url = new URL(`${PORTAL_ORIGIN}/sign-in`);
    url.searchParams.set("__clerk_ticket", ENCODED_SECRET);
    const failure = await failureOf((target) => new Error(`page.goto: net::ERR_FAILED at ${target}`),
      url.toString(), ENCODED_SECRET);
    expect(failure.message).toBe(`page.goto: net::ERR_FAILED at ${PORTAL_ORIGIN}/sign-in?__clerk_ticket=[REDACTED]`);
  });

  it("keeps the ticket out of a navigation that rejects with a bare string", async () => {
    const failure = await failureOf((url) => `navigating to "${url}" failed`);
    expect(failure.message).toBe(`navigating to "https://portal.example.test/sign-in?__clerk_ticket=[REDACTED]" failed`);
  });

  it("navigates to the URL with the caller's timeout when nothing fails", async () => {
    const calls: { url: string; timeout: number | undefined }[] = [];
    const page = {
      goto: async (url: string, options?: { timeout?: number }): Promise<null> => {
        calls.push({ url, timeout: options?.timeout });
        return null;
      },
    };
    await gotoWithSecret(page, SIGN_IN_URL, TICKET, TIMEOUT_MS);
    expect(calls).toEqual([{ url: SIGN_IN_URL, timeout: TIMEOUT_MS }]);
  });
});

describe("signInOnPortal", () => {
  it("runs the approval straight away on a page that is not a sign-in page", async () => {
    installClerk();
    expect(await signInOnPortal(pageAt(`${DASHBOARD_ORIGIN}/oauth/consent`), PORTAL, async () => "approved"))
      .toBe("approved");
    expect(events).toEqual([]);
  });

  it("refuses the app's own sign-in page before asking Clerk for anything", async () => {
    installClerk();
    expect(await rejectionOf(signInOnPortal(pageAt(`${DASHBOARD_ORIGIN}/sign-in`), PORTAL, async () => "approved")))
      .toContain("app's own sign-in page");
    expect(events).toEqual([]);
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
      `goto ${PORTAL_SIGN_IN}&__clerk_ticket=${TICKET}`,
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

  it("reports both failures when the page cannot be left after the approval fails", async () => {
    installClerk();
    const failure = new Error("consent never appeared");
    const blankFails = portalPage([PORTAL_SIGN_IN], { blankNavigation: true });
    const caught = await errorOf(signInOnPortal(blankFails, PORTAL, () => Promise.reject(failure)));
    if (!(caught instanceof AggregateError)) throw new Error(`expected an AggregateError, got ${String(caught)}`);
    expect(caught.errors[0]).toBe(failure);
    expect(String(caught.errors[1])).toContain("Target page closed");
    expect(events.slice(-2)).toEqual(["GET /sessions", `POST /sessions/${PORTAL_SESSION}/revoke`]);
  });
});

describe("approveOnPage", () => {
  it("lets the consent submit through on this run's Frontend API and resolves once access is granted", async () => {
    expect(await approveOnPage(approvalPage({ submits: CONSENT_SUBMIT_URL, headingAppears: true }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId,
    }, PORTAL)).toBeNull();
  });

  it("names a consent submit that never crossed its route", async () => {
    const caught = await errorOf(approveOnPage(approvalPage({ headingAppears: false }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId,
    }, PORTAL));
    if (!(caught instanceof Error)) throw new Error(`expected an Error, got ${String(caught)}`);
    expect(caught.message).toContain(`no consent submit reached ${PORTAL.frontendApi}/v1/me/oauth/consent/`);
    expect(caught.cause).toBeInstanceOf(NavigationTimeout);
  });

  it.each([
    ["on another host", `https://other-fapi.example.test/v1/me/oauth/consent/client_cli`],
    ["in a query string", `https://${PORTAL.frontendApi}/v1/client?next=/v1/me/oauth/consent/client_cli`],
  ])("does not route a consent path %s", async (_where, submits) => {
    const caught = await errorOf(approveOnPage(approvalPage({ submits, headingAppears: false }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId,
    }, PORTAL));
    expect(String(caught)).toContain("no consent submit reached");
  });

  it("rethrows the heading timeout itself once the submit was routed", async () => {
    const caught = await errorOf(approveOnPage(approvalPage({ submits: CONSENT_SUBMIT_URL, headingAppears: false }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId,
    }, PORTAL));
    expect(caught).toBeInstanceOf(NavigationTimeout);
  });

  it("rethrows the heading timeout itself on the device page, which submits to agentsfleet", async () => {
    const caught = await errorOf(approveOnPage(approvalPage({ headingAppears: false, bodyText: `Code ${USER_CODE}` }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId, userCode: USER_CODE,
    }, PORTAL));
    expect(caught).toBeInstanceOf(NavigationTimeout);
  });

  it("refuses a device page that does not show the terminal's code", async () => {
    const caught = await errorOf(approveOnPage(approvalPage({ headingAppears: true, bodyText: "Code ABCD-0000" }), {
      loginUrl: SIGN_IN_URL, clerkUserId: PORTAL.clerkUserId, userCode: USER_CODE,
    }, PORTAL));
    expect(String(caught)).toContain("does not display the terminal user_code");
  });
});
