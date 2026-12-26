import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {changedFileSelectors, expectSummaryFonts, expectSummaryRows} from "./fixtures/summary-appearance";
import {expectSummaryColumns} from "./fixtures/summary-columns";

test("the launch review Summary shows the recorded output, people, processes and attached sources", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const outputs = summary.getByRole("region", {name: "Output", exact: true});
  await summary.getByText("Run activity", {exact: true}).click();
  const subagents = summary.getByRole("region", {name: "Subagents", exact: true});
  const processes = summary.getByRole("region", {name: "Background processes", exact: true});
  const sources = summary.getByRole("region", {name: "Sources", exact: true});
  await expect(outputs.getByRole("link", {name: "Launch preview"})).toHaveAttribute("href", "https://preview.example.test/launch");
  await expect(subagents.locator("summary")).toHaveText(["UI reviewerDone"]);
  const server = processes.locator("summary").filter({hasText:"Preview server"});
  await expect(server).toContainText("Unconfirmed");
  await expect(server.locator('[data-chat-loading="true"]')).toHaveCount(0);
  for (const theme of ["dark","light"]) {
    await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect(summary).toHaveCSS("background-color", theme === "dark" ? "rgb(23, 41, 61)" : "rgb(255, 255, 255)");
    await summary.scrollIntoViewIfNeeded();
    const path=info.outputPath("launch-summary-" + theme + ".png");
    await summary.screenshot({path, animations:"disabled"});
    await info.attach("launch-summary-" + theme, {path,contentType:"image/png"});
  }
  await server.focus();
  await page.keyboard.press("Enter");
  await expect(processes.getByText(/https:\/\/preview\.example\.test\/launch/)).toBeVisible();
  await page.keyboard.press("Space");
  await expect(processes.getByText(/https:\/\/preview\.example\.test\/launch/)).toBeHidden();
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
  await expect(changes.getByRole("listitem")).toHaveCount(6);
  await expect(changes.locator("p").filter({hasText: "docs"})).toContainText("+23");
  await changes.getByRole("button", {name: "Show fewer files"}).press("Enter");
  await expect(allFiles).toBeFocused();
  await summary.getByText("Run activity", {exact: true}).click();
  await expect(summary.locator("summary").filter({hasText: "Preview server"})).toHaveText(/Preview serverRunning/);
  const flap = page.locator("[data-changes-strip]");
  await expect(flap).toContainText("6 files changed");
  await expect(flap).toContainText("+271");
  await expect(flap).toContainText("−3");
  for (const theme of ["dark","light"]) {
    await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect(summary).toHaveCSS("background-color", theme === "dark" ? "rgb(23, 41, 61)" : "rgb(255, 255, 255)");
    await summary.scrollIntoViewIfNeeded();
    await summary.screenshot({path:info.outputPath("open-session-summary-" + theme + ".png"), animations:"disabled"});
  }
});

