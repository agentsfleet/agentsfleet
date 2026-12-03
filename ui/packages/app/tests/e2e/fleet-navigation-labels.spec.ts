import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {FLEET_DETAIL, WORKSPACE} from "@/tests/helpers/fleet-fixtures";

const NAME = "Release watch for the weekly production deployment and mobile smoke tests";

test("Your Fleets reveals a long name while the status and delete action stay still", async ({page, chatProbe, isMobile}) => {
  await page.route(new RegExp(`/live/v1/workspaces/${WORKSPACE}/fleets(?:\\?|$)`), route => route.fulfill({json: {
    items: [{...FLEET_DETAIL, name: NAME, status: "archived"}, {...FLEET_DETAIL, id: "0199a801-1000-7000-8000-000000000008", name: "Build"}],
    total: null, next_cursor: null,
  }}));
  await page.goto(chatProbe + "?alignment=1");
  if (isMobile) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: isMobile ? "Expanded navigation" : "Primary"});
  const row = nav.getByRole("link", {name: `${NAME} Archived`, exact: true});
  const label = row.locator(".overflow-label");
  const short = nav.getByRole("link", {name: "Build", exact: true});
  const badge = row.getByText("Archived", {exact: true});
  const remove = nav.getByRole("button", {name: `Permanently delete fleet: ${NAME}`});
  const positions = () => Promise.all([badge.boundingBox(), remove.boundingBox()]);

  await expect(row).toHaveAttribute("href", `/w/${WORKSPACE}/fleets/${FLEET_DETAIL.id}`);
  await expect(label).toHaveText(NAME);
  await page.evaluate(() => document.fonts.ready);
  const overflow = await label.evaluate(node => node.scrollWidth - node.clientWidth);
  expect(overflow).toBeGreaterThan(0);
  const fixed = await positions();
  expect(fixed.every(Boolean)).toBe(true);

  if (!isMobile) {
    await page.emulateMedia({reducedMotion: "no-preference"});
    const text = label.locator("> span");
    await expect(text).toHaveCSS("mask-image", /linear-gradient/);
    expect(await short.locator(".overflow-label").evaluate(node => node.scrollWidth === node.clientWidth)).toBe(true);
    await row.hover();
    await expect(text).toHaveCSS("mask-image", "none");
    await expect.poll(() => offset(label)).toBeCloseTo(-overflow, 0);
    expect(await positions()).toEqual(fixed);
    await short.hover();
    await expect.poll(() => offset(label)).toBeCloseTo(0, 0);
    expect(await offset(short.locator(".overflow-label"))).toBeCloseTo(0, 0);
    await page.keyboard.press("Tab");
    await row.focus();
    await expect(text).toHaveCSS("mask-image", "none");
    await expect.poll(() => offset(label)).toBeCloseTo(-overflow, 0);
    expect(await positions()).toEqual(fixed);
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  await panToEndWithKeyboard(row, label, overflow);
  expect(await positions()).toEqual(fixed);
  await row.press("ArrowLeft");
  expect(await label.evaluate(node => node.scrollLeft)).toBeLessThan(overflow);
  await remove.click();
  await expect(page.getByRole("alertdialog", {name: "Permanently delete fleet?"})).toBeVisible();
});

async function panToEndWithKeyboard(row: Locator, label: Locator, overflow: number) {
  await expect(label.locator("> span")).toHaveCSS("transform", "none");
  await expect(label.locator("> span")).toHaveCSS("mask-image", "none");
  await expect(label).toHaveCSS("overflow-x", "auto");
  await row.focus();
  const width = await label.evaluate(node => node.clientWidth);
  for (let offset = 0; offset < overflow; offset += width) await row.press("ArrowRight");
  await expect.poll(() => label.evaluate(node => node.scrollLeft)).toBe(overflow);
}

function offset(label: Locator) {
  return label.evaluate(node => {
    const text = node.firstElementChild!;
    return text.getBoundingClientRect().left - node.getBoundingClientRect().left;
  });
}
