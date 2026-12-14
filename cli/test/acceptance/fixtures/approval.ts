/**
 * The approval step of the CLI-auth handshake: on `/oauth/consent` (the
 * automatic login's PKCE loopback) or `/oauth/device?user_code=...` (RFC 8628
 * device verification), click the button named /Allow/i and wait for the
 * heading that names the grant.
 */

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
  unroute(url: (url: URL) => boolean, handler: (route: ApprovalRoute) => Promise<void>): Promise<unknown>;
}

/** What the approval needs from the handoff. */
export interface ApprovalOptions {
  /** The Frontend API host `clerkSetup` recorded for this run's Clerk instance. */
  readonly frontendApi: string;
  readonly timeoutMs: number;
  /** The device flow's code, which its page must show; absent on the consent page. */
  readonly userCode: string | undefined;
}

const APPROVE_BUTTON_NAME = /Allow/i;
const GRANTED_HEADING = /Authorization granted|Signed in/i;
/** The Frontend API path of the consent page's submit, which Clerk answers with a redirect to the CLI's loopback. */
const CONSENT_SUBMIT_PATH = "/v1/me/oauth/consent/";

/** Clicks Allow on the consent or device page and waits for the granted heading. */
export async function approveOnPage(page: ApprovalPage, opts: ApprovalOptions): Promise<null> {
  const { frontendApi, timeoutMs, userCode } = opts;
  const approve = page.getByRole("button", { name: APPROVE_BUTTON_NAME });
  await approve.waitFor({ state: "visible", timeout: timeoutMs });
  if (userCode !== undefined) {
    const bodyText = (await page.locator("body").textContent()) ?? "";
    if (!bodyText.includes(userCode)) {
      throw new Error("The browser device verification page does not display the terminal user_code");
    }
  }
  // The testing token's context route replays each Frontend API request from Node
  // and follows redirects, so the consent submit would reach the CLI's loopback from
  // Node, once per retry; this page route lets the browser send it once itself.
  let consentSubmitted = false;
  const consentSubmit = (url: URL): boolean => url.host === frontendApi && url.pathname.startsWith(CONSENT_SUBMIT_PATH);
  const letThrough = (route: ApprovalRoute): Promise<void> => {
    consentSubmitted = true;
    return route.continue();
  };
  await page.route(consentSubmit, letThrough);
  try {
    await approve.click();
    const completed = page.getByRole("heading", { name: GRANTED_HEADING });
    await completed.first().waitFor({ state: "visible", timeout: timeoutMs }).catch((error: unknown) => {
      // The device page submits to agentsfleet, so only the PKCE consent must cross the route.
      if (userCode === undefined && !consentSubmitted) {
        throw new Error(`no consent submit reached ${frontendApi}${CONSENT_SUBMIT_PATH}; Clerk's consent path may have moved`, { cause: error });
      }
      throw error;
    });
  } finally {
    await page.unroute(consentSubmit, letThrough);
  }
  return null;
}
