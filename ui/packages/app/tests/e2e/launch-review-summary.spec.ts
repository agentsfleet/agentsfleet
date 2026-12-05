import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {expectSummaryColumns} from "./fixtures/summary-columns";

test("the launch review Summary shows the recorded output, people, processes and attached sources", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const outputs = summary.getByRole("region", {name: "Output", exact: true});
  const workers = summary.getByRole("region", {name: "Agents & processes"});
  const sources = summary.getByRole("region", {name: "Sources", exact: true});
  await expect(outputs.getByRole("link", {name: "Launch preview"})).toHaveAttribute("href", "https://preview.example.test/launch");
  await expect(workers.locator("summary").filter({hasText:"UI reviewer"})).toContainText("Done");
  const server = workers.locator("summary").filter({hasText:"Preview server"});
  await expect(server).toContainText("Was running");
  for (const theme of ["dark","light"]) {
    await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect(summary).toHaveCSS("background-color", theme === "dark" ? "rgb(32, 35, 40)" : "rgb(240, 242, 245)");
    await summary.scrollIntoViewIfNeeded();
    const path=info.outputPath("launch-summary-" + theme + ".png");
    await summary.screenshot({path, animations:"disabled"});
    await info.attach("launch-summary-" + theme, {path,contentType:"image/png"});
  }
  await server.focus();
  await page.keyboard.press("Enter");
  await expect(workers.getByText(/Process running with session ID 12/)).toBeVisible();
  await page.keyboard.press("Space");
  await expect(workers.getByText(/Process running with session ID 12/)).toBeHidden();
  const attachments = sources.locator("summary").filter({hasText:"2 attached files"});
  await attachments.focus();
  await page.keyboard.press("Enter");
  await expect(sources.getByText("launch-brief.md")).toBeVisible();
  await expect(sources.getByText("mobile-reference.png")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
});

test("a current preview process has a running status and both repositories agree with the changes flap", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity&openSession=1");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const changes = summary.getByRole("region", {name: "Changes"});
  await expect(changes.getByRole("button").filter({hasText: "web"})).toContainText("+248");
  await expect(changes.getByRole("button").filter({hasText: "web"})).toContainText("−3");
  await expect(changes.getByRole("button").filter({hasText: "docs"})).toContainText("+23");
  await expect(summary.locator("summary").filter({hasText: "Preview server"})).toHaveText(/Preview serverRunning/);
  const flap = page.locator("[data-changes-strip]");
  await expect(flap).toContainText("6 files changed");
  await expect(flap).toContainText("+271");
  await expect(flap).toContainText("−3");
  for (const theme of ["dark","light"]) {
    await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect(summary).toHaveCSS("background-color", theme === "dark" ? "rgb(32, 35, 40)" : "rgb(240, 242, 245)");
    await summary.scrollIntoViewIfNeeded();
    await summary.screenshot({path:info.outputPath("open-session-summary-" + theme + ".png"), animations:"disabled"});
  }
});

test("Summary geometry and colors match human_app.html on desktop and mobile in both themes", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const section = summary.getByRole("heading", {name: "Agents & processes"});
  await expect(section).toBeVisible();
  const reference = await page.context().newPage();
  await reference.goto(new URL("../../../../../docs/human_app.html#activity", import.meta.url).href);
  const design = reference.locator("aside.summary");
  const labels = ["Changes", "Output", "Sources"];
  await expectSummaryColumns(summary, labels.map(label => summary.getByText(label, {exact: true})), [
    summary.getByRole("button", {name: /4 files changed/}),
    summary.getByRole("link", {name: "Launch preview"}),
    summary.locator("summary").filter({hasText: "2 attached files"}),
  ]);
  const designRows = ["4 files changed", "Launch preview", "2 attached files"].map(label => design.locator(".summary-row").filter({hasText: label}));
  await expectSummaryColumns(design, labels.map(label => design.getByText(label, {exact: true})), designRows);
  // The reference shows the current work; the fleet's own lists ("Wakes on", "Can access", "Remembers", "Network") follow it.
  await expect.poll(() => rowPositions(summary, ':scope > h2, [aria-label="Current work"] :is(h2,button,a,summary)'))
    .toEqual(await rowPositions(design, "h2,.summary-label,.summary-row"));
  for (const appearance of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(theme => { document.documentElement.dataset.theme = theme; }, appearance);
    const pairs = [[summary, design], [summary.locator("h2").first(), design.locator("h2").first()],
      [section, design.getByText("Agents & processes", {exact: true})]] as const;
    for (const [actual, expected] of pairs) {
      await expect.poll(() => geometry(actual)).toEqual(await geometry(expected));
    }
    await design.screenshot({path: info.outputPath(`reference-activity-${appearance}.png`), animations: "disabled", scale: "css"});
  }
  await reference.close();
});

