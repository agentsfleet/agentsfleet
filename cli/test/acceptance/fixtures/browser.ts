/**
 * Playwright Chromium wrapper for the CLI-auth handshake.
 *
 * Establishes a real Clerk session from a one-time sign-in ticket (the same
 * mechanism the dashboard acceptance suite's `signInAs` uses), then drives
 * the `/oauth/consent` or `/oauth/device` approval action. Both flows complete in
 * the browser and return null.
 * The development instance sends the automatic login's authorize to its Account
 * Portal sign-in page, so a second ticket signs in there before `/oauth/consent`.
 *
 * Why a ticket and not a manual cookie-mount: a Backend-API-minted
 * `__session` token lacks the `azp` claim `clerkMiddleware` now requires, so
 * a hand-mounted cookie is bounced to `/sign-in` on the first protected
 * navigation (it also zeroes `__client_uat`). Clerk’s browser client mints the cookies the
 * middleware was built to consume, so the approve page actually
 * authenticates. Requires `CLERK_PUBLISHABLE_KEY` + `CLERK_SECRET_KEY` in
 * env (resolved by global-setup); `setupClerkTestingToken` bypasses the dev
 * bot-protection on the sign-in form.
 *
 * Selector: authorize button by accessible role (`button` named /Allow/i).
 * Both PKCE loopback (`/oauth/consent`) and RFC 8628 device verification
 * (`/oauth/device?user_code=...`) conclude on `"Authorization granted"`.
 */

import type { BrowserContext, Page, Video } from "playwright";

import { accountsPortalOrigin, createSignInTicket } from "./clerk-admin.ts";
import { redactValues } from "./clerk-request.ts";
import {
  withClientSessionSweep,
  withClientSessionSweepOnFailure,
  withSessionRevocation,
} from "./clerk-sessions.ts";
import { CLERK_FAPI_ENV, CLERK_SECRET_KEY_ENV } from "./constants.ts";
import { vercelBypassState } from "./vercel-bypass.ts";
import { acceptanceProxy } from "./proxy.ts";
import { dirname } from "node:path";

export interface CliAuthHandoffOptions {
  readonly loginUrl: string;
  readonly dashboardOrigin?: string;
  readonly clerkUserId: string;
  readonly timeoutMs?: number;
  readonly userCode?: string;
  readonly videoPath?: string;
}

/** What the portal sign-in needs beyond the handoff options. */
export interface PortalSignIn {
  readonly clerkSecret: string;
  readonly clerkUserId: string;
  readonly dashboardOrigin: string;
  /** The Frontend API host `clerkSetup` recorded for this run's Clerk instance. */
  readonly frontendApi: string;
  readonly timeoutMs: number;
}

/** The part of a Playwright page the portal sign-in drives. */
export interface PortalPage {
  url(): string;
  goto(url: string, options?: { waitUntil?: "load"; timeout?: number }): Promise<unknown>;
  waitForFunction(pageFunction: () => unknown): Promise<{ jsonValue(): Promise<unknown> }>;
}

/** The part of a Playwright locator the approval drives. */
export interface ApprovalLocator {
  waitFor(options: { state: "visible"; timeout: number }): Promise<void>;
  click(): Promise<void>;
  first(): ApprovalLocator;
}

/** A routed request the approval lets through unchanged. */
export interface ApprovalRoute {
  continue(): Promise<void>;
}

/** The part of a Playwright page the approval drives. */
export interface ApprovalPage {
  getByRole(role: "button" | "heading", options: { name: RegExp }): ApprovalLocator;
  locator(selector: string): { textContent(): Promise<string | null> };
  route(url: (url: URL) => boolean, handler: (route: ApprovalRoute) => Promise<void>): Promise<unknown>;
}

interface BrowserClerk {
  readonly client?: {
    readonly signIn: {
      create(input: { strategy: string; ticket: string }): Promise<{
        readonly status: string;
        readonly createdSessionId?: string | null;
      }>;
    };
  };
  setActive(input: {
    session: string;
    navigate: () => Promise<void>;
  }): Promise<void>;
}

const APPROVE_BUTTON_NAME = /Allow/i;
const SIGN_IN_PATH = "/sign-in";
const BLANK_PAGE = "about:blank";
/** The query parameter Clerk's sign-in page reads a one-time sign-in ticket from. */
const SIGN_IN_TICKET_PARAM = "__clerk_ticket";
/** The Frontend API path of the consent page's submit, which Clerk answers with a redirect to the CLI's loopback. */
const CONSENT_SUBMIT_PATH = "/v1/me/oauth/consent/";
const DEFAULT_TIMEOUT_MS = 30_000;

