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
  for (const surface of [page, reference]) {
    await surface.getByText("Environment", {exact: true}).click();
    await surface.getByText("Run activity", {exact: true}).click();
  }
  const schedule = panel.getByRole("region", {name: "Wakes on"}).locator("summary");
  await schedule.press("Enter");
  await expect(panel.getByRole("button", {name: "Edit wake-up"})).toBeVisible();
  await schedule.press("Enter");
  const plan = panel.getByRole("button", {name: "Waiting for CI 2 of 3 steps · Show plan", exact: true});
  await expect(plan).toContainText("2 of 3 steps");
  await expect(plan.locator('[data-plan-step="completed"]')).toHaveCount(2);
  await expect(plan.locator("[data-plan-step]")).toHaveCount(3);
  const labels = plan.locator(":scope > span").first().locator(":scope > span");
  const [step, count] = await Promise.all([labels.nth(0).boundingBox(), labels.nth(1).boundingBox()]);
  if (!step || !count) throw new Error("Missing progress labels");
  expect(step.y).toEqual(count.y);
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
    for (const label of ["Durable tasks", "Results", "Subagents", "Background processes", "Wakes on", "Can access"]) {
      const region = (scope: Locator) => scope.getByRole("region", {name: label, exact: true});
      await expect.poll(() => sectionAppearance(region(panel)), {message: label}).toEqual(await sectionAppearance(region(design)));
    }
  }
  await reference.close();
});

test("the GitHub access disclosure keeps its label aligned across viewport widths", async ({page}) => {
  await page.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href);
  await page.getByText("Environment", {exact: true}).click();
  const row = page.locator("#restore-access");
  for (const width of [1440, 820, 420, 320]) {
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
    const review = row.getByRole("button", {name: "Review access restore request"});
    await row.scrollIntoViewIfNeeded();
    const beforeRow = await row.boundingBox();
    const before = await review.boundingBox();
    await row.locator("summary").press("Enter");
    await expect(row.getByText("Primary destination api.github.com")).toHaveCSS("font-size", "12px");
    const afterRow = await row.boundingBox();
    const after = await review.boundingBox();
    if (!before || !after || !beforeRow || !afterRow) throw new Error("Missing Review button");
    expect(Math.abs((before.y - beforeRow.y) - (after.y - afterRow.y))).toBeLessThan(1);
    await row.locator("summary").press("Enter");
  }
});

test("empty Summary rows and section headings use the approved type and spacing in both themes", async ({page, chatProbe, isMobile}) => {
  const reference = await page.context().newPage();
  const viewport = {width: isMobile ? 390 : 1440, height: 900};
  await Promise.all([page, reference].map(surface => surface.setViewportSize(viewport)));
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=wake-up"),
    reference.goto(new URL("../../../../../docs/human_app.html#scheduled", import.meta.url).href),
  ]);
  const live = page.getByRole("complementary", {name: "Summary", exact: true});
  const approved = reference.getByRole("complementary", {name: "Fleet summary", exact: true});
  for (const panel of [live, approved]) await panel.getByText("Environment", {exact: true}).click();
  for (const theme of ["dark", "light"]) {
    await Promise.all([page, reference].map(surface => surface.evaluate(async value => {
      document.documentElement.dataset.theme = value;
      await document.fonts.ready;
    }, theme)));
    for (const name of ["Remembers"]) {
      const region = (panel: Locator) => panel.getByRole("region", {name, exact: true});
      expect(await emptyValueAppearance(region(live)), `${theme} ${name}`).toEqual(await emptyValueAppearance(region(approved)));
    }
  }
  await reference.close();
});

function emptyValueAppearance(section: Locator) {
  return section.evaluate(node => {
    const heading = node.querySelector("h2");
    const value = node.querySelector("p");
    if (!heading || !value) throw new Error("Missing Summary heading or empty value");
    const type = (element: Element) => {
      const css = getComputedStyle(element);
      return [css.fontFamily.split(",")[0]?.replaceAll('"', "").replace("Manrope Variable", "Manrope"),
        css.fontSize, css.fontWeight, css.lineHeight, css.color];
    };
    return {heading: type(heading), value: type(value),
      gap: value.getBoundingClientRect().top - heading.getBoundingClientRect().bottom};
  });
}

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
    const task = node.querySelector(".task-label, button[title] .overflow-label");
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
