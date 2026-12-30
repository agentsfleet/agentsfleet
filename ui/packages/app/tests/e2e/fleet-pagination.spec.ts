import type { Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { expect } from "@playwright/test";
import { FLEET_DETAIL } from "@/tests/helpers/fleet-fixtures";

test("the fleet disclosure retains loaded pages when collapsed and reopened", async ({page, chatProbe}, info) => {
  const mobile = info.project.name === "mobile-chromium";
  await page.setViewportSize(mobile ? {width: 375, height: 844} : {width: 1480, height: 1000});
  const fleetReads = await servePages(page);
  await page.goto(`${chatProbe}?alignment=1`);
  if (mobile) {
    const open = page.getByRole("button", {name: "Open navigation", exact: true});
    await expect(open).toBeVisible();
    expect(fleetReads()).toBe(0);
    await open.click();
  }
  const nav = page.getByRole("navigation", {name: mobile ? "Expanded navigation" : "Primary"});
  const fleet = nav.getByRole("link", {name: "Pull request review", exact: true});
  await expect(fleet).toBeVisible();
  expect(fleetReads()).toBe(1);
  // A fleet's row is the fleet: no draft or setup link rides beside it.
  await expect(nav.getByRole("link", {name: /^Edit /})).toHaveCount(0);
  const more = nav.getByRole("button", {name: "Load more", exact: true});
  await expect(more).toBeEnabled();
  await more.click();
  await expect(fleet).toBeVisible();
  await expect(nav.getByRole("link", {name: "Support triage", exact: true})).toBeVisible();
  const disclosure = nav.locator("summary").filter({hasText: "Your Fleets"});
  await expect(disclosure.locator("svg")).toHaveCount(1);
  await expect(fleet.locator("svg")).toHaveCount(0);
  await expect(fleet.locator("span").first()).toHaveCSS("font-weight", mobile ? "600" : "650");
  const [disclosureEdge, fleetEdge, createEdge, fleetBox, rail] = await Promise.all([
    requireBox(disclosure.locator("span").first()), requireBox(fleet.locator("span").first()),
    requireBox(nav.getByRole("link", {name: "New fleet", exact: true}).locator("svg")), requireBox(fleet), requireBox(nav)]);
  expect(createEdge.x).toBe(disclosureEdge.x);
  expect(fleetEdge.x).toBe(disclosureEdge.x + (mobile ? 0 : 4));
  expect(fleetBox.x + fleetBox.width).toBeLessThan(rail.x + rail.width);
  await disclosure.focus();
  await page.keyboard.press("Enter");
  await expect(nav.getByRole("link", {name: "Support triage", exact: true})).toBeHidden();
  await page.keyboard.press("Enter");
  await expect(nav.getByRole("link", {name: "Support triage", exact: true})).toBeVisible();
  await expect(nav.getByRole("button", {name: "Load more"})).toHaveCount(0);
  for (const theme of ["light", "dark"]) {
    await page.evaluate(value => document.documentElement.dataset.theme = value, theme);
    await expect(disclosure).toHaveCSS("color", theme === "dark" ? "rgb(182, 190, 203)" : "rgb(82, 95, 112)");
    await page.screenshot({path: info.outputPath(`fleet-history-${theme}.png`), animations: "disabled"});
  }
  await page.screenshot({path: info.outputPath("fleet-disclosure.png"), scale: "css", animations: "disabled"});
});

async function requireBox(target: {boundingBox(): Promise<{x: number; width: number} | null>}) {
  const box = await target.boundingBox();
  if (!box) throw new Error("Expected visible rail bounds.");
  return box;
}

async function servePages(page: Page) {
  const first = {...FLEET_DETAIL, name: "Pull request review", status: "active"};
  const next = {...first, id: "0199a801-1000-7000-8000-000000000008", name: "Support triage"};
  let fleetReads = 0;
  await page.route(/\/live\/v1\/workspaces\/[^/]+\/fleets(\?|$)/u, route => {
    fleetReads++;
    const more = new URL(route.request().url()).searchParams.has("starting_after");
    return route.fulfill({json: {items: more ? [next] : [first], total: null, next_cursor: more ? null : "next-fleet"}});
  });
  return () => fleetReads;
}