export async function completeCliAuthHandoff(opts: CliAuthHandoffOptions): Promise<string | null> {
  if (!opts?.loginUrl) throw new Error("completeCliAuthHandoff: loginUrl required");
  if (!opts?.clerkUserId) throw new Error("completeCliAuthHandoff: clerkUserId required");
  const clerkSecret = process.env[CLERK_SECRET_KEY_ENV];
  if (!clerkSecret) throw new Error(`completeCliAuthHandoff: ${CLERK_SECRET_KEY_ENV} required`);
  const { chromium } = await import("playwright");
  const { clerkSetup } = await import("@clerk/testing/playwright");
  await clerkSetup();
  const frontendApi = process.env[CLERK_FAPI_ENV];
  if (!frontendApi) throw new Error(`completeCliAuthHandoff: clerkSetup left ${CLERK_FAPI_ENV} unset`);
  const origin = opts.dashboardOrigin ? new URL(opts.dashboardOrigin).origin : new URL(opts.loginUrl).origin;
  const storageState = await vercelBypassState(origin, process.env.VERCEL_BYPASS_SECRET);
  const proxy = acceptanceProxy();
  const browser = await chromium.launch({ headless: true, ...(proxy === undefined ? {} : {proxy}) });
  let context: BrowserContext | undefined;
  let video: Video | null = null;
  try {
    context = await browser.newContext({ storageState,
      ...(opts.videoPath === undefined ? {} : {recordVideo: {dir: dirname(opts.videoPath), size: {width: 1280, height: 720}}}),
    });
    const page = await context.newPage();
    video = page.video();
    const timeoutMs = opts.timeoutMs ?? DEFAULT_TIMEOUT_MS;
    page.setDefaultTimeout(timeoutMs);
    const sessionId = await signInFixture(page, origin, clerkSecret, opts.clerkUserId, timeoutMs);
    const portal = { clerkSecret, clerkUserId: opts.clerkUserId, dashboardOrigin: origin, frontendApi, timeoutMs };
    return await withSessionRevocation(clerkSecret, sessionId, () => approveLogin(page, opts, portal, sessionId));
  } finally {
    try {
      await context?.close();
      if (video && opts.videoPath) {
        await video.saveAs(opts.videoPath);
        await video.delete();
      }
    } finally { await browser.close().catch(() => {}); }
  }
}

/**
 * Runs `operation` on the page the authorize landed on. On this Clerk instance's
 * Account Portal sign-in page, a one-time ticket first signs the fixture in on the
 * portal's own browser client, and Clerk continues to `/oauth/consent`; the
 * sessions that sign-in opens are revoked when `operation` ends.
 */
export async function signInOnPortal<T>(page: PortalPage, portal: PortalSignIn, operation: () => Promise<T>): Promise<T> {
  const landed = new URL(page.url());
  if (landed.pathname !== SIGN_IN_PATH) return await operation();
  if (landed.origin === portal.dashboardOrigin) {
    throw new Error("the app session did not carry to the authorize: it landed on the app's own sign-in page");
  }
  // A ticket signs in to whichever instance reads it, so it goes only to the Account
  // Portal Clerk names for this run's Frontend API, checked again once Clerk has settled the URL.
  const portalOrigin = await accountsPortalOrigin(portal.clerkSecret, portal.frontendApi);
  if (landed.origin !== portalOrigin) throw outsidePortal(landed);
  const clientId = await settledClientId(page);
  const signIn = new URL(page.url());
  if (signIn.origin !== portalOrigin || signIn.pathname !== SIGN_IN_PATH) throw outsidePortal(signIn);
  return await withClientSessionSweep(portal.clerkSecret, clientId, async () => {
    try {
      const ticket = await createSignInTicket(portal.clerkSecret, portal.clerkUserId);
      signIn.searchParams.set(SIGN_IN_TICKET_PARAM, ticket);
      await gotoWithSecret(page, signIn.toString(), ticket, portal.timeoutMs);
      return await operation();
    } catch (error: unknown) {
      // A page still loading the ticket could sign in after the sweep lists the client's sessions.
      try {
        await page.goto(BLANK_PAGE);
      } catch (leaveError: unknown) {
        throw new AggregateError([error, leaveError], "the portal sign-in failed and its page could not be left");
      }
      throw error;
    }
  });
}

/**
 * Navigates to a URL that carries `secret`. A failed navigation's error quotes its
 * URL, so it is rethrown with `secret` redacted in each form a URL can carry it.
 */
export async function gotoWithSecret(
  page: Pick<PortalPage, "goto">, url: string, secret: string, timeoutMs: number,
): Promise<void> {
  const forms = secretForms(secret);
  await page.goto(url, { waitUntil: "load", timeout: timeoutMs }).catch((error: unknown) => {
    if (!(error instanceof Error)) throw new Error(redactValues(String(error), forms));
    error.message = redactValues(error.message, forms);
    if (error.stack !== undefined) error.stack = redactValues(error.stack, forms);
    throw error;
  });
}

