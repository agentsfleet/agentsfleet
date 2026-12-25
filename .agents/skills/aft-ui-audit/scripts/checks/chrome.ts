import type {Page} from "@playwright/test";
import {equal, ok} from "node:assert/strict";
import {capture} from "../evidence";
import {DOCUMENT, ink, load, mount} from "../reference";
import {check, onPage, type Surface} from "./harness";

const PLATFORMS = [
  {platform: "MacIntel", keycap: "⌘K", shortcut: "Meta+k"},
  {platform: "Linux x86_64", keycap: "Ctrl K", shortcut: "Control+k"},
];
const pretend = (page: Page, platform: string) =>
  page.addInitScript((value) => Object.defineProperty(navigator, "platform", {value, configurable: true}), platform);

/** The Usage entry on a phone: in the account menu, with nothing wider than the screen. */
export function mobileChrome(surface: Surface, width: number) {
  const {options: {output, reference}, theme, probe} = surface;
  return check(surface, {
    home: "linkwarden-restore",
    id: "chrome-shortcuts-usage",
    width,
    title: `Mobile chrome (${width}px): Usage menu, narrow wrapping, zero overflow`,
    expected: "Desktop ring hidden; Usage available in account menu; zero horizontal overflow.",
  }, async (page, r) => {
    await mount(page, reference);
    await load(page, DOCUMENT + "#chat-outcomes", theme);
    equal(await page.locator(".rail .credit-link").isVisible(), false, "Desktop usage ring must stay hidden on mobile");
    await page.locator("#account-toggle").click();
    ok(await page.locator("#account-menu button[data-view='usage']").isVisible(), "Mobile account menu must expose Usage");
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
    equal(overflow, false, `Mobile viewport ${width}px has horizontal overflow`);
    r.reference = await capture(page.locator("#account-menu"), output, r.key, "reference");
    if (probe) r.actual = await onPage(surface, width, async (app) => {
      await load(app, probe + "?alignment=1", theme);
      const rail = app.getByRole("navigation", {name: "Primary"});
      equal(await rail.getByRole("link", {name: "Usage · Credits $5.00"}).isVisible(), false, "React desktop ring must stay hidden on mobile");
      await rail.getByTestId("workspace-switcher").click();
      equal(await app.getByRole("menuitem", {name: /^Usage/}).getAttribute("href"), "/settings/billing");
      return capture(app.getByRole("menu").first(), output, r.key, "target");
    });
    return `Mobile ${width}px Usage menu visible, desktop ring hidden, 0 overflow`;
  });
}

/** The search shortcut on each platform, and the usage ring with and without credits. */
export function desktopChrome(surface: Surface) {
  const {options: {output, reference}, theme, probe, colors} = surface;
  return check(surface, {
    home: "linkwarden-restore",
    id: "chrome-shortcuts-usage",
    title: "Desktop chrome: ⌘K / Ctrl K keycap, 32px usage ring (1.5px stroke, 7px diamond), exhausted credits",
    expected: "⌘K on macOS and Ctrl K elsewhere; 32px usage ring matching avatar with 1.5px stroke & 7px diamond; red exhausted-credit state.",
  }, async (page, r) => {
    for (const {platform, keycap} of PLATFORMS) await onPage(surface, 1440, async (other) => {
      await pretend(other, platform);
      await mount(other, reference);
      await load(other, DOCUMENT + "#linkwarden-restore", theme);
      equal((await other.locator("#find-fleet kbd").textContent())?.trim(), keycap, `Reference keycap mismatch for ${platform}`);
    });
    await mount(page, reference);
    await usageRing(page, theme);
    await load(page, DOCUMENT + "?credits=exhausted#linkwarden-restore", theme);
    await openRail(page);
    const exhausted = page.locator(".credit-link");
    equal(await exhausted.getAttribute("data-exhausted"), "true");
    equal(await ink(exhausted), colors.failure, "Exhausted credits must be red");
    r.reference = await capture(exhausted, output, r.key, "reference");
    if (probe) {
      await appShortcuts(surface, probe);
      r.actual = await onPage(surface, 1440, async (app) => {
        await load(app, probe + "?alignment=1&exhausted=1", theme);
        const ring = app.getByRole("link", {name: /Usage.*Credit balance exhausted/});
        equal(await ink(ring), colors.failure, "React exhausted credits must be red");
        return capture(ring, output, r.key, "target");
      });
    }
    return "⌘K/Ctrl K, 32px ring (1.5px stroke, 7px diamond), exhausted red verified" +
      (probe ? " + React ⌘K/Ctrl K, 32px ring, exhausted warning verified" : "");
  });
}

async function openRail(page: Page) {
  const toggle = page.locator("#expand-nav");
  if ((await toggle.getAttribute("aria-expanded")) === "false") await toggle.click();
}

async function usageRing(page: Page, theme: string) {
  await load(page, DOCUMENT + "#linkwarden-restore", theme);
  await openRail(page);
  const ring = page.locator(".credit-link svg");
  const [avatar, box] = [await page.locator("#account-toggle .avatar").boundingBox(), await ring.boundingBox()];
  ok(avatar && box, "Missing avatar or usage ring");
  equal(Math.round(box.width), 32, "Desktop usage ring width must be 32px");
  equal(Math.round(box.height), 32, "Desktop usage ring height must be 32px");
  equal(Math.round(box.width), Math.round(avatar.width), "Usage ring must match avatar size");
  equal(await ring.locator("circle").getAttribute("stroke-width"), "1.5");
  equal(await ring.locator("rect").getAttribute("width"), "7");
  equal(await ring.locator("rect").getAttribute("height"), "7");
}

async function appShortcuts(surface: Surface, probe: string) {
  for (const {platform, keycap, shortcut} of PLATFORMS) await onPage(surface, 1440, async (app) => {
    await pretend(app, platform);
    await load(app, probe + "?alignment=1", surface.theme);
    const search = app.getByRole("button", {name: "Search fleets and pages"});
    equal((await search.locator("kbd").textContent())?.trim(), keycap, `React keycap mismatch for ${platform}`);
    await app.keyboard.press(shortcut);
    await app.getByRole("dialog").waitFor({state: "visible"});
    await app.keyboard.press("Escape");
  });
}
