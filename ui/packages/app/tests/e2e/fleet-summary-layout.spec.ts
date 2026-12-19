import type { ThreadPage } from "@/lib/api/turns";
import type { Locator } from "@playwright/test";
import { expect } from "@playwright/test";
import { DURABLE_TASK_IDS, detail, summary } from "@/tests/helpers/task-reads";
import { test } from "./fixtures/chat-probe";

test("Summary exposes long source names and readable subagent controls", async ({page, chatProbe, isMobile}) => {
  const title = "Web platform documentation for " + "long-source-name-".repeat(5) + "appendix";
  await page.setViewportSize({width: isMobile ? 393 : 1440, height: 900});
  await page.route(/\/messages(?:\?|$)/, async route => {
    const response = await route.fetch();
    const body: ThreadPage = await response.json();
    const calls = body.items[0]?.tool_calls?.calls;
    const source = calls?.[0]?.sources?.[0];
    if (!source || !calls) throw new Error("Research fixture is missing its saved sources");
    source.title = title;
    calls.push({call_id: "1:3", name: "spawn_agent", arguments: {message: "Review. ".repeat(32)},
      output_head: JSON.stringify({agent_id: 7}), duration_ms: 40, status: "succeeded"});
    await route.fulfill({response, json: body});
  });
  await page.goto(chatProbe + "?research=1");
  const summary = page.getByRole("complementary", {name: "Summary"});
  const link = summary.getByRole("link", {name: title});
  const label = link.locator(".overflow-label");
  for (const reducedMotion of ["reduce", "no-preference"] as const) {
    await page.emulateMedia({reducedMotion});
    if (reducedMotion === "reduce" || isMobile) {
      await expect(label).toBeVisible();
      await expect.poll(() => label.evaluate(node => node.scrollWidth <= node.clientWidth && node.clientHeight > 20)).toBe(true);
    }
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  await link.press("Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(link).toBeFocused();
  const helpers = summary.getByRole("region", {name: "Subagents", exact: true});
  await helpers.locator("summary").press("Enter");
  const expand = helpers.getByRole("button", {name: "Read full assignment"});
  for (const theme of ["dark", "light"]) {
    await page.evaluate(name => { document.documentElement.dataset.theme = name; }, theme);
    await expect(expand).toHaveCSS("color", theme === "dark" ? "rgb(163, 171, 183)" : "rgb(94, 104, 118)");
  }
});

test("Summary icon and panel share the chat grid while the transcript scrolls", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?visual=1&state=activity");
  const summary = page.getByRole("complementary", {name: "Summary", exact: true});
  const toggle = page.getByRole("button", {name: "Summary", exact: true});
  const viewport = page.locator(".fleet-thread-viewport");
  for (const width of [1440, 1024, 768, 681]) {
    await page.setViewportSize({width, height: 740});
    await expect(toggle.locator("svg")).toBeVisible();
    for (const position of ["start", "end"]) {
      await viewport.evaluate((node, target) => { node.scrollTop = target === "start" ? 0 : node.scrollHeight; }, position);
      const [icon, panel, chat] = await Promise.all([toggle.locator("svg").boundingBox(), summary.boundingBox(), viewport.boundingBox()]);
      if (!icon || !panel || !chat) throw new Error("Missing chat geometry");
      expect(Math.abs(icon.x - panel.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(panel.y - chat.y)).toBeLessThanOrEqual(1);
      expect(Math.abs(panel.height - chat.height)).toBeLessThanOrEqual(1);
    }
    await toggle.click();
    await expect(summary).toBeHidden();
    await toggle.click();
  }
});

test("a pending approval links back to chat without duplicating its controls", async ({page, chatProbe}, info) => {
  await page.goto(chatProbe + "?visual=1&state=completed&approvalsInChat=1");
  const pending = page.getByRole("region", {name: "Needs a response"});
  await expect(pending.getByRole("link", {name: "Review in chat"})).toHaveAttribute("href", "#fleet-approvals");
  await expect(pending.getByRole("button")).toHaveCount(0);
  const summary = page.getByRole("complementary", {name: "Summary", exact: true});
  await expect(summary.locator(".watch-sky")).toHaveCount(1);
  await expect(summary.locator(".watch-title")).toHaveText("Summary");
  const bounds = await summary.evaluate(node => {
    const card = node.getBoundingClientRect();
    const sky = node.querySelector(".watch-sky")?.getBoundingClientRect();
    if (!sky) throw new Error("Missing Summary landscape");
    return [sky.top - card.top, card.right - sky.right];
  });
  expect(bounds).toEqual([0, 0]);
  if (info.project.name === "mobile-chromium") {
    const viewport = page.locator(".fleet-thread-viewport");
    await page.getByRole("button", {name: "Summary", exact: true}).click();
    await expect(summary.locator(".watch-sky")).toBeInViewport();
    await summary.getByRole("button", {name: "Back to chat"}).click();
    await expect(page.locator(".fleet-thread-log")).toBeFocused();
    await expect.poll(() => viewport.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  }
  await pending.scrollIntoViewIfNeeded();
  await page.screenshot({path: info.outputPath("pending.png"), animations: "disabled", scale: "css"});
});

test("Merge watch uses the same Summary sections in the dashboard and the design reference", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=wake-up"),
    reference.goto(new URL("../../../../../docs/human_app.html#scheduled", import.meta.url).href),
  ]);
  const app = page.getByRole("complementary", {name: "Summary", exact: true});
  const design = reference.getByRole("complementary", {name: "Fleet summary"});
  for (const panel of [app, design]) {
    const headings = panel.locator("section:is([aria-label],[aria-labelledby]) > :is(h2,h3)");
    await expect(headings).toHaveText(["Durable tasks", "Sources", "Wakes on", "Can access", "Remembers", "Network"]);
    await expect(panel.getByText("Watch PR #58", {exact: true})).toBeVisible();
    await expect(panel.getByText("Waiting", {exact: true})).toBeVisible();
    await expect(panel.getByText("Every 30 minutes", {exact: true})).toBeVisible();
  }
  await reference.close();
});

