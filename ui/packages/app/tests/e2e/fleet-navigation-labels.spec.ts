import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {FLEET_DETAIL, WORKSPACE} from "@/tests/helpers/fleet-fixtures";

const NAME = "Release watch for the weekly production deployment and mobile smoke tests";

test("Your Fleets reveals a long name while the status and delete action stay still", async ({page, chatProbe, isMobile}) => {
  await page.route(new RegExp(`/live/v1/workspaces/${WORKSPACE}/fleets(?:\\?|$)`), route => route.fulfill({json: {
    items: [{...FLEET_DETAIL, name: NAME, status: "archived"}, {...FLEET_DETAIL, id: "0199a801-1000-7000-8000-000000000008", name: "Build", status: "archived"}],
    total: null, next_cursor: null,
  }}));
  await page.goto(chatProbe + "?alignment=1");
  if (isMobile) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: isMobile ? "Expanded navigation" : "Primary"});
  const row = nav.getByRole("link", {name: new RegExp(NAME + " Archived · Last updated")});
  const label = row.locator(".overflow-label");
  const short = nav.getByRole("link", {name: /^Build Archived/});
  const badge = row.locator("time");
  const remove = nav.getByRole("button", {name: `Permanently delete fleet: ${NAME}`});
  const positions = () => Promise.all([badge.boundingBox(), remove.boundingBox()]);

  await expect(row).toHaveAttribute("href", `/w/${WORKSPACE}/fleets/${FLEET_DETAIL.id}`);
  await expect(label).toHaveText(NAME);
  await page.evaluate(() => document.fonts.ready);
  const overflow = await label.evaluate(node => (node.firstElementChild?.scrollWidth ?? 0) - node.clientWidth);
  expect(overflow).toBeGreaterThan(0);
  const fixed = await positions();
  expect(fixed.every(Boolean)).toBe(true);

  if (!isMobile) {
    await page.emulateMedia({reducedMotion: "no-preference"});
    const text = label.locator("> span");
    await expect(text).toHaveCSS("mask-image", "none");
    await expect(text).toHaveCSS("text-overflow", "ellipsis");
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

test("rail controls preserve their artwork, alignment and contrast at both widths", async ({page, chatProbe, isMobile}) => {
  await page.goto(chatProbe + "?alignment=1");
  const nav = page.getByRole("navigation", {name: "Primary", exact: true});
  const brand = nav.getByRole("link", {name: "agentsfleet home"}).locator("svg");
  await expect(brand).toHaveCSS("color", "rgb(184, 240, 206)");
  await expect(brand.locator("..")).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(brand.locator("..")).toHaveCSS("box-shadow", "none");
  const collapse = nav.getByRole("button", {name: "Collapse navigation", exact: true});
  if (isMobile) {
    await expect(collapse).toBeHidden();
    await expect(nav.getByRole("button", {name: "Open navigation", exact: true})).toBeVisible();
    return;
  }
  const icon = collapse.locator("svg");
  const shapes = (svg: Locator) => svg.locator("path").evaluateAll(paths => paths.map(path => path.getAttribute("d")));
  const paths = await shapes(icon);
  const center = async (svg: Locator, axis: "x" | "y") => svg.evaluate((element, direction) => {
    const box = element.getBoundingClientRect();
    return box[direction] + (direction === "x" ? box.width : box.height) / 2;
  }, axis);
  expect(await center(icon, "y")).toBe(await center(brand, "y"));
  await expect(icon).toHaveCSS("color", "rgb(182, 190, 203)");
  await collapse.press("Enter");
  const expand = nav.getByRole("button", {name: "Expand navigation", exact: true});
  const reversed = expand.locator("svg");
  await expect(expand).toBeFocused();
  await expect(reversed).toHaveCSS("scale", "-1 1");
  expect(await shapes(reversed)).toEqual(paths);
  await expect.poll(async () => (await center(reversed, "x")) - (await center(brand, "x"))).toBe(0);
  await expand.press("Enter");
  await expect(collapse).toBeFocused();
});

test("the menu opens above the avatar, respects reduced motion and scrolls in a short window", async ({page, chatProbe, isMobile}) => {
  await page.setViewportSize({width: isMobile ? 320 : 1120, height: 420});
  await page.goto(chatProbe + "?alignment=1&avatar=1");
  for (const reducedMotion of ["no-preference", "reduce"] as const) {
    await page.emulateMedia({reducedMotion});
    const trigger = page.getByTestId("workspace-switcher");
    await trigger.press("Enter");
    const menu = page.getByRole("menu");
    await expect(menu).toHaveAttribute("data-side", "top");
    await expect(menu).toHaveCSS("animation-name", reducedMotion === "reduce" ? "none" : "enter");
    await expect(menu).toHaveCSS("overflow-y", "auto");
    await expect(menu).toBeInViewport({ratio: 1});
    await expect(menu.getByRole("menuitem", {name: /^Switch workspace:/})).toBeFocused();
    await page.keyboard.press("End");
    const signOut = menu.getByRole("menuitem", {name: "Sign out"});
    await expect(signOut).toBeFocused();
    await expect(signOut).toBeInViewport();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await expect(trigger).toBeFocused();
  }
});
