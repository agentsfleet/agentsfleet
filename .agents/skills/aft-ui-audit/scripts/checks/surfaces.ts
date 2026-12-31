import type {Locator} from "@playwright/test";
import type {Surface} from "./harness";
import {expect} from "@playwright/test";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {capture} from "../evidence";
import {load} from "../reference";
import {check} from "./harness";

type OAuthKind = "device" | "callback";

const AI_APP_RESOURCE = "https://mcp-dev.example.test/mcp";
const AI_APP_PROMPT_LINE = `Use only this deployment’s MCP server: ${AI_APP_RESOURCE}`;
const OAUTH_SCOPES = ["openid", "profile", "email", "offline_access"];
const MIN_BUTTON_PX = 44;
const MIN_FOCUS_GAP_PX = 6;
const LOOPBACK_HOSTS = ["127.0.0.1", "localhost", "[::1]"];

/** AI app setup and OAuth consent checks across the requested theme and width. */
export async function setupAndConsent(surface: Surface, probe: string, width: number) {
  await aiAppSetup(surface, probe, width);
  await oauthConsent(surface, probe, width, "device");
  await oauthConsent(surface, probe, width, "callback");
}

function aiAppSetup(surface: Surface, probe: string, width: number) {
  const {options, theme} = surface;
  return check(surface, {
    home: "chat-outcomes",
    id: "ai-app-setup",
    width,
    title: `AI app setup (${width}px): copy prompt, manual setup, keyboard Escape, zero overflow`,
    expected: "Apps & tools shortcut opens AI app setup dialog, copies setup prompt, fits Manual setup inside viewport with zero overflow, closes on Escape, and returns focus.",
  }, async (page, r) => {
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.emulateMedia({colorScheme: theme, reducedMotion: options.motion ? "no-preference" : "reduce"});
    await page.route("**/api/ai-apps", (route) => route.fulfill({json: {resource: AI_APP_RESOURCE}}));
    await load(page, `${probe}?resourcePages=1&resource=apps`, theme);
    await page.getByRole("heading", {name: "Apps & tools", exact: true}).waitFor();
    const shortcut = page.getByRole("button", {name: "Connect your AI agent"});
    await shortcut.waitFor();
    ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), `AI app setup page overflows at ${width}px (${theme})`);
    ok(await shortcut.evaluate((el) => el.scrollWidth <= el.clientWidth), `AI app setup shortcut overflows at ${width}px (${theme})`);
    await shortcut.press("Enter");
    const panel = page.getByRole("dialog", {name: "AI app setup"});
    await panel.getByText("Copied. Paste into your AI app.").waitFor();
    await page.waitForFunction(async (expected) => (await navigator.clipboard.readText()).includes(expected), AI_APP_PROMPT_LINE);
    await verifyManualSetup(panel, width, theme);
    r.actual = await capture(panel, options.output, r.key, "target");
    await page.keyboard.press("Escape");
    await panel.waitFor({state: "detached"});
    await expect(shortcut).toBeFocused();
    return `AI app setup (${theme} ${width}px): prompt copied, manual setup fits, Escape closes dialog and restores focus`;
  });
}

async function verifyManualSetup(panel: Locator, width: number, theme: string) {
  await panel.getByRole("button", {name: "Manual setup"}).press("Enter");
  await panel.getByRole("button", {name: "Other app", exact: true}).waitFor();
  await panel.locator("code").waitFor();
  const fits = await panel.evaluate((el) => {
    const rect = el.getBoundingClientRect();
    return el.scrollWidth <= el.clientWidth &&
      rect.left >= 0 &&
      rect.right <= window.innerWidth &&
      document.documentElement.scrollWidth <= window.innerWidth;
  });
  ok(fits, `AI app setup dialog overflows at ${width}px (${theme})`);
}

