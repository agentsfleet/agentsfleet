import { test } from "./fixtures/chat-probe";
import { expect } from "@playwright/test";
import { FLEET_DETAIL } from "@/tests/helpers/fleet-fixtures";

test("reply text, tool icons and the Summary sit on consistent left edges", async ({page, chatProbe, isMobile}, info) => {
  await page.setViewportSize(isMobile ? {width: 375, height: 844} : {width: 1440, height: 850});
  let reads = 0;
  await page.route("**/items/f1%3A1", route => {
    reads++;
    return route.fulfill({json: {arguments: {}, output: "one\ntwo\nthree\nfour\nfive", truncated: false}});
  });
  await page.goto(`${chatProbe}?alignment=1&geometry=1`);
  const log = page.getByRole("log", {name: "Chat"});
  const reply = log.getByText("The restored files matched.", {exact: true});
  const wrap = log.getByText(/Keep the digest file/);
  await expect(wrap.locator("br")).toHaveCount(1);
  await expect(log.getByRole("listitem").filter({hasText: "Save the result."}).locator("br")).toHaveCount(1);
  await expect(log.getByRole("listitem").filter({hasText: "Save its output."}).locator("br")).toHaveCount(1);
  const group = log.getByRole("button", {name: "Tool activity: Worked · 2 steps", exact: true});
  const composer = page.getByRole("form", {name: "Chat composer"});
  await expect(group).toBeVisible();
  await group.click();
  const toolList = log.getByRole("list", {name: "Tool activity"});
  await expect(toolList.getByRole("listitem")).toHaveCount(2);
  const recovered = toolList.getByRole("listitem").first();
  await expect(recovered).toHaveAttribute("data-state", "recovered");
  await recovered.getByRole("button", {name: /Ran command .*Recovered/}).click();
  await expect(recovered.getByText("Expected the saved title to round-trip unchanged.")).toBeVisible();
  await expect(recovered.getByText("exit 1", {exact: true})).toHaveClass(/text-attention/);
  const call = toolList.getByRole("listitem").last();
  await call.getByRole("button", {name: /Ran command/}).click();
  expect(reads).toBe(0);
  const panel = call.locator('[data-slot="terminal-block"]');
  await expect(panel.getByText("exit 0")).toBeVisible();
  const more = panel.getByText("+2 lines", {exact: true});
  await expect(more).toBeVisible();
  expect(await more.evaluate(node => node.clientHeight / parseFloat(getComputedStyle(node).lineHeight))).toBeLessThanOrEqual(1);
  await call.getByRole("button", {name: "Show all"}).click();
  await expect(panel.getByText("five")).toBeVisible();
  expect(reads).toBe(1);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await call.getByRole("button", {name: "Show less"}).click();
  await expect(panel.getByText("five")).toHaveCount(0);

  const summary = page.getByRole("complementary", {name: "Summary"});
  const tasks = summary.getByRole("region", {name: "Durable tasks"});
  const taskButton = tasks.getByRole("button", {name: /Validate the Linkwarden repair/});
  const backgroundTask = taskButton.locator(".overflow-label");
  const sourceSection = summary.getByRole("region", {name: "Sources"});
  await page.getByText("Environment", {exact: true}).click();
  const access = summary.getByRole("region", {name: "Can access"});
  await expect(sourceSection).toHaveCount(1);
  await expect(summary.getByRole("heading", {name: "Repositories"})).toHaveCount(0);
  const repository = sourceSection.getByText("agentsfleet/docs", {exact: true});
  const accessLabel = access.getByText("GitHub", {exact: true});
  const accessRow = access.getByRole("listitem").filter({hasText: "GitHub"});
  await expect(accessLabel).toBeVisible();
  const checkout = sourceSection.locator("summary").filter({hasText: "agentsfleet/linkwarden"});
  await expect(checkout).toBeVisible();
  const name = checkout.getByText("agentsfleet/linkwarden", {exact: true});
  await expect(checkout).toHaveText("agentsfleet/linkwarden");
  await expect(name).toHaveCSS("font-family", /Manrope/);
  await expect(name).toHaveCSS("font-size", "13px");
  await expect(sourceSection.getByText("main", {exact: true})).toBeHidden();
  const configure = sourceSection.getByRole("button", {name: "Manage repositories and branches"});
  for (const icon of [checkout.locator("svg").first(), checkout.locator("svg").last(), configure.locator("svg").first()]) {
    await expect(icon).toHaveCSS("width", "16px");
    await expect(icon).toHaveCSS("height", "16px");
    await expect(icon).toHaveAttribute("aria-hidden", "true");
  }
  await expect(checkout).toHaveCount(1);
  if (isMobile) expect(await checkout.locator(".overflow-label").evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  for (const theme of ["dark", "light"]) {
    await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, theme);
    const [prose, icon, form, railHeading, sources, grant, source, task, taskIcon, sourceIcon, grantIcon] = await Promise.all([
      reply.boundingBox(), group.locator("svg").first().boundingBox(), composer.boundingBox(),
      summary.getByRole("heading").first().boundingBox(), sourceSection.boundingBox(),
      accessLabel.boundingBox(), repository.boundingBox(), backgroundTask.boundingBox(), taskButton.locator("svg").first().boundingBox(),
      sourceSection.locator("summary svg").first().boundingBox(), accessRow.locator("svg").first().boundingBox(),
    ]);
    if (!prose || !icon || !form || !railHeading || !sources || !grant || !source || !task || !taskIcon || !sourceIcon || !grantIcon) {
      throw new Error("Missing fleet layout bounds.");
    }
    expect(Math.abs(prose.x - icon.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(prose.x - form.x)).toBeLessThanOrEqual(1);
    expect(icon.width).toBe(16);
    expect(Math.abs(railHeading.x - sources.x)).toBeLessThanOrEqual(1);
    const box = await name.boundingBox();
    if (!box) throw new Error("Missing checkout label");
    expect(Math.abs(box.x - source.x)).toBeLessThanOrEqual(1);
    await expect(checkout).toHaveCSS("height", isMobile ? "44px" : "36px");
    expect(Math.abs(grant.x - source.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(task.x - source.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(taskIcon.x - sourceIcon.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(grantIcon.x - sourceIcon.x)).toBeLessThanOrEqual(1);
    await info.attach(`geometry-${theme}`, {contentType: "application/json", body: JSON.stringify({
      viewport: page.viewportSize(), chat: {prose, icon, form}, summary: {railHeading, sources, grant, source, task, taskIcon, sourceIcon, grantIcon},
    })});
    await page.screenshot({path: info.outputPath(`fleet-geometry-${theme}.png`), scale: "css", animations: "disabled"});
  }
});

test("long checkout names pan inside a single fixed row with a manual reduced motion fallback", async ({page, chatProbe, isMobile}, info) => {
  await page.setViewportSize({width: 375, height: 844});
  await page.goto(`${chatProbe}?alignment=1&geometry=1&longScope=1`);
  const repositories = page.getByRole("region", {name: "Sources", exact: true});
  const longLink = repositories.locator("summary").filter({hasText: "agentsfleet/another-repository-with-a-long-name"});
  await expect(longLink).toBeVisible();
  const label = longLink.locator(".overflow-label");
  const text = label.locator(":scope > span");
  await longLink.scrollIntoViewIfNeeded();
  await page.mouse.move(0, 0);
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect(longLink).toHaveCSS("height", "44px");
  await expect(text).toHaveCSS("white-space", "nowrap");
  const arrow = longLink.locator("svg").last();
  const start = await arrow.boundingBox();
  if (!isMobile) {
    await expect(text).toHaveCSS("text-overflow", "ellipsis");
    await longLink.hover();
    await expect(text).toHaveCSS("transition-duration", "4s");
    await expect.poll(() => text.evaluate(el => el.getBoundingClientRect().left < el.parentElement!.getBoundingClientRect().left - 2)).toBe(true);
    expect(await arrow.boundingBox()).toEqual(start);
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  await longLink.press("ArrowRight");
  expect(await label.evaluate(el => el.scrollLeft)).toBeGreaterThan(0);
  await expect(text).toHaveCSS("transform", "none");
  await longLink.press("ArrowLeft");
  await page.screenshot({path: info.outputPath("long-sources.png"), scale: "css", animations: "disabled"});
  expect(await repositories.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
});

test("fleet Summary is inline and the composer keeps the approved horizontal alignment", async ({page, chatProbe}, info) => {
  await page.goto(`${chatProbe}?alignment=1`);
  const thread = page.getByRole("region", {name: "Fleet chat", exact: true});
  const viewport = thread.getByRole("presentation").filter({has: page.getByRole("log")});
  await expect(viewport).toHaveCSS("overflow-y", "auto");
  await expect(viewport).toHaveCSS("min-height", "0px");
  await expect(thread.getByRole("button", {name: "Jump to latest", includeHidden: true})).toHaveCSS("position", "absolute");
  await expect(thread).toHaveCSS("flex-direction", "column");
  await expect(thread).toHaveCSS("min-height", "0px");

  await expect(page.getByRole("link", {name: "Back to your fleets", exact: true})).toHaveCount(0);
  if (info.project.name !== "mobile-chromium") {
    await expect(page.getByRole("navigation", {name: "Primary"})).toBeVisible();
    await expect(page.locator("summary").filter({hasText: "Your Fleets"})).toBeVisible();
  }
  const input = page.getByRole("textbox");
  await input.fill("Keep my exact unsent instruction");
  const model = page.locator('[data-composer-part="model"]');
  const send = page.getByRole("button", {name: "Send", exact: true});
  await expect(model).toHaveText("MiniMax M3.1 Flash");
  const modelBox = await model.boundingBox();
  const sendBox = await send.boundingBox();
  if (!modelBox || !sendBox) throw new Error("Missing composer model or send bounds.");
  expect(Math.abs(modelBox.y + modelBox.height / 2 - sendBox.y - sendBox.height / 2)).toBeLessThan(8);
  expect(sendBox.x - modelBox.x - modelBox.width).toBeGreaterThan(16);
  await page.getByRole("button", {name: "Fleet actions", exact: true}).click();
  await expect(page.getByRole("menuitem", {name: "Edit setup", exact: true})).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.screenshot({path: info.outputPath("fleet-conversation.png"), scale: "css", animations: "disabled"});
  const task = page.getByRole("region", {name: "Durable tasks"}).getByRole("button", {name: /Validate the Linkwarden repair/});
  await expect(task).toBeVisible();
  await expect(task).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("heading", {name: "Completion checks"})).toBeHidden();
  await expect(page.getByRole("button", {name: "Work context"})).toHaveCount(0);
  await task.click();
  await expect(task).toHaveAttribute("aria-expanded", "true");
  await page.locator("summary").filter({hasText: "Goal and checks"}).click();
  await expect(page.getByRole("heading", {name: "Completion checks"})).toBeVisible();
  await task.click();
  await expect(task).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("complementary", {name: "Summary"})).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.screenshot({path: info.outputPath("fleet-summary.png"), scale: "css", animations: "disabled"});
  await expect(input).toHaveValue("Keep my exact unsent instruction");
});

test("the expanded task keeps its goal and control icons aligned", async ({page, chatProbe, isMobile}) => {
  await page.setViewportSize({width: isMobile ? 390 : 1440, height: 900});
  await page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=linkwarden");
  const tasks = page.getByRole("region", {name: "Durable tasks"});
  const row = tasks.locator(".summary-task-row");
  await row.getByRole("button", {name: /Validate the Linkwarden repair/}).click();
  await expect(row.getByRole("button", {name: "Pause"})).toHaveCSS("opacity", "1");
  const goal = tasks.locator("summary").filter({hasText: "Goal and checks"});
  await expect(goal.locator("svg")).toHaveCount(2);
  await expect.poll(() => tasks.evaluate(section => {
    const bounds = (selector: string) => {
      const target = section.querySelector(selector);
      if (!target) throw new Error(`Missing element ${selector}`);
      return target.getBoundingClientRect();
    };
    const highlight = bounds(".summary-task-row");
    const glyph = bounds("[data-task-heading] svg");
    return [glyph.left - highlight.left, highlight.right - bounds("fieldset").right,
      bounds("summary svg").left - glyph.left,
      bounds("fieldset svg").right - bounds("summary svg:last-child").right];
  })).toEqual([8, 8, 24, 0]);
  const panel = page.getByRole("complementary", {name: "Summary"});
  await page.getByText("Environment", {exact: true}).click();
  await page.getByText("Run activity", {exact: true}).click();
  for (const name of ["Background processes", "Wakes on", "Can access", "Remembers", "Sources"]) {
    const region = panel.getByRole("region", {name, exact: true});
    const rowHeight = isMobile ? 44 : 36;
    const headerHeight = 24 + (name === "Sources" ? rowHeight : 0);
    await expect(region).toHaveCSS("height", `${13 + headerHeight + rowHeight}px`);
    await expect(region.getByRole("heading")).toHaveCSS("color", await tasks.locator("h2").evaluate(h => getComputedStyle(h).color));
  }
  await goal.click();
  await expect(tasks.getByRole("heading", {name: "Completion checks"})).toBeVisible();
});

test("the reconnect flap stays centered above the draft in both themes", async ({page, chatProbe}, info) => {
  const phone = info.project.name === "mobile-chromium";
  await page.setViewportSize(phone ? {width: 375, height: 844} : {width: 1480, height: 900});
  await page.goto(`${chatProbe}?alignment=1&offline=1`);
  const form = page.getByRole("form", {name: "Chat composer"});
  const draft = form.getByRole("textbox");
  await draft.fill("Keep this unsent draft");
  const flap = page.getByTestId("fleet-connection-notice");
  const reconnect = flap.getByRole("button", {name: "Reconnect"});
  await expect(reconnect).toHaveAccessibleDescription("Live updates paused");
  for (const theme of ["dark", "light"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    const [notice, composer] = await Promise.all([flap.boundingBox(), form.boundingBox()]);
    if (!notice || !composer) throw new Error("The reconnect flap and composer should have visible bounds.");
    expect(Math.abs(notice.x + notice.width / 2 - composer.x - composer.width / 2)).toBeLessThanOrEqual(1);
    expect(notice.width).toBeLessThan(composer.width);
    expect(composer.y - notice.y - notice.height).toBeCloseTo(8, 0);
    if (phone) expect((await reconnect.boundingBox())?.height).toBeGreaterThanOrEqual(44);
    await page.screenshot({path: info.outputPath(`fleet-reconnect-${theme}.png`), scale: "css", animations: "disabled"});
  }
  await reconnect.click();
  await expect(flap).toHaveCount(0);
  await expect(draft).toBeFocused();
  await expect(draft).toHaveValue("Keep this unsent draft");
});

test("reconnect leaves a fifty-message transcript and twelve loaded fleets in place", async ({page, chatProbe}, info) => {
  const phone = info.project.name === "mobile-chromium";
  const reads: string[] = [];
  page.on("request", request => {
    const {pathname} = new URL(request.url());
    if (pathname.endsWith("/fleets") || pathname.includes("/durable_tasks")) reads.push(pathname);
  });
  await page.goto(`${chatProbe}?alignment=1&offline=1&scale=1`);
  const transcript = page.getByRole("log");
  await expect(transcript.getByTestId("fleet-message")).toHaveCount(50);
  if (phone) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: phone ? "Expanded navigation" : "Primary"});
  await expect(nav.getByRole("link", {name: /^(ci-repairer|review-fleet-\d+)$/})).toHaveCount(12);
  if (phone) await page.keyboard.press("Escape");
  await expect(page.getByRole("button", {name: /Validate the Linkwarden repair/})).toHaveAttribute("aria-expanded", "false");
  const draft = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  await draft.fill("Keep the pending message");
  const before = reads.length;
  await page.getByRole("button", {name: "Reconnect", exact: true}).click();
  await expect(page.getByTestId("fleet-connection-notice")).toHaveCount(0);
  await expect(draft).toBeFocused();
  await expect(draft).toHaveValue("Keep the pending message");
  await expect(transcript.getByTestId("fleet-message")).toHaveCount(50);
  expect(reads).toHaveLength(before);
});

test("Secrets is current inside the avatar menu and reachable by keyboard", async ({page, chatProbe}, info) => {
  await page.goto(`${chatProbe}?alignment=1&secrets=1`);
  const nav = page.getByRole("navigation", {name: "Primary"});
  await expect(nav.getByRole("link", {name: "Secrets"})).toHaveCount(0);
  await nav.getByTestId("workspace-switcher").press("Enter");
  const menu = page.getByRole("menu");
  const secrets = menu.getByRole("menuitem", {name: "Secrets", exact: true});
  const create = nav.getByRole("link", {name: "New fleet", exact: true});
  await expect(secrets).toHaveAttribute("aria-current", "page");
  await expect(create).not.toHaveAttribute("aria-current");
  await expect(create).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(menu.getByRole("menuitem", {name: /^Switch workspace:/})).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", {name: "Apps & tools"})).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(secrets).toBeFocused();
  await menu.screenshot({path: info.outputPath("secrets-navigation.png"), scale: "css", animations: "disabled"});
});

test("the fleet disclosure retains loaded pages when collapsed and reopened", async ({page, chatProbe}, info) => {
  const mobile = info.project.name === "mobile-chromium";
  await page.setViewportSize(mobile ? {width: 375, height: 844} : {width: 1480, height: 1000});
  const first = {...FLEET_DETAIL, name: "Pull request review", status: "active"};
  const next = {...first, id: "0199a801-1000-7000-8000-000000000008", name: "Support triage"};
  let fleetReads = 0;
  await page.route(/\/live\/v1\/workspaces\/[^/]+\/fleets(\?|$)/u, route => {
    fleetReads++;
    const more = new URL(route.request().url()).searchParams.has("starting_after");
    return route.fulfill({json: {items: more ? [next] : [first], total: null, next_cursor: more ? null : "next-fleet"}});
  });
  await page.goto(`${chatProbe}?alignment=1`);
  if (mobile) {
    const open = page.getByRole("button", {name: "Open navigation", exact: true});
    await expect(open).toBeVisible();
    expect(fleetReads).toBe(0);
    await open.click();
  }
  const nav = page.getByRole("navigation", {name: mobile ? "Expanded navigation" : "Primary"});
  const fleet = nav.getByRole("link", {name: "Pull request review", exact: true});
  await expect(fleet).toBeVisible();
  expect(fleetReads).toBe(1);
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

for (const state of ["queued", "running"]) test(`${state} chat shows three dots on one text line`, async ({page, chatProbe}, info) => {
  const errors: string[] = [];page.on("pageerror", error => errors.push(error.message));
  await page.goto(`${chatProbe}?loading=${state}`);
  const line = page.getByRole("status", {name: state === "queued" ? "Queued" : "Working", exact: true});
  const dots = line.locator(".chat-reply-dots > span");
  await expect(dots).toHaveCount(3);
  await expect(dots.first()).toBeVisible();
  expect(await line.evaluate(element => element.getBoundingClientRect().height)).toBe(
    await line.evaluate(element => parseFloat(getComputedStyle(element).lineHeight)));
  await page.emulateMedia({reducedMotion: "no-preference"});
  const text = line.getByText(state === "queued" ? "Queued" : "Working", {exact: true});
  await expect(text).toBeVisible();
  await expect(text).toHaveCSS("animation-name", "chat-status-sweep");
  await expect(dots.first()).toHaveCSS("animation-name", "chat-reply-dot");
  await page.screenshot({path: info.outputPath(`chat-${state}.png`), scale: "css"});
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(dots.first()).toHaveCSS("animation-name", "none");
  await page.emulateMedia({forcedColors: "active", reducedMotion: "no-preference"});
  await expect(text).toHaveCSS("animation-name", "none");
  await expect(dots.first()).toHaveCSS("forced-color-adjust", "none");
  await expect(dots.first()).toHaveCSS("animation-name", "none");
  expect(errors).toEqual([]);
});

test("context compaction uses one quiet progress line without a second thinking indicator", async ({page, chatProbe}, info) => {
  await page.goto(`${chatProbe}?loading=compacting`);
  const label = page.getByText("Compacting conversation context", {exact: true});
  await expect(label).toHaveCount(1);
  const status = label.locator("..");
  await expect(status).toHaveAttribute("aria-live", "polite");
  await expect(status.getByText("Summarizing earlier messages.")).toBeVisible();
  await expect(page.getByRole("status", {name: "Working", exact: true})).toHaveCount(0);
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect(label).toHaveCSS("animation-name", "chat-status-sweep");
  for (const theme of ["dark", "light"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    expect(await status.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
    await page.screenshot({path: info.outputPath(`chat-compacting-${theme}.png`), scale: "css", animations: "disabled"});
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(label).toHaveCSS("animation-name", "none");
});

async function requireBox(target: {boundingBox(): Promise<{x: number; width: number} | null>}) {
  const box = await target.boundingBox();
  if (!box) throw new Error("Expected visible rail bounds.");
  return box;
}
