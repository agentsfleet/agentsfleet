import { expect, type Locator } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("Linkwarden sidebar icons, Summary spacing and accent colors match the approved restore view", async ({page, chatProbe, isMobile}) => {
  test.skip(isMobile, "Compare the expanded navigation beside the Summary.");
  const reference = await page.context().newPage();
  await page.clock.setFixedTime(new Date("2026-12-08T12:00:00Z"));
  await reference.setViewportSize({width: 1440, height: 1190});
  await reference.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href);
  const rail = reference.locator(".rail");
  const height = await rail.evaluate(node => node.clientHeight);
  await page.setViewportSize({width: 1440, height: height + 8});
  await page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=restore");
  const nav = page.getByRole("navigation", {name: "Primary"});
  const panel = page.getByRole("complementary", {name: "Summary"});
  await expect(panel.getByRole("button", {name: "Edit wake-up"})).toBeVisible();
  const plan = panel.getByRole("button", {name: "Waiting for CI 2 of 3 steps · Show plan", exact: true});
  await expect(plan).toContainText("2 of 3 steps");
  await plan.press("Enter");
  await expect(page.locator(".fleet-thread-log [data-run-plan][open] > summary").last()).toBeFocused();
  await Promise.all([page, reference].map(surface => surface.evaluate(() => document.fonts.ready)));
  for (const label of ["New fleet", "Search fleets and pages", "Collapse navigation"]) {
    const selector = `[aria-label="${label}"]`;
    expect(await railAppearance(nav.locator(selector)), label).toEqual(await railAppearance(rail.locator(selector)));
  }
  for (const theme of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(value => document.documentElement.dataset.theme = value, theme);
    const design = reference.locator("#fleet-summary");
    for (const label of ["Durable tasks", "Changes", "Subagents", "Background processes", "Wakes on", "Can access"]) {
      const region = (scope: Locator) => scope.getByRole("region", {name: label, exact: true});
      await expect.poll(() => sectionAppearance(region(panel)), {message: label}).toEqual(await sectionAppearance(region(design)));
    }
  }
  await reference.close();
});

test("the GitHub access disclosure keeps its label aligned across viewport widths", async ({page}) => {
  await page.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href);
  const row = page.locator("#restore-access");
  for (const width of [1440, 820, 420]) {
    await page.setViewportSize({width, height: 900});
    await expect(row).toBeVisible();
    await expect.poll(() => row.evaluate(element => {
      const icon = element.firstElementChild;
      const label = element.querySelector(".access-label");
      if (!icon || !label?.firstChild) throw new Error("Missing access row label");
      const range = document.createRange();
      range.selectNodeContents(label.firstChild);
      return {
        lines: range.getClientRects().length,
        inset: Math.round(label.getBoundingClientRect().left - icon.getBoundingClientRect().left),
      };
    })).toEqual({lines: 1, inset: 24});
  }
});

function railAppearance(row: Locator) {
  return row.evaluate(element => {
    const nav = element.closest("nav");
    const icon = element.querySelector("svg");
    const labelNode = element.querySelector("span") ?? element.lastChild;
    if (!nav || !icon || !labelNode) throw new Error("Missing rail row geometry nodes");
    const origin = nav.getBoundingClientRect();
    const box = element.getBoundingClientRect();
    const glyph = icon.getBoundingClientRect();
    const text = document.createRange();
    text.selectNodeContents(labelNode);
    return {top: box.top - origin.top, height: box.height, width: box.width, left: box.left,
      icon: [glyph.x, glyph.y - box.y, glyph.width, glyph.height, getComputedStyle(icon).color],
      paths: [...icon.querySelectorAll("path")].map(path => path.getAttribute("d")), label: element.getAttribute("aria-label") === "Collapse navigation" ? null : text.getBoundingClientRect().x};
  });
}

function sectionAppearance(section: Locator) {
  return section.evaluate(node => {
    const style = getComputedStyle(node);
    const title = node.querySelector("h2");
    const icon = node.querySelector("svg");
    const last = node.lastElementChild;
    if (!title || !icon || !last) throw new Error("Missing summary section nodes");
    const box = node.getBoundingClientRect();
    const glyph = icon.getBoundingClientRect();
    const task = node.querySelector(".task-title, button[title] .overflow-label");
    const count = title.querySelector("span");
    const type = (element: Element) => {
      const css = getComputedStyle(element);
      return [css.fontFamily.split(",")[0]?.replaceAll('"', "").replace("Manrope Variable", "Manrope"),
        css.fontSize, css.fontWeight, css.lineHeight, css.color, css.letterSpacing];
    };
    return {task: task && type(task),
      badge: count && [getComputedStyle(count).borderRadius, getComputedStyle(count).fontVariantNumeric, type(count)],
      inset: title.getBoundingClientRect().top - box.top, gap: box.bottom - last.getBoundingClientRect().bottom,
      divider: style.borderTopWidth === "0px" ? null : style.borderTopColor, heading: type(title),
      icon: [glyph.x - box.x, glyph.y - box.y, glyph.width, glyph.height, getComputedStyle(icon).color]};
  });
}