test("repository Sources keeps each label on one line and opens with the keyboard", async ({page, chatProbe, isMobile}, info) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(`${chatProbe}?visual=1&state=completed`),
    reference.goto(new URL("../../../../../docs/human_app.html#conversation", import.meta.url).href),
  ]);
  const request = reference.getByRole("region", {name: "Needs your approval"});
  await request.locator("summary").click();
  await request.getByRole("button", {name: "Approve", exact: true}).click();
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  const design = reference.locator(".summary-section").filter({has: reference.getByText("Sources", {exact: true})});
  const row = sources.locator("summary");
  const designRow = design.locator("summary");
  const repository = "agentsfleet/platform-images";
  await expectRepositoryColumns(sources, reference.getByRole("complementary", {name: "Fleet summary"}), row, designRow);
  for (const region of [sources, design]) {
    await expect(region.locator("summary .overflow-label")).toHaveText(repository);
    await expect(region.getByText("Set up for write access.", {exact: true})).toBeHidden();
  }

  for (const theme of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(async palette => {
      document.documentElement.dataset.theme = palette;
      await document.fonts.ready;
    }, theme);
    const expected = await sourceDisclosureGeometry(designRow);
    expect(expected.gaps).toEqual([8, 8]);
    expect(expected.textHeight).toBe(20);
    expect(expected.whiteSpace).toBe("nowrap");
    await expect.poll(() => sourceDisclosureGeometry(row)).toEqual(expected);
    if (!isMobile) expect((await row.boundingBox())?.height).toBe((await designRow.boundingBox())?.height);
    await sources.screenshot({path: info.outputPath(`app-sources-${theme}.png`), scale: "css", animations: "disabled"});
    await design.screenshot({path: info.outputPath(`reference-sources-${theme}.png`), scale: "css", animations: "disabled"});
  }

  if (!isMobile) {
    await page.setViewportSize({width: 768, height: 900});
    await expectCompactSourceLabel(row);
    await sources.screenshot({path: info.outputPath("app-sources-narrow.png"), scale: "css", animations: "disabled"});
  }

  for (const region of [sources, design]) await expectSourceKeyboardDisclosure(region, repository);
  await reference.close();
});

async function expectSourceKeyboardDisclosure(region: Locator, repository: string) {
  const disclosure = region.locator("summary");
  const link = region.getByRole("link", {name: `Open ${repository} on GitHub`, exact: true});
  await expect(link).toBeHidden();
  await disclosure.focus();
  await region.page().keyboard.press("Enter");
  await expect(disclosure).toBeFocused();
  await expect(link).toBeVisible();
  await expect(link).toHaveAttribute("href", `https://github.com/${repository}`);
  await expect(region.getByText("Set up for write access.", {exact: true})).toBeVisible();
  await region.page().keyboard.press("Space");
  await expect(link).toBeHidden();
}

async function expectCompactSourceLabel(row: Locator) {
  const viewport = row.locator(".overflow-label");
  const title = viewport.locator("> span");
  await expect(viewport).toHaveCSS("overflow-x", "clip");
  await expect(title).toHaveCSS("white-space", "nowrap");
  expect(await title.evaluate(el => el.getBoundingClientRect().width > el.parentElement!.clientWidth)).toBe(true);
  await row.hover();
  await expect.poll(() => title.evaluate(el =>
    Math.round(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right)
  )).toBe(0);
}

function sourceDisclosureGeometry(row: Locator) {
  return row.evaluate(node => {
    const [icon, label, caret] = node.children;
    const title = label?.firstElementChild;
    if (!icon || !label || !caret || !title) throw new Error("Missing repository icon, name or disclosure indicator");
    const start = icon.getBoundingClientRect(), text = label.getBoundingClientRect(), end = caret.getBoundingClientRect();
    const style = getComputedStyle(label);
    return {
      gaps: [text.left - start.right, end.left - text.right],
      icons: [start.width, end.width],
      textHeight: text.height,
      whiteSpace: getComputedStyle(title).whiteSpace,
      typography: [style.fontSize, style.lineHeight, style.fontWeight, style.color],
    };
  });
}