/** Clicks Allow on the consent or device page and waits for the granted heading. */
export async function approveOnPage(page: ApprovalPage, opts: CliAuthHandoffOptions, portal: PortalSignIn): Promise<null> {
  const { frontendApi, timeoutMs } = portal;
  const approve = page.getByRole("button", { name: APPROVE_BUTTON_NAME });
  await approve.waitFor({ state: "visible", timeout: timeoutMs });
  if (opts.userCode !== undefined) {
    const bodyText = (await page.locator("body").textContent()) ?? "";
    if (!bodyText.includes(opts.userCode)) {
      throw new Error("The browser device verification page does not display the terminal user_code");
    }
  }
  // The testing token's context route replays each Frontend API request from Node
  // and follows redirects, so the consent submit would reach the CLI's loopback from
  // Node, once per retry; this page route lets the browser send it once itself.
  let consentSubmitted = false;
  await page.route((url) => url.host === frontendApi && url.pathname.startsWith(CONSENT_SUBMIT_PATH), (route) => {
    consentSubmitted = true;
    return route.continue();
  });
  await approve.click();
  const completed = page.getByRole("heading", { name: /Authorization granted|Signed in/i });
  await completed.first().waitFor({ state: "visible", timeout: timeoutMs }).catch((error: unknown) => {
    // The device page submits to agentsfleet, so only the PKCE consent must cross the route.
    if (opts.userCode === undefined && !consentSubmitted) {
      throw new Error(`no consent submit reached ${frontendApi}${CONSENT_SUBMIT_PATH}; Clerk's consent path may have moved`, { cause: error });
    }
    throw error;
  });
  return null;
}

async function signInFixture(
  page: Page, origin: string, clerkSecret: string, clerkUserId: string, timeoutMs: number,
): Promise<string> {
  const { setupClerkTestingToken } = await import("@clerk/testing/playwright");
  await setupClerkTestingToken({ page });
  await page.goto(`${origin}${SIGN_IN_PATH}`, { waitUntil: "load", timeout: timeoutMs });
  const browserClientId = await settledClientId(page);
  const ticket = await createSignInTicket(clerkSecret, clerkUserId);
  return withClientSessionSweepOnFailure(clerkSecret, browserClientId, () =>
    page.evaluate(async (signInTicket) => {
      const clerk = (globalThis as unknown as { Clerk?: BrowserClerk }).Clerk;
      if (!clerk?.client) throw new Error("Clerk client unavailable during fixture sign-in");
      const attempt = await clerk.client.signIn.create({ strategy: "ticket", ticket: signInTicket });
      if (attempt.status !== "complete" || !attempt.createdSessionId) {
        throw new Error(`fixture ticket sign-in did not complete (${attempt.status})`);
      }
      return attempt.createdSessionId;
    }, ticket)
  );
}

async function approveLogin(
  page: Page, opts: CliAuthHandoffOptions, portal: PortalSignIn, sessionId: string,
): Promise<string | null> {
  await page.evaluate(async (id) => {
    const clerk = (globalThis as unknown as { Clerk?: BrowserClerk }).Clerk;
    if (!clerk) throw new Error("Clerk client unavailable during fixture activation");
    await clerk.setActive({ session: id, navigate: async () => {} });
  }, sessionId);
  await page.waitForFunction(() =>
    Boolean((globalThis as unknown as { Clerk?: { user?: unknown } }).Clerk?.user)
  );
  await page.goto(opts.loginUrl, { waitUntil: "load", timeout: portal.timeoutMs });
  return await signInOnPortal(page, portal, () => approveOnPage(page, opts, portal));
}

// A sign-in page navigates again while Clerk loads, so the client id is read in the
// same wait that sees Clerk loaded, as a string no later navigation can invalidate.
async function settledClientId(page: Pick<PortalPage, "waitForFunction">): Promise<string> {
  const loaded = await page.waitForFunction(() => {
    const clerk: unknown = Reflect.get(globalThis, "Clerk");
    if (typeof clerk !== "object" || clerk === null || !("loaded" in clerk) || clerk.loaded !== true) return false;
    const client: unknown = "client" in clerk ? clerk.client : undefined;
    const id: unknown = typeof client === "object" && client !== null && "id" in client ? client.id : undefined;
    return typeof id === "string" ? id : false;
  });
  const clientId: unknown = await loaded.jsonValue();
  if (typeof clientId !== "string") throw new Error("Clerk client id unavailable on the sign-in page");
  return clientId;
}

function outsidePortal(url: URL): Error {
  return new Error(`the authorize landed on a sign-in page outside this Clerk instance's Account Portal (${url.origin}${url.pathname})`);
}

/** A URL carries a secret raw, percent-encoded, or form-encoded by `URLSearchParams`. */
function secretForms(secret: string): ReadonlyArray<string> {
  return [secret, encodeURIComponent(secret), new URLSearchParams([["", secret]]).toString().slice(1)];
}
