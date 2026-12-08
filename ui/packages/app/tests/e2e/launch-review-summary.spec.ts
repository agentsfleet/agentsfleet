import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {expectSummaryColumns} from "./fixtures/summary-columns";

test("the launch review Summary shows the recorded output, people, processes and attached sources", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const outputs = summary.getByRole("region", {name: "Output", exact: true});
  const subagents = summary.getByRole("region", {name: "Subagents", exact: true});
  const processes = summary.getByRole("region", {name: "Background processes", exact: true});
  const sources = summary.getByRole("region", {name: "Sources", exact: true});
  await expect(outputs.getByRole("link", {name: "Launch preview"})).toHaveAttribute("href", "https://preview.example.test/launch");
  await expect(subagents.locator("summary")).toHaveText(["UI reviewerDone"]);
  const server = processes.locator("summary").filter({hasText:"Preview server"});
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
  await expect(processes.getByText(/Process running with session ID 12/)).toBeVisible();
  await page.keyboard.press("Space");
  await expect(processes.getByText(/Process running with session ID 12/)).toBeHidden();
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
  await expect(changes.locator("p").filter({hasText: "web"})).toContainText("+248");
  await expect(changes.locator("p").filter({hasText: "web"})).toContainText("−3");
  const allFiles = changes.getByRole("button", {name: "View all 6 files"});
  await allFiles.click();
  const dialog = page.getByRole("dialog", {name: "6 files changed"});
  await expect(dialog.getByRole("listitem")).toHaveCount(6);
  await expect(dialog.locator("p").filter({hasText: "docs"})).toContainText("+23");
  await page.keyboard.press("Escape");
  await expect(allFiles).toBeFocused();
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
  const groupLabels = ["Subagents", "Background processes"];
  for (const name of groupLabels) await expect(summary.getByRole("heading", {name})).toBeVisible();
  const reference = await page.context().newPage();
  await reference.goto(new URL("../../../../../docs/human_app.html#activity", import.meta.url).href);
  const design = reference.locator("aside.summary");
  const labels = ["Changes", "Output", "Sources"];
  await expectSummaryColumns(summary, labels.map(label => summary.getByText(label, {exact: true})), [
    summary.getByRole("region", {name: "Changes"}).getByRole("listitem").first(),
    summary.getByRole("link", {name: "Launch preview"}),
    summary.locator("summary").filter({hasText: "2 attached files"}),
  ]);
  const designRows = [design.locator(".changed-file").first(), ...["Launch preview", "2 attached files"].map(label => design.locator(".summary-row").filter({hasText: label}))];
  await expectSummaryColumns(design, labels.map(label => design.getByText(label, {exact: true})), designRows);
  const visibleFiles = (node: Locator) => node.locator('li:visible').allTextContents();
  const appChanges = summary.getByRole("region", {name: "Changes"});
  const designChanges = design.getByRole("region", {name: "Changes"});
  expect((await visibleFiles(appChanges)).length).toBe((await visibleFiles(designChanges)).length);
  for (const appearance of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(theme => { document.documentElement.dataset.theme = theme; }, appearance);
    const pairs = [[summary, design], ...groupLabels.map(name => [
      summary.getByRole("heading", {name}), design.getByText(name, {exact: true}),
    ] as const)] as const;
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

test("long repository names and file paths are readable without hover or horizontal scrolling", async ({page, chatProbe}) => {
  const repository = "agentsfleet/platform-images-with-a-long-workspace-repository-name";
  await page.goto(chatProbe + "?visual=1&state=activity&repositoryLabel=" + encodeURIComponent(repository));
  const changes = page.getByRole("region", {name: "Changes", exact: true});
  const label = changes.getByText(repository, {exact: true});
  await expect(label).toBeVisible();
  await expect(label).toHaveCSS("overflow-wrap", "anywhere");
  await expect(changes.getByRole("listitem").first()).toBeVisible();
  expect(await changes.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("32 confirmed paths open in one scrollable dialog and return focus to their trigger", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity&manyChanges=1");
  const changes = page.getByRole("region", {name: "Changes", exact: true});
  await expect(changes.getByRole("listitem")).toHaveCount(3);
  const trigger = changes.getByRole("button", {name: "View all 32 files"});
  await trigger.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", {name: "32 files changed"});
  await expect(dialog.getByRole("listitem")).toHaveCount(32);
  await expect(dialog.getByText("Line totals unavailable", {exact: true})).toHaveCount(1);
  await expect(dialog.getByRole("button")).toHaveCount(1);
  await expect(dialog.getByRole("button", {name: "Close"})).toBeVisible();
  const body = dialog.getByRole("region", {name: "All changed files"});
  expect(await body.evaluate(node => node.scrollHeight > node.clientHeight && node.scrollWidth === node.clientWidth)).toBe(true);
  await page.screenshot({path: info.outputPath("changed-files-dialog.png"), animations: "disabled", scale: "css"});
  await body.focus();
  await page.keyboard.press("End");
  await expect.poll(() => body.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  await trigger.press("Enter");
  await dialog.getByRole("button", {name: "Close"}).press("Enter");
  await expect(trigger).toBeFocused();
});
