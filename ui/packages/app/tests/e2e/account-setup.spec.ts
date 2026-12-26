import {expect, type Locator, type Page} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {WORKSPACE, pageOf} from "../helpers/fleet-fixtures";
import {OWN_ACCOUNT} from "../helpers/workspace-fixtures";

const CLOCK = new Date("2026-12-25T00:00:00Z");

// Integer device pixels keep both captures on the same physical grid.
test.use({deviceScaleFactor: 2});

async function reviewCard(page: Page, setup: Locator) {
  await page.goto(new URL("../../../../../docs/human_app.html#workspace-setup", import.meta.url).href);
  // The review has keyboard focus and walkthrough controls. Neither belongs in the app.
  await setup.locator(".workspace-opening-actions").evaluate(node => node.remove());
  await setup.getByRole("heading").blur();
  // Isolate the card on the review canvas, outside the walkthrough and gallery.
  await page.locator(".workspace-opening").evaluate(node => {
    document.body.replaceChildren(node);
    node.style.background = "var(--canvas)";
  });
  return setup.screenshot();
}

async function expectCentered(page: Page, setup: Locator) {
  const box = await setup.boundingBox();
  const viewport = page.viewportSize();
  if (!box || !viewport) throw new Error("Missing setup or viewport bounds");
  expect(Math.abs(box.x + box.width / 2 - viewport.width / 2)).toBeLessThan(1);
  expect(Math.abs(box.y + box.height / 2 - viewport.height / 2)).toBeLessThan(1);
}

test("first-time setup matches the preview and opens Fleet when the workspace is ready", async ({page, chatProbe, isMobile}) => {
  await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1440, height: 920});
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1000));
  const setup = page.getByRole("region", {name: "Setting up your workspace"});
  const design = await reviewCard(page, setup);
  const workspace = {id: WORKSPACE, name: "First workspace", created_at: CLOCK.toISOString(), ...OWN_ACCOUNT};
  let reads = 0;
  let available = false;
  await page.route("**/v1/tenants/me/workspaces*", route => {
    reads++;
    return route.fulfill({json: {...pageOf(available ? [workspace] : []), tenant_id: OWN_ACCOUNT.account.tenant_id}});
  });
  await page.goto(chatProbe + "/?entrySetup&newFleet=1");
  await expect(setup).toBeInViewport({ratio: 1});
  await expect(setup.getByRole("button")).toHaveCount(0);
  await expect(setup.getByRole("status")).toHaveText("Creating your account");
  const mascot = setup.locator(".setup-guffy");
  await expect(mascot).toHaveCSS("animation-name", "none");
  await page.evaluate(() => document.fonts.ready);
  const actual = await setup.screenshot();
  if (!actual.equals(design)) {
    await test.info().attach("setup", {body: actual, contentType: "image/png"});
    await test.info().attach("review", {body: design, contentType: "image/png"});
  }
  expect(actual.equals(design)).toBe(true);
  await expectCentered(page, setup);
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect(mascot).toHaveCSS("animation-name", "workspace-guffy-arrive");
  await expect(setup.locator(".setup-star").first()).toHaveCSS("animation-name", "workspace-star-arrive");
  await page.setViewportSize({width: 667, height: 320});
  await expect(mascot).toBeInViewport({ratio: 1});
  await expect(setup).toBeInViewport({ratio: 1});
  await page.clock.fastForward(3000);
  await expect.poll(() => reads).toBe(2);
  await expect(setup).toBeVisible();
  available = true;
  await page.clock.fastForward(2000);
  const draft = page.getByRole("form", {name: "New fleet composer"}).getByRole("textbox");
  await expect(draft).toBeEditable();
  await expect(setup).toHaveCount(0);
  await page.clock.fastForward(10000);
  expect(reads).toBe(3);
});
