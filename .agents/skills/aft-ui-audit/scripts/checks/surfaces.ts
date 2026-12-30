import type {Locator, Page} from "@playwright/test";
import type {Surface} from "./harness";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {capture} from "../evidence";
import {load} from "../reference";
import {check} from "./harness";

type OAuthKind = "device" | "callback";

const AI_APP_RESOURCE = "https://mcp-dev.example.test/mcp";
const OAUTH_SCOPES = ["openid", "profile", "email", "offline_access"];
const MIN_BUTTON_PX = 44;
const MIN_FOCUS_GAP_PX = 6;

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
    expected: "Apps & tools shortcut opens AI app setup dialog, copies setup prompt, fits Manual setup inside viewport with zero overflow, and closes on Escape.",
  }, async (page, r) => {
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.emulateMedia({colorScheme: theme, reducedMotion: options.motion ? "no-preference" : "reduce"});
    await page.route("**/api/ai-apps", (route) => route.fulfill({json: {resource: AI_APP_RESOURCE}}));
    await load(page, `${probe}?resourcePages=1&resource=apps`, theme);
    await page.getByRole("heading", {name: "Apps & tools", exact: true}).waitFor();
    const shortcut = page.getByRole("button", {name: "Connect your AI agent"});
    await shortcut.waitFor();
    const fits = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
    ok(fits, `AI app setup page overflows horizontally at ${width}px (${theme})`);
    ok(await shortcut.evaluate((el) => el.scrollWidth <= el.clientWidth), `AI app setup shortcut overflows at ${width}px (${theme})`);
    await shortcut.press("Enter");
    const panel = page.getByRole("dialog", {name: "AI app setup"});
    await panel.getByText("Copied. Paste into your AI app.").waitFor();
    await panel.getByRole("button", {name: "Manual setup"}).press("Enter");
    const dialogFits = await panel.evaluate((el) =>
      el.scrollWidth <= el.clientWidth && el.getBoundingClientRect().right <= window.innerWidth);
    ok(dialogFits, `AI app setup dialog overflows at ${width}px (${theme})`);
    r.actual = await capture(panel, options.output, r.key, "target");
    await page.keyboard.press("Escape");
    equal(await panel.count(), 0, "AI app setup dialog did not close on Escape");
    return `AI app setup (${theme} ${width}px): prompt copied, manual setup fits, Escape closes dialog`;
  });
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
  ok(!((await card.textContent()) ?? "").includes("127.0.0.1"), "Callback consent must not expose loopback IP");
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
  await toggle.press("Enter");
  const hide = requested.getByRole("button", {name: "Hide scopes"});
  equal(await hide.getAttribute("aria-expanded"), "true", `OAuth ${kind} scopes did not expand`);
  deepStrictEqual(await requested.locator("code:visible").allTextContents(), OAUTH_SCOPES);
  const hideBox = await hide.boundingBox();
  const firstScopeBox = await requested.locator("li").first().boundingBox();
  ok(hideBox && firstScopeBox, `OAuth ${kind} missing scope toggle or first scope bounds`);
  ok(
    firstScopeBox.y >= hideBox.y + hideBox.height + MIN_FOCUS_GAP_PX,
    `OAuth ${kind} Hide scopes focus ring overlaps first scope row`,
  );
}