test("Summary geometry and colors match human_app.html on desktop and mobile in both themes", async ({page, chatProbe, isMobile}, info) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=activity&openSession=1"),
    reference.goto(new URL("../../../../../docs/human_app.html#activity", import.meta.url).href),
  ]);
  const summary = page.getByRole("complementary", {name: "Summary"});
  const design = reference.locator("aside.summary");
  const changes = (panel: Locator) => panel.getByRole("region", {name: "Changes", exact: true});
  await expect(changes(summary).getByRole("listitem")).toHaveCount(3);
  if (!isMobile) {
    const insets = (panel: Locator) => panel.evaluate(element => {
      const viewport = element.closest(".fleet-thread-viewport,.workspace")!.getBoundingClientRect();
      const card = element.getBoundingClientRect();
      return [card.top - viewport.top, viewport.bottom - card.bottom].map(Math.round);
    });
    await expect.poll(() => insets(design)).toEqual([0, 20]);
    await expect.poll(() => insets(summary)).toEqual([0, 0]);
  }
  await page.emulateMedia({reducedMotion: "no-preference"});
  await reference.emulateMedia({reducedMotion: "no-preference"});
  const labels = ["Results", "Output", "Sources"];
  for (const panel of [summary, design]) {
    await expectSummaryFonts(panel);
    await panel.getByText("Run activity", {exact: true}).click();
    const processes = panel.getByRole("region", {name: "Background processes", exact: true});
    await expect(processes.getByText("Running", {exact: true})).toHaveCSS("animation-name", "chat-status-sweep");
    await expectSummaryColumns(panel, labels.map(label => panel.getByRole("heading", {name: label})), [
      changes(panel).locator("summary"),
      panel.getByRole("region", {name: "Output"}).locator("a,button").first(),
      panel.getByRole("region", {name: "Sources"}).locator("summary"),
    ]);
  }
  for (const theme of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect.poll(() => geometry(summary)).toEqual(await geometry(design));
    await expectSummaryRows(changes(summary), changes(design), [
      ...changedFileSelectors, ["p"], ["p strong"], ["p > span", "p > .diff-stat"],
      ["p > span > .text-destructive", "p > .diff-stat > b"], ["button"], ["button > svg", "button > i"],
    ]);
    const names = ["Output", "Subagents", "Background processes", "Sources"];
    for (const name of names) {
      const region = (panel: Locator) => panel.getByRole("region", {name, exact: true});
      const row = name === "Output" ? "a" : "summary";
      await expectSummaryRows(region(summary), region(design), [
        ["h2"], [row],
        ...[1, 2, 3].map(column => [`${row} > :nth-child(${column})`] as const),
      ]);
      if (name === "Subagents" || name === "Background processes") {
        await expect(region(summary).getByRole("heading")).toHaveText(name + "1");
        await expectSummaryRows(region(summary), region(design), [["h2 > span"]]);
      }
    }
    for (const [side, panel] of [["app", summary], ["reference", design]] as const) {
      // A phone panel can exceed the native viewport. Capture its file list without resizing the viewport.
      const subject = isMobile ? changes(panel) : panel;
      if (isMobile) await subject.evaluate(element => element.scrollIntoView({block: "start", behavior: "instant"}));
      await subject.screenshot({path: info.outputPath(`${side}-activity-${theme}.png`), animations: "disabled", scale: "css"});
    }
  }
  await reference.close();
});

test("attached filenames align with the disclosure label without bullets", async ({page, chatProbe, isMobile}) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=activity"),
    reference.goto(new URL("../../../../../docs/human_app.html#activity", import.meta.url).href),
  ]);
  if (isMobile) {
    await page.getByRole("button", {name: "Summary", exact: true}).click();
    await reference.getByRole("button", {name: "Go to summary", exact: true}).click();
  }
  for (const panel of [page.getByRole("complementary", {name: "Summary"}), reference.locator("aside.summary")]) {
    const sources = panel.getByRole("region", {name: "Sources", exact: true});
    const disclosure = sources.locator("summary").filter({hasText: "2 attached files"});
    await disclosure.press("Enter");
    const file = sources.getByRole("listitem").filter({hasText: "launch-brief.md"});
    await expect(file).toHaveCSS("list-style-type", "none");
    const label = disclosure.getByText("2 attached files", {exact: true});
    const labelStart = await label.evaluate(element => Math.round(element.getBoundingClientRect().x));
    expect(await file.evaluate(element => Math.round(element.getBoundingClientRect().x))).toBe(labelStart);
  }
  await reference.close();
});

test("the Linkwarden file row matches the recorded path and line delta in the prototype", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?alignment=1&toolCases=linkwarden"),
    reference.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href),
  ]);
  const app = page.getByRole("complementary", {name: "Summary"}), design = reference.locator("aside.summary");
  const changes = (panel: Locator) => panel.getByRole("region", {name: "Changes", exact: true});
  const landscape = reference.locator(".summary-stack .summary-banner");
  await expect(app.locator(".fleet-summary-banner")).toHaveCSS("height", await landscape.evaluate(node => getComputedStyle(node).height));
  for (const panel of [app, design]) {
    await expect(changes(panel).getByRole("listitem")).toHaveText("CAUSE.md+2");
    await expectSummaryFonts(panel);
  }
  for (const theme of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expectSummaryRows(changes(app), changes(design), changedFileSelectors);
  }
  await reference.close();
});

