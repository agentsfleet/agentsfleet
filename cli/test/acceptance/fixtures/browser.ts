/**
 * Playwright Chromium wrapper for the CLI-auth handshake.
 *
 * Establishes a real Clerk session from a one-time sign-in ticket (the same
 * mechanism the dashboard acceptance suite's `signInAs` uses), then drives
 * the `/oauth/consent` or `/oauth/device` approval (`approval.ts`). Both flows
 * complete in the browser and return null.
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
 */

import type { Browser, BrowserContext, Page, Video } from "playwright";

import { approveOnPage } from "./approval.ts";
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

export interface SharedHandoffBrowser {
  readonly browser: Browser;
  readonly storageState: Awaited<ReturnType<typeof vercelBypassState>>;
  readonly frontendApi: string;
  readonly origin: string;
  readonly close: () => Promise<void>;
}

export interface CliAuthHandoffOptions {
  readonly loginUrl: string;
  readonly dashboardOrigin?: string;
  readonly clerkUserId: string;
  readonly timeoutMs?: number;
  readonly userCode?: string;
  readonly videoPath?: string;
  readonly shared?: SharedHandoffBrowser;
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
  waitForFunction(
    pageFunction: (origin: string) => unknown,
    arg: string,
    options?: { timeout?: number },
  ): Promise<{ jsonValue(): Promise<unknown> }>;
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

const SIGN_IN_PATH = "/sign-in";
const REDIRECT_URL_PARAM = "redirect_url";
const BLANK_PAGE = "about:blank";
/** The query parameter Clerk's sign-in page reads a one-time sign-in ticket from. */
const SIGN_IN_TICKET_PARAM = "__clerk_ticket";
const DEFAULT_TIMEOUT_MS = 30_000;

export async function prepareSharedHandoffBrowser(dashboardOrigin: string): Promise<SharedHandoffBrowser> {
  const { chromium } = await import("playwright");
  const { clerkSetup } = await import("@clerk/testing/playwright");
  await clerkSetup();
  const frontendApi = process.env[CLERK_FAPI_ENV];
  if (!frontendApi) throw new Error(`prepareSharedHandoffBrowser: clerkSetup left ${CLERK_FAPI_ENV} unset`);
  const origin = new URL(dashboardOrigin).origin;
  const storageState = await vercelBypassState(origin, process.env.VERCEL_BYPASS_SECRET);
  const proxy = acceptanceProxy();
  const browser = await chromium.launch({ headless: true, ...(proxy === undefined ? {} : { proxy }) });
  return {
    browser,
    storageState,
    frontendApi,
    origin,
    close: async () => { await browser.close().catch(() => {}); },
  };
}

export async function completeCliAuthHandoff(opts: CliAuthHandoffOptions): Promise<null> {
  if (!opts?.loginUrl) throw new Error("completeCliAuthHandoff: loginUrl required");
  if (!opts?.clerkUserId) throw new Error("completeCliAuthHandoff: clerkUserId required");
  const clerkSecret = process.env[CLERK_SECRET_KEY_ENV];
  if (!clerkSecret) throw new Error(`completeCliAuthHandoff: ${CLERK_SECRET_KEY_ENV} required`);
  let owned: SharedHandoffBrowser | null = null;
  const env = opts.shared ?? (owned = await prepareSharedHandoffBrowser(opts.dashboardOrigin ?? opts.loginUrl));
  let context: BrowserContext | undefined;
  let video: Video | null = null;
  try {
    context = await env.browser.newContext({
      storageState: env.storageState,
      ...(opts.videoPath === undefined ? {} : { recordVideo: { dir: dirname(opts.videoPath), size: { width: 1280, height: 720 } } }),
    });
    const page = await context.newPage();
    video = page.video();
    const timeoutMs = opts.timeoutMs ?? DEFAULT_TIMEOUT_MS;
    page.setDefaultTimeout(timeoutMs);
    const sessionId = await signInFixture(page, env.origin, clerkSecret, opts.clerkUserId, timeoutMs);
    const portal = { clerkSecret, clerkUserId: opts.clerkUserId, dashboardOrigin: env.origin, frontendApi: env.frontendApi, timeoutMs };
    return await withSessionRevocation(clerkSecret, sessionId, () => approveLogin(page, opts, portal, sessionId));
  } finally {
    try {
      await context?.close();
      if (video && opts.videoPath) {
        await video.saveAs(opts.videoPath);
        await video.delete();
      }
    } finally {
      if (owned !== null) await owned.close();
    }
  }
}

/**
 * Runs `operation` on the page the authorize landed on. On this Clerk instance's
 * Account Portal sign-in page, a one-time ticket first signs the fixture in on the
 * portal's own browser client, and Clerk continues to `/oauth/consent`; the
 * sessions that sign-in opens are revoked when `operation` ends.
 */
export async function signInOnPortal<T>(page: PortalPage, portal: PortalSignIn, operation: () => Promise<T>): Promise<T> {
  let landed = new URL(page.url());
  if (landed.pathname !== SIGN_IN_PATH) return await operation();
  if (landed.origin === portal.dashboardOrigin) {
    if (!landed.searchParams.has(REDIRECT_URL_PARAM)) {
      throw new Error("the app session did not carry to the authorize: it landed on the app's own sign-in page");
    }
    await settleAppSignInHandoff(page, portal.dashboardOrigin, portal.timeoutMs);
    landed = new URL(page.url());
    if (landed.pathname !== SIGN_IN_PATH) return await operation();
    if (landed.origin === portal.dashboardOrigin) {
      throw new Error("the app session did not carry to the authorize: it stayed on the app's own sign-in page");
    }
  }
  // A ticket signs in to whichever instance reads it, so it goes only to the Account
  // Portal Clerk names for this run's Frontend API, checked again once Clerk has settled the URL.
  const portalOrigin = await accountsPortalOrigin(portal.clerkSecret, portal.frontendApi);
  if (landed.origin !== portalOrigin) throw outsidePortal(landed);
  const clientId = await settledClientId(page);
  const signIn = new URL(page.url());
  if (signIn.origin !== portalOrigin || signIn.pathname !== SIGN_IN_PATH) throw outsidePortal(signIn);
  return await withClientSessionSweep(portal.clerkSecret, clientId, async () => {
    let ticketForms: ReadonlyArray<string> = [];
    try {
      const ticket = await createSignInTicket(portal.clerkSecret, portal.clerkUserId);
      ticketForms = secretForms(ticket);
      signIn.searchParams.set(SIGN_IN_TICKET_PARAM, ticket);
      await gotoWithSecret(page, signIn.toString(), ticket, portal.timeoutMs);
      return await operation();
    } catch (error: unknown) {
      // A page still loading the ticket could sign in after the sweep lists the client's
      // sessions, and Playwright quotes the ticketed URL in errors raised while it loads.
      try {
        await page.goto(BLANK_PAGE);
      } catch (leaveError: unknown) {
        throw new AggregateError([redactSecret(error, ticketForms), redactSecret(leaveError, ticketForms)],
          "the portal sign-in failed and its page could not be left");
      }
      throw redactSecret(error, ticketForms);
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
    throw redactSecret(error, forms);
  });
}

async function settleAppSignInHandoff(
  page: Pick<PortalPage, "waitForFunction">, dashboardOrigin: string, timeoutMs: number,
): Promise<void> {
  const outcome = await page.waitForFunction((origin) => {
    const loc: unknown = Reflect.get(globalThis, "location");
    const currentOrigin: unknown = typeof loc === "object" && loc !== null && "origin" in loc ? loc.origin : undefined;
    const pathname: unknown = typeof loc === "object" && loc !== null && "pathname" in loc ? loc.pathname : undefined;
    if (currentOrigin !== origin || pathname !== "/sign-in") return "forwarded";
    const clerk: unknown = Reflect.get(globalThis, "Clerk");
    if (typeof clerk !== "object" || clerk === null || !("loaded" in clerk) || clerk.loaded !== true) return false;
    return "user" in clerk && Boolean(clerk.user) ? false : "signed-out";
  }, dashboardOrigin, { timeout: timeoutMs });
  if ((await outcome.jsonValue()) === "signed-out") {
    throw new Error("the app session did not carry to the authorize: Clerk loaded signed out on the app's sign-in page");
  }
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
): Promise<null> {
  await page.evaluate(async (id) => {
    const clerk = (globalThis as unknown as { Clerk?: BrowserClerk }).Clerk;
    if (!clerk) throw new Error("Clerk client unavailable during fixture activation");
    await clerk.setActive({ session: id, navigate: async () => {} });
  }, sessionId);
  await page.waitForFunction(() =>
    Boolean((globalThis as unknown as { Clerk?: { user?: unknown } }).Clerk?.user)
  );
  await page.goto(opts.loginUrl, { waitUntil: "load", timeout: portal.timeoutMs });
  const approval = { frontendApi: portal.frontendApi, timeoutMs: portal.timeoutMs, userCode: opts.userCode };
  return await signInOnPortal(page, portal, () => approveOnPage(page, approval));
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

/**
 * `error` with each of `forms` replaced in its message and stack, its causes' and an
 * aggregate's members'; an Error keeps its class.
 */
function redactSecret(error: unknown, forms: ReadonlyArray<string>, seen = new Set<Error>()): Error {
  if (!(error instanceof Error)) return new Error(redactValues(String(error), forms));
  if (seen.has(error)) return error;
  seen.add(error);
  rewrite(error, "message", redactValues(error.message, forms));
  if (error.stack !== undefined) rewrite(error, "stack", redactValues(error.stack, forms));
  if (error.cause !== undefined) rewrite(error, "cause", redactSecret(error.cause, forms, seen));
  if (error instanceof AggregateError) {
    rewrite(error, "errors", error.errors.map((member: unknown) => redactSecret(member, forms, seen)));
  }
  return error;
}

/**
 * Sets `key` as an own property, the way `Error` holds its message. A `DOMException`, which
 * a timed-out fetch rejects with, reads its message through a getter, and assigning to it
 * throws a `TypeError` that would replace the failure.
 */
function rewrite(error: Error, key: "message" | "stack" | "cause" | "errors", value: unknown): void {
  if (Reflect.get(error, key) === value) return;
  Object.defineProperty(error, key, { value, writable: true, configurable: true });
}
