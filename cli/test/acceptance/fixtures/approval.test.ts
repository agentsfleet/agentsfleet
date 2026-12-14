import { describe, expect, it } from "bun:test";

import {
  type ApprovalLocator,
  type ApprovalOptions,
  type ApprovalPage,
  type ApprovalRoute,
  approveOnPage,
} from "./approval.ts";

interface ApprovalScene {
  /** Clicking Allow sends this URL's request through the page's routes. */
  readonly submits?: string;
  readonly headingAppears: boolean;
  readonly bodyText?: string;
}

interface ScenePage {
  readonly page: ApprovalPage;
  /** How many requests a route let through to the network. */
  continued(): number;
  /** How many routes the page still holds. */
  routed(): number;
}

class HeadingTimeout extends Error {}

// The consent submit must cross the page route exactly once, so the CLI's
// loopback sees one code; these checks pin which requests the route takes and
// how a missing grant is named.
const FRONTEND_API = "fapi.example.test";
const CONSENT_SUBMIT_URL = `https://${FRONTEND_API}/v1/me/oauth/consent/client_cli`;
const USER_CODE = "WXYZ-1234";
const CONSENT: ApprovalOptions = { frontendApi: FRONTEND_API, timeoutMs: 1_000, userCode: undefined };
const DEVICE: ApprovalOptions = { ...CONSENT, userCode: USER_CODE };

/** A consent or device page: Allow is visible, and clicking it sends `submits` through the page's routes. */
function scenePage(scene: ApprovalScene): ScenePage {
  const routes: { matches: (url: URL) => boolean; handle: (route: ApprovalRoute) => Promise<void> }[] = [];
  let continued = 0;
  const passThrough: ApprovalRoute = {
    continue: async () => {
      continued += 1;
    },
  };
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
      if (!scene.headingAppears) throw new HeadingTimeout("locator.waitFor: Timeout exceeded");
    },
    click: async () => {},
    first: () => heading,
  };
  return {
    page: {
      getByRole: (role) => role === "button" ? button : heading,
      locator: () => ({ textContent: async () => scene.bodyText ?? "" }),
      route: async (matches, handle) => {
        routes.push({ matches, handle });
      },
      unroute: async (matches, handle) => {
        const at = routes.findIndex((route) => route.matches === matches && route.handle === handle);
        if (at >= 0) routes.splice(at, 1);
      },
    },
    continued: () => continued,
    routed: () => routes.length,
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

describe("approveOnPage", () => {
  it("lets the consent submit through once and resolves when access is granted", async () => {
    const scene = scenePage({ submits: CONSENT_SUBMIT_URL, headingAppears: true });
    expect(await approveOnPage(scene.page, CONSENT)).toBeNull();
    expect(scene.continued()).toBe(1);
    expect(scene.routed()).toBe(0);
  });

  it("names a consent submit that never crossed its route", async () => {
    const caught = await errorOf(approveOnPage(scenePage({ headingAppears: false }).page, CONSENT));
    if (!(caught instanceof Error)) throw new Error(`expected an Error, got ${String(caught)}`);
    expect(caught.message).toContain(`no consent submit reached ${FRONTEND_API}/v1/me/oauth/consent/`);
    expect(caught.cause).toBeInstanceOf(HeadingTimeout);
  });

  it("releases its route when the approval fails", async () => {
    const scene = scenePage({ submits: CONSENT_SUBMIT_URL, headingAppears: false });
    await errorOf(approveOnPage(scene.page, CONSENT));
    expect(scene.routed()).toBe(0);
  });

  it.each([
    ["on another host", "https://other-fapi.example.test/v1/me/oauth/consent/client_cli"],
    ["in a query string", `https://${FRONTEND_API}/v1/client?next=/v1/me/oauth/consent/client_cli`],
  ])("does not route a consent path %s", async (_where, submits) => {
    const scene = scenePage({ submits, headingAppears: false });
    expect(String(await errorOf(approveOnPage(scene.page, CONSENT)))).toContain("no consent submit reached");
    expect(scene.continued()).toBe(0);
  });

  it("rethrows the heading timeout itself once the submit was routed", async () => {
    const caught = await errorOf(approveOnPage(scenePage({ submits: CONSENT_SUBMIT_URL, headingAppears: false }).page, CONSENT));
    expect(caught).toBeInstanceOf(HeadingTimeout);
  });

  it("rethrows the heading timeout itself on the device page, which submits to agentsfleet", async () => {
    const caught = await errorOf(approveOnPage(scenePage({ headingAppears: false, bodyText: `Code ${USER_CODE}` }).page, DEVICE));
    expect(caught).toBeInstanceOf(HeadingTimeout);
  });

  it("refuses a device page that does not show the terminal's code", async () => {
    const caught = await errorOf(approveOnPage(scenePage({ headingAppears: true, bodyText: "Code ABCD-0000" }).page, DEVICE));
    expect(String(caught)).toContain("does not display the terminal user_code");
  });
});