test("repository Sources keeps each label on one line and opens with the keyboard", async ({page, chatProbe, isMobile}, info) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(`${chatProbe}?visual=1&state=completed`),
    reference.goto(new URL("../../../../../docs/human_app.html#conversation", import.meta.url).href),
  ]);
  await reference.getByRole("region", {name: "Needs a response"}).getByRole("link", {name: "Review in chat"}).click();
  await reference.getByRole("region", {name: "Restore GitHub access", exact: true}).getByRole("button", {name: "Approve", exact: true}).click();
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  const design = reference.getByRole("region", {name: "Sources", exact: true});
  // Compare the policy-only disclosure after removing this checkout.
  await design.getByRole("button", {name: "Manage repositories and branches"}).click();
  const picker = reference.getByRole("dialog");
  await picker.getByRole("checkbox", {name: "agentsfleet/platform-images"}).uncheck();
  await picker.getByRole("checkbox", {name: "agentsfleet/linkwarden"}).uncheck();
  await picker.getByRole("button", {name: "Done"}).click();
  await picker.getByRole("button", {name: "Confirm removal"}).click();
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
  expect(await title.evaluate(el => el.scrollWidth > el.parentElement!.clientWidth)).toBe(true);
  await row.hover();
  await expect.poll(() => title.evaluate(el =>
    Math.round(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right)
  ), {timeout: 8000}).toBe(0);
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
    return {font: css.fontSize, lineHeight: css.lineHeight, weight: css.fontWeight, ink: css.color,
      background: css.backgroundColor, backgroundImage: css.backgroundImage,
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

test("the change count reveals paths and moving a path leaves its counts in place", async ({page, chatProbe, isMobile}) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const toggle = page.getByRole("button", {name: "Summary", exact: true});
  const files = page.getByRole("region", {name: "Changed file paths"});
  const flap = page.getByRole("button", {name: /6 files changed/});
  await page.getByRole("region", {name: "Changes", exact: true}).locator("summary").click();
  await expect(files).toBeHidden();
  if (!isMobile) await toggle.click();
  await flap.click();
  await expect(files).toBeFocused();
  const path = files.getByRole("button", {name: "src/components/MobileNav.tsx"});
  await expect(path).toHaveAttribute("aria-expanded", "false");
  const count = files.getByText("+83", {exact: true});
  const before = await count.boundingBox();
  if (!isMobile) {
    await page.emulateMedia({reducedMotion: "no-preference"});
    await path.hover();
    await expect(path.locator("span")).toHaveCSS("transition-property", "transform");
    await expect(path.locator("span")).toHaveCSS("transition-duration", "4s");
  }
  await path.press("Enter");
  await expect(path).toHaveAttribute("aria-expanded", "true");
  await expect(path.locator("span")).toHaveCSS("white-space", "normal");
  const after = await count.boundingBox();
  expect(after?.x).toBe(before?.x);
  expect(await path.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await path.click();
  await page.emulateMedia({reducedMotion: "reduce"});
  await path.hover();
  expect(await path.evaluate(el => el.getAnimations({subtree: true}).length)).toBe(0);
});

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

test("32 confirmed paths expand in place and keep the conversation available", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=activity&manyChanges=1");
  const changes = page.getByRole("region", {name: "Changes", exact: true});
  await expect(changes.getByRole("listitem")).toHaveCount(3);
  const trigger = changes.getByRole("button", {name: "View all 32 files"});
  await trigger.focus();
  await page.keyboard.press("Enter");
  const collapse = changes.getByRole("button", {name: "Show fewer files"});
  await expect(collapse).toBeFocused();
  await expect(collapse).toHaveAttribute("aria-expanded", "true");
  await expect(changes.getByRole("listitem")).toHaveCount(32);
  await expect(changes.getByText("Line totals unavailable", {exact: true})).toHaveCount(1);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const body = changes.getByRole("region", {name: "Changed file paths"});
  expect(await body.evaluate(node => node.scrollHeight > node.clientHeight && node.scrollWidth === node.clientWidth)).toBe(true);
  await page.screenshot({path: info.outputPath("changed-files-inline.png"), animations: "disabled", scale: "css"});
  await expect(body).toHaveAttribute("tabindex", "0");
  await page.keyboard.press("Shift+Tab");
  await expect(body).toBeFocused();
  await page.keyboard.press("End");
  await expect.poll(() => body.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  const composer = page.getByRole("textbox", {name: /Message your fleet/});
  await composer.fill("Keep this draft while I review the files.");
  await collapse.press("Enter");
  await expect(composer).toHaveValue("Keep this draft while I review the files.");
  await expect(changes.getByRole("listitem")).toHaveCount(3);
  await expect(body).toHaveAttribute("tabindex", "-1");
  await expect(trigger).toBeFocused();
});