function oauthConsent(surface: Surface, probe: string, width: number, kind: OAuthKind) {
  const {options, theme} = surface;
  return check(surface, {
    home: "chat-outcomes",
    id: `oauth-consent-${kind}`,
    width,
    title: `OAuth ${kind} consent (${width}px): viewport fit, scope disclosure, focus spacing, touch targets`,
    expected: `OAuth ${kind} approval card fits strictly inside ${width}px, buttons are at least ${MIN_BUTTON_PX}px tall, scopes stay collapsed until toggled, and focus clears the first scope row by at least ${MIN_FOCUS_GAP_PX}px.`,
  }, async (page, r) => {
    await page.emulateMedia({colorScheme: theme, reducedMotion: options.motion ? "no-preference" : "reduce"});
    await load(page, `${probe}?oauth=${kind}`, theme);
    await page.getByRole("heading", {name: "Authorize agentsfleet CLI"}).waitFor();
    const card = page.getByRole("article");
    const box = await card.boundingBox();
    ok(box && box.x > 0 && box.x + box.width < width, `OAuth ${kind} card exceeds viewport ${width}px`);
    equal(await page.evaluate(() => document.documentElement.scrollWidth), width, `OAuth ${kind} document scrollWidth mismatch`);
    await verifyDeviceOrCallback(card, kind);
    await verifyDecisionButtons(card, kind);
    await verifyScopesDisclosure(card, kind);
    r.actual = await capture(card, options.output, r.key, "target");
    return `OAuth ${kind} (${theme} ${width}px): card fits (${Math.round(box.x)}..${Math.round(box.x + box.width)}/${width}), scopes disclosed, >=${MIN_BUTTON_PX}px targets, >=${MIN_FOCUS_GAP_PX}px focus gap`;
  });
}

async function verifyDeviceOrCallback(card: Locator, kind: OAuthKind) {
  if (kind === "device") {
    const code = card.getByText("ABCD-EFGH", {exact: true});
    const fit = await code.evaluate((el) => ({
      wrap: getComputedStyle(el).whiteSpace,
      fits: el.scrollWidth <= el.clientWidth,
    }));
    equal(fit.wrap, "nowrap", "Device code must stay on one line");
    ok(fit.fits, "Device code overflows horizontally");
    return;
  }
  await card.getByText("Access goes to a program on this computer.").waitFor();
  const copy = (await card.textContent()) ?? "";
  for (const host of LOOPBACK_HOSTS) {
    ok(!copy.includes(host), `Callback consent must not expose loopback host ${host}`);
  }
}

async function verifyDecisionButtons(card: Locator, kind: OAuthKind) {
  for (const label of ["Deny", "Allow"] as const) {
    const height = await card.getByRole("button", {name: label}).evaluate((el) => el.getBoundingClientRect().height);
    ok(height >= MIN_BUTTON_PX, `OAuth ${kind} ${label} button height ${height}px is below ${MIN_BUTTON_PX}px`);
  }
}

async function verifyScopesDisclosure(card: Locator, kind: OAuthKind) {
  const requested = card.getByRole("region", {name: "Requested access"});
  const toggle = requested.getByRole("button", {name: "Show scopes"});
  equal(await toggle.getAttribute("aria-expanded"), "false", `OAuth ${kind} scopes must start collapsed`);
  equal(await requested.locator("code:visible").count(), 0, `OAuth ${kind} scopes leaked while collapsed`);
  await toggle.press("Enter");
  const hide = requested.getByRole("button", {name: "Hide scopes"});
  equal(await hide.getAttribute("aria-expanded"), "true", `OAuth ${kind} scopes did not expand`);
  await expect(hide).toBeFocused();
  await requested.locator("code:visible").first().waitFor();
  deepStrictEqual(await requested.locator("code:visible").allTextContents(), OAUTH_SCOPES);
  const hideBox = await hide.boundingBox();
  const firstScopeBox = await requested.locator("li").first().boundingBox();
  ok(hideBox && firstScopeBox, `OAuth ${kind} missing scope toggle or first scope bounds`);
  ok(
    firstScopeBox.y >= hideBox.y + hideBox.height + MIN_FOCUS_GAP_PX,
    `OAuth ${kind} Hide scopes focus ring overlaps first scope row`,
  );
}