function geometry(element: Locator) {
  return element.evaluate(node => {
    const css = getComputedStyle(node);
    return {font: css.fontSize, lineHeight: css.lineHeight, weight: css.fontWeight, ink: css.color, background: css.backgroundColor,
      radius: css.borderTopLeftRadius, padding: css.paddingLeft, width: Math.round(node.getBoundingClientRect().width)};
  });
}


async function expectRepositoryColumns(sources: Locator, prototype: Locator, row: Locator, designRow: Locator) {
  const app = sources.locator("xpath=ancestor::aside");
  const headings = (panel: Locator) => ["Output", "Sources"].map(label => panel.getByText(label, {exact: true}));
  await expectSummaryColumns(app, headings(app), [app.getByRole("link", {name: /Pull request #58/}), row]);
  await expectSummaryColumns(prototype, headings(prototype), [
    prototype.locator(".summary-row").filter({hasText: "Pull request #58"}), designRow,
  ]);
}

function rowPositions(panel: Locator, selectors: string) {
  return panel.evaluate((node, query) => {
    const top = node.getBoundingClientRect().top;
    return Array.from(node.querySelectorAll(query)).filter(child => child.getClientRects().length > 0).map(child => {
      const box = child.getBoundingClientRect();
      return [Math.round(box.y - top), Math.round(box.height)];
    });
  }, selectors);
}

test("long repository names reveal their ending without moving icons or counts", async ({page, chatProbe, isMobile}, info) => {
  const repository = "agentsfleet/platform-images-with-a-long-workspace-repository-name";
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(chatProbe + "?visual=1&state=activity&repositoryLabel=" + encodeURIComponent(repository));
  const row = page.getByRole("button", {name: new RegExp(repository)});
  const viewport = row.locator(".overflow-label");
  const label = viewport.locator("span");
  const bounds = () => row.evaluate(node => ({
    icon: node.querySelector("svg")!.getBoundingClientRect().x,
    counts: node.querySelector(".tabular-nums")!.getBoundingClientRect().x,
    caret: node.lastElementChild!.getBoundingClientRect().x,
  }));
  const pinned = await bounds();
  if (!isMobile) {
    const visualOffset = () => label.evaluate(el => Math.round(el.getBoundingClientRect().left - el.parentElement!.getBoundingClientRect().left));
    const overflow = await label.evaluate(el => Math.round(el.getBoundingClientRect().width - el.parentElement!.getBoundingClientRect().width));
    expect(overflow).toBeGreaterThan(40);
    await row.hover();
    await expect.poll(visualOffset).toBe(-overflow);
    await page.screenshot({path:info.outputPath("repository-name-revealed.png"),animations:"allow"});
    await page.mouse.move(0,0);
    await expect.poll(visualOffset).toBe(0);
    await page.keyboard.press("Tab");
    await row.focus();
    await expect.poll(visualOffset).toBe(-overflow);
    expect(await bounds()).toEqual(pinned);
  }
  await page.emulateMedia({reducedMotion:"reduce"});
  await expect(label).toHaveCSS("white-space", "nowrap");
  await expect(label).toHaveCSS("transform", "none");
  await expect(viewport).toHaveCSS("overflow-x", "auto");
  const end = await viewport.evaluate(el => el.scrollWidth - el.clientWidth);
  expect(end).toBeGreaterThan(0);
  await row.focus();
  const step = await viewport.evaluate(el => el.clientWidth);
  for (let offset = 0; offset < end; offset += step) await page.keyboard.press("ArrowRight");
  await expect.poll(() => viewport.evaluate(el => el.scrollLeft)).toBe(end);
  expect(await bounds()).toEqual(pinned);
  await page.keyboard.press("ArrowLeft");
  expect(await viewport.evaluate(el => el.scrollLeft)).toBeLessThan(end);
  await page.keyboard.press("Enter");
  await expect(row).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByText("src/components/LaunchPage.tsx", {exact: true})).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