test("Send stays in the conversation with a tall draft while reconnecting", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 1280, height: 360});
  await page.goto(`${chatProbe}?visual=1&state=activity&reconnecting=1`);
  await expect(page.getByRole("button", {name: "Reconnecting…"})).toBeVisible();
  const composer = page.getByRole("form", {name: "Chat composer"});
  const input = composer.getByRole("textbox");
  const draft = Array.from({length: 30}, (_, line) => `draft line ${line + 1}`).join("\n");
  await input.fill(draft);
  await expect(input).toHaveValue(draft);
  const root = page.getByTestId("fleet-thread-root");
  const send = composer.getByRole("button", {name: "Send", exact: true});
  const frame = await root.boundingBox();
  const button = await send.boundingBox();
  expect(frame).not.toBeNull();
  expect(button).not.toBeNull();
  expect(button!.y + button!.height).toBeLessThanOrEqual(frame!.y + frame!.height + 1);
});

test("work stays in a sidebar while the ordinary chat composer preserves its draft", async ({page, chatProbe}, info) => {
  const longTitle = "PR #123 repair the callback redirect across supported browsers before the release";
  const work = [{...summary(), title: longTitle}, summary(DURABLE_TASK_IDS[1], "running"), summary(DURABLE_TASK_IDS[2], "ready")];
  await page.route("**/live/v1/workspaces/workspace/fleets/linkwarden/durable_tasks**", async route => {
    expect(route.request().headers()["authorization"]).toBeUndefined();
    const pathname = new URL(route.request().url()).pathname;
    const task = work.find(task => pathname.endsWith(task.id));
    const saved = task ? detail(task) : null;
    const target = task ? {kind: "existing_pr", repository: "linkwarden/linkwarden", number: Number(task.id.slice(-3)), branch: "repair", head: "a".repeat(40), tree: "b".repeat(40), url: `https://github.com/linkwarden/linkwarden/pull/${Number(task.id.slice(-3))}`} : null;
    await route.fulfill({headers: {etag: `"${"a".repeat(64)}"`}, json: saved ? {...saved, context: {...saved.context, target}} : {items: work, next_cursor: null}});
  });
  await page.goto(`${chatProbe}?durable_tasks=1`);
  const input = page.getByRole("textbox", {name: /^Message your fleet/});
  await input.fill("Keep the redirect fix in the callback handler.");
  for (const window of [{width: 1280, height: 800}, {width: 1280, height: 360}, {width: 390, height: 667}]) {
    await page.setViewportSize(window);
    await expect(page.getByRole("region", {name: "Pull requests"}).getByRole("link", {name: /^Pull request #123 ·/})).toHaveAttribute("href", "https://github.com/linkwarden/linkwarden/pull/123");
    const panel = page.getByRole("region", {name: "Current work"});
    await expect(panel.getByRole("heading", {name: "Durable tasks", exact: true})).toBeVisible();
    for (const section of ["Pull requests", "Sources"]) await expect(panel.getByRole("heading", {name: section, exact: true})).toBeAttached();
    await expect(panel.getByRole("heading", {name: "Output", exact: true})).toHaveCount(0);
    await expect(panel.getByRole("heading", {name: "Changes", exact: true})).toHaveCount(0);
    await expect(panel.getByRole("region", {name: "Pull requests", exact: true})).toBeAttached();
    await expectSourceHierarchy(panel);
    if (window.height === 800) await page.screenshot({path: info.outputPath("context-sidebar-desktop.png"), scale: "css", animations: "disabled"});
    await expectCompactTask(panel, longTitle, window.height === 800 && info.project.name === "chromium");
    expect(await panel.evaluate(node => !!node.closest(".ph-no-capture.ph-no-record"))).toBe(true);
    expect(await page.getByTestId("fleet-chat-footer").evaluate(node => !!node.querySelector('[aria-label="Current work"]'))).toBe(false);
    if (window.width < 1024) await page.keyboard.press("Escape");
    await expect(input).toHaveValue("Keep the redirect fix in the callback handler.");
    await expect(input).toHaveCSS("font-size", window.width <= 680 || info.project.name === "mobile-chromium" ? "16px" : "13px");
    await input.focus();
    await input.scrollIntoViewIfNeeded();
    const composer = await page.getByRole("form", {name: "Chat composer"}).boundingBox();
    expect(composer).not.toBeNull();
    expect(composer!.y + composer!.height).toBeLessThanOrEqual(window.height + 1);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  }
  const screenshot = info.outputPath("fleet-sidebar-mobile.png");
  await page.screenshot({path: screenshot, scale: "css", animations: "disabled"});
  await info.attach("fleet-sidebar-mobile", {path: screenshot, contentType: "image/png"});
});

async function expectCompactTask(panel: Locator, longTitle: string, testPointerAndMotion: boolean) {
  const page = panel.page();
  const repair = panel.getByRole("button", {name: /PR #123 repair/});
  await expect(repair).not.toHaveAttribute("aria-expanded");
  const title = repair.locator(".overflow-label > span");
  await expect(title).toHaveCSS("white-space", "nowrap");
  await expect(repair).toHaveAccessibleName(/PR #123 repair.*Waiting/);
  expect(await title.evaluate(node => node.getBoundingClientRect().width > node.parentElement!.clientWidth)).toBe(true);
  if (testPointerAndMotion) {
    const status = repair.getByText("Waiting", {exact: true});
    const before = await status.boundingBox();
    await repair.hover();
    await expect.poll(() => title.evaluate(node => new DOMMatrixReadOnly(getComputedStyle(node).transform).m41)).toBeLessThan(0);
    expect((await status.boundingBox())?.x).toBe(before?.x);
    await page.emulateMedia({reducedMotion: "reduce"});
    await expect(title).toHaveCSS("transform", "none");
    await repair.focus();
    await page.keyboard.press("ArrowRight");
    expect(await title.evaluate(node => node.parentElement!.scrollLeft)).toBeGreaterThan(0);
    await page.keyboard.press("ArrowLeft");
    expect(await title.evaluate(node => node.parentElement!.scrollLeft)).toBe(0);
  }
  await expect(panel.getByLabel(`${longTitle} details`, {exact: true})).toHaveCount(0);
  await repair.focus();
  await page.keyboard.press("Enter");
  const log = page.getByRole("log", {name: "Chat"});
  const card = log.getByRole("button", {name: /PR #123 repair.*Waiting/});
  await expect(card).toBeFocused();
  const selectedDetail = log.getByLabel(`${longTitle} details`, {exact: true});
  const goal = selectedDetail.locator("details").filter({has: page.locator("summary").filter({hasText: "Goal and checks"})});
  const goalToggle = goal.locator("summary");
  await expect(goal).toHaveJSProperty("open", false);
  await goalToggle.press("Enter");
  await expect(selectedDetail.getByText("Completion checks", {exact: true})).toBeVisible();
  await expect(selectedDetail.getByText("Repair the callback redirect without weakening the check.", {exact: true})).toBeVisible();
  await expect(selectedDetail.getByText("No:", {exact: true})).toBeVisible();
  const progress = selectedDetail.getByText("Progress and recovery", {exact: true});
  await progress.click();
  await expect(selectedDetail.getByText("Attempts used", {exact: true})).toBeVisible();
  await progress.click();
  await goalToggle.press("Enter");
  await card.click();
}

async function expectSourceHierarchy(panel: Locator) {
  const sourcesHeading = panel.getByRole("heading", {name: "Sources", exact: true});
  expect(await sourcesHeading.locator("svg").count()).toBe(0);
  const sources = panel.getByRole("region", {name: "Sources", exact: true});
  const disclosure = sources.locator("summary");
  const metrics = await disclosure.evaluate(node => {
    const heading = node.closest("section")!.querySelector("h2")!;
    return {heading: parseFloat(getComputedStyle(heading).fontSize), row: parseFloat(getComputedStyle(node).fontSize),
      icon: node.querySelector("svg")!.getBoundingClientRect().width,
      gap: node.getBoundingClientRect().top - heading.getBoundingClientRect().bottom};
  });
  expect(metrics.heading).toBe(13); expect(metrics.row).toBe(13);
  expect(metrics.icon).toBe(16);
  expect(metrics.gap).toBeGreaterThanOrEqual(4); expect(metrics.gap).toBeLessThanOrEqual(8);
  if (!(await sources.locator("details").evaluate(node => node.hasAttribute("open")))) await disclosure.click();
  await expect(sources.getByRole("link", {name: "Open linkwarden/linkwarden on GitHub", exact: true})).toHaveAttribute("href", "https://github.com/linkwarden/linkwarden");
  await expect(sources.getByText("Set up for write access.", {exact: true})).toBeVisible();
  await disclosure.click();
}

test("fleet Summary retains full inline phone content and room for policy labels", async ({page, chatProbe}, info) => {
  await page.setViewportSize(info.project.name === "chromium" ? {width: 1480, height: 1000} : {width: 390, height: 844});
  for (const theme of ["dark", "light"]) {
    await page.goto(chatProbe);
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    const summary = page.getByRole("complementary", {name: "Summary", exact: true});
    await expect(summary).toBeVisible();
    const layout = await summary.evaluate(node => ({width: node.getBoundingClientRect().width,
      scroll: node.scrollHeight, client: node.clientHeight, maxHeight: getComputedStyle(node).maxHeight}));
    if (info.project.name === "chromium") expect(layout.width).toBeCloseTo(1480 * 0.23, 0);
    else {expect(layout.maxHeight).toBe("none"); expect(layout.scroll).toBeLessThanOrEqual(layout.client + 1);}
    const footer = page.getByTestId("fleet-chat-footer");
    expect(await footer.evaluate(node => {
      const viewport = node.closest('[role="presentation"]');
      if (!viewport) throw new Error("Native thread viewport is missing");
      return Math.abs(node.getBoundingClientRect().bottom - viewport.getBoundingClientRect().bottom);
    })).toBeLessThanOrEqual(1);
    await page.screenshot({path: info.outputPath(`matched-summary-${theme}.png`), scale: "css", animations: "disabled"});
  }
});

test("running task controls stay inside Summary on either side of the layout breakpoint", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?visual=1&state=running");
  const panel = page.getByRole("complementary", {name: "Summary", exact: true});
  const refresh = panel.getByRole("button", {name: "Refresh progress"}).first();
  await expect(refresh).toBeVisible();
  for (const width of [320, 390, 680, 681, 768, 1024]) {
    await page.setViewportSize({width, height: 740});
    for (const container of [panel, page.locator(".fleet-thread-viewport")]) {
      await expect.poll(() => container.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    }
    const [box, action] = await Promise.all([panel.boundingBox(), refresh.boundingBox()]);
    if (!box || !action) throw new Error("Missing task controls");
    expect(action.x).toBeGreaterThanOrEqual(box.x);
    expect(action.x + action.width).toBeLessThanOrEqual(box.x + box.width);
  }
});

test("Back to chat preserves a phone reading position after repeated jumps and growing Summary content", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 390, height: 844});
  await page.goto(chatProbe + "?visual=1&state=activity&manyChanges=1");
  const viewport = page.locator(".fleet-thread-viewport");
  const summary = page.getByRole("button", {name: "Summary", exact: true});
  const back = page.getByRole("button", {name: "Back to chat"});
  const distance = () => viewport.evaluate(node => node.scrollHeight - node.clientHeight - node.scrollTop);
  await expect(page.getByRole("button", {name: "View all 32 files"})).toBeVisible();
  await viewport.evaluate(node => {node.scrollTop = node.scrollHeight;});
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await summary.click();
  await summary.click();
  await back.click();
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await summary.click();
  await page.getByRole("button", {name: "View all 32 files"}).click();
  await back.click();
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await summary.click();
  await viewport.evaluate(node => {node.scrollTop = node.scrollHeight - node.clientHeight - 65;});
  await summary.click();
  await back.click();
  await expect.poll(distance).toBeCloseTo(65, 0);
  await viewport.evaluate(node => {node.scrollTop = 0;});
  await back.click();
  await expect.poll(distance).toBeLessThanOrEqual(1);
});

test("a landscape phone shows a message above the changed files and reconnect controls", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 812, height: 360});
  await page.goto(chatProbe + "?visual=1&state=activity&reconnecting=1");
  // The fixture reserves 46px for its review toolbar. Use the app's actual landscape viewport.
  await page.addStyleTag({content: "[data-visual-controls]{display:none}.app-shell.app-surface{top:0;height:100dvh}"});
  const shortcut = page.locator("[data-changes-strip] button");
  await expect(shortcut).toBeInViewport({ratio: 1});
  const frame = await page.locator(".fleet-thread-viewport").boundingBox();
  const action = await shortcut.boundingBox();
  if (!frame || !action) throw new Error("Missing landscape chat controls");
  expect(action.y - frame.y).toBeGreaterThanOrEqual(20);
  await expect(page.getByRole("button", {name: "Reconnecting…"})).toBeInViewport();
  await expect(page.getByRole("button", {name: "Send", exact: true})).toBeInViewport();
});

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
