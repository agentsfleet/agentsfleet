import { expectApprovalAppearance } from "./fixtures/summary-appearance";
import { FLEET_ID, WORKSPACE } from "../helpers/fleet-fixtures";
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
  await summary.getByText("Files and links", {exact: true}).click();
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
  await summary.getByText("Run activity", {exact: true}).click();
  const helpers = summary.getByRole("region", {name: "Subagents", exact: true});
  await helpers.locator("summary").press("Enter");
  const expand = helpers.getByRole("button", {name: "Read full assignment"});
  for (const theme of ["dark", "light"]) {
    await page.evaluate(name => { document.documentElement.dataset.theme = name; }, theme);
    await expect(expand).toHaveCSS("color", theme === "dark" ? "rgb(182, 190, 203)" : "rgb(82, 95, 112)");
  }
});

test("a pending approval links back to chat without duplicating its controls", async ({page, chatProbe}, info) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=completed&approvalsInChat=1"),
    reference.goto(new URL("../../../../../docs/human_app.html#conversation", import.meta.url).href),
  ]);
  const pending = page.getByRole("region", {name: "Needs a response"});
  await expect(pending.getByRole("link", {name: "Review in chat"})).toHaveAttribute("href", "#fleet-approvals");
  await expect(pending.getByRole("button")).toHaveCount(0);
  const summary = page.getByRole("complementary", {name: "Summary", exact: true});
  await expect(summary.locator(".watch-sky")).toHaveCount(1);
  await expect(summary.locator(".watch-title")).toHaveText("Summary");
  await expect(summary.getByRole("region", {name: "Result", exact: true, includeHidden: true})).toHaveCount(0);
  const bounds = await summary.evaluate(node => {
    const card = node.getBoundingClientRect();
    const sky = node.querySelector(".watch-sky")?.getBoundingClientRect();
    if (!sky) throw new Error("Missing Summary landscape");
    return [sky.top - card.top, card.right - sky.right];
  });
  expect(bounds).toEqual([0, 0]);
  const phone = info.project.name === "mobile-chromium";
  if (phone) {
    await page.getByRole("button", {name: "Summary", exact: true}).click();
    await expect(summary.locator(".watch-sky")).toBeInViewport();
    await expect(summary.getByRole("button", {name: "Back to chat"})).toBeInViewport({ratio: 1});
    await reference.getByRole("button", {name: "Go to summary", exact: true}).click();
  }
  const design = reference.getByRole("complementary", {name: "Fleet summary"});
  const landscapeHeight = phone ? "100px" : "76px";
  for (const panel of [summary, design]) {
    const sky = panel.locator(".watch-sky");
    await expect(sky).toHaveCSS("height", landscapeHeight);
    expect(await sky.evaluate(node => getComputedStyle(node, "::after").backgroundImage)).toContain(
      await panel.evaluate(node => getComputedStyle(node).backgroundColor));
  }
  const sample = design.getByRole("region", {name: "Needs a response"});
  await expect(sample).toBeInViewport();
  await expectApprovalAppearance(pending, sample);
  await expect(design.getByRole("region", {name: "Result", exact: true})).toHaveCount(0);
  await reference.close();
  await pending.scrollIntoViewIfNeeded();
  await page.screenshot({path: info.outputPath("pending.png"), animations: "disabled", scale: "css"});
  if (phone) {
    const viewport = page.locator(".fleet-thread-viewport");
    await summary.getByRole("button", {name: "Back to chat"}).click();
    await expect(page.locator(".fleet-thread-log")).toBeFocused();
    await expect.poll(() => viewport.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  }
});

test("Merge watch folds the reference repository section into Sources", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  await Promise.all([
    page.goto(chatProbe + "?visual=1&state=wake-up"),
    reference.goto(new URL("../../../../../docs/human_app.html#scheduled", import.meta.url).href),
  ]);
  const app = page.getByRole("complementary", {name: "Summary", exact: true});
  const design = reference.getByRole("complementary", {name: "Fleet summary"});
  for (const panel of [app, design]) {
    await expect(panel.getByRole("region", {name: "Result", exact: true})).toHaveCount(0);
    await expect(panel.getByText("Watch PR #58", {exact: true})).toBeVisible();
    await expect(panel.getByText("Waiting", {exact: true})).toBeVisible();
    await expect(panel.getByText("Every 30 minutes", {exact: true})).toBeHidden();
  }
  const headings = await design.getByRole("heading", {level: 2}).allTextContents();
  await expect(app.getByRole("heading", {level: 2})).toHaveText(headings);
  for (const panel of [app, design]) {
    await panel.getByText("Environment", {exact: true}).click();
    await expect(panel.getByText("Every 30 minutes", {exact: true})).toBeVisible();
  }
  await expect(app.getByRole("heading", {level: 2})).toHaveText(await design.getByRole("heading", {level: 2}).allTextContents());
  await expect(app.getByRole("region", {name: "Sources", exact: true})).toHaveCount(1);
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
    await expect(panel.getByRole("heading", {name: "Current work", exact: true})).toBeVisible();
    for (const section of ["Results", "Sources"]) await expect(panel.getByRole("heading", {name: section, exact: true})).toBeAttached();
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
  expect(await title.evaluate(node => node.scrollWidth > node.parentElement!.clientWidth)).toBe(true);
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

test("Review focuses the exact restore request and both decision targets remain reachable", async ({page, chatProbe, isMobile}) => {
  const gateId = "0199a801-1000-7000-8000-0000000000e3";
  const otherId = "0199a801-1000-7000-8000-0000000000e4";
  const gate = {gate_id: gateId, workspace_id: WORKSPACE, fleet_id: FLEET_ID, action_id: "restore", status: "pending",
    gate_type: "access_restore", proposed_action: "restore access to github", tool_name: "request_access", action_name: "github",
    blast_radius: "lifts the access restriction", evidence: {service: "github", namespace: "vault", kind: "app", hosts: ["api.github.com", "uploads.github.com"]}};
  const app = {name: "github", label: "GitHub", resource_type: "app", namespace: "vault", host: "api.github.com",
    status: "restricted", restriction_id: "0199a801-1000-7000-8000-0000000000e0", restricted_at: "2026-11-01T12:00:00Z", pending_gate_id: gateId};
  const server = {...app, name: "incident", label: "Incident tools", namespace: "mcp", resource_type: "mcp", host: null,
    restriction_id: "0199a801-1000-7000-8000-0000000000e1", pending_gate_id: otherId};
  let detailReads = 0;
  await page.route(url => url.pathname.endsWith("/approvals"), route => route.fulfill({json: {items: [gate], next_cursor: null}}));
  await page.route(url => url.pathname.endsWith("/access"), route => route.fulfill({json: {items: [app, server]}}));
  await page.route(url => url.pathname.endsWith("/approvals/" + otherId), route => {
    detailReads++;
    return route.fulfill({json: {...gate, gate_id: otherId, evidence: {kind: "mcp", namespace: "mcp", service: "incident"}}});
  });
  await page.goto(chatProbe + "?visual=1&state=completed&approvalRoute=1&approvalsInChat=1");
  const card = page.getByRole("log").locator("[data-approval-gate]");
  await expect(card).toContainText("Restore GitHub access?");
  await page.getByText("Environment", {exact: true}).click();
  const review = page.getByRole("button", {name: "Review access: GitHub"});
  for (const width of isMobile ? [390, 320] : [1440]) {
    await page.setViewportSize({width, height: isMobile ? 844 : 900});
    for (const theme of ["light", "dark"]) {
      await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      await review.click();
      await expect(card).toBeFocused();
      for (const host of gate.evidence.hosts) await expect(card.getByText(host)).toBeInViewport();
      await expect(card.locator("pre")).toHaveCount(0);
      for (const name of ["Approve", "Deny"]) {
        const button = card.getByRole("button", {name, exact: true});
        await expect(button).toBeInViewport();
        expect(await button.evaluate(node => {
          const rect = node.getBoundingClientRect();
          return node.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2));
        })).toBe(true);
      }
    }
  }
  expect(detailReads).toBe(0);
  await card.getByRole("button", {name: "Request details"}).click();
  await expect(card.locator("pre")).toContainText("uploads.github.com");
  const other = page.getByRole("button", {name: "Review access: Incident tools"});
  await expect(other).toBeVisible();
  const label = page.getByText("Incident tools", {exact: true});
  expect(await label.evaluate(el => el.getBoundingClientRect().height)).toBeLessThan(60);
  await other.click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Restore Incident tools access?");
  await expect(dialog).not.toContainText("GitHub");
  expect(detailReads).toBe(1);
});

test("Sources keeps settings and policy together, returns focus and preserves the draft", async ({page, chatProbe, isMobile}, info) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.setViewportSize(isMobile ? {width: 375, height: 812} : {width: 720, height: 450});
  await page.route("**/live/v1/tenants/me/connectors/github/repositories?*", route =>
    route.fulfill({json: {connected: true, items: [{full_name: "agentsfleet/linkwarden", private: false, default_branch: "main"}], next_cursor: null}}));
  await page.goto(chatProbe + "?alignment=1&geometry=1");
  const message = page.getByRole("textbox");
  await message.fill("Keep this draft");
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  const manage = sources.getByRole("button", {name: "Manage repositories and branches"});
  await expect(sources.getByText("agentsfleet/docs", {exact: true})).toBeVisible();
  await sources.evaluate(node => node.scrollIntoView({block: "center"}));
  await expect(manage).toBeInViewport({ratio: 1});
  expect(await sources.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  for (const theme of ["light", "dark"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await page.screenshot({path: info.outputPath(`sources-${theme}.png`), scale: "css", animations: "disabled"});
  }
  const task = page.getByRole("button", {name: /Validate the Linkwarden repair/});
  const text = task.locator(".task-label > span");
  await expect(text).toHaveCSS("white-space", "nowrap");
  await expect(task).toHaveCSS("height", isMobile ? "44px" : "36px");
  if (!isMobile) {
    await page.emulateMedia({reducedMotion: "no-preference"});
    await page.mouse.move(0, 0);
    await expect(text).toHaveCSS("text-overflow", "ellipsis");
    const icon = task.locator("svg").first();
    const caret = task.locator("svg").last();
    const before = [await icon.boundingBox(), await caret.boundingBox()];
    await task.hover();
    await expect(text).toHaveCSS("transition-duration", "4s");
    await expect.poll(() => text.evaluate(el => el.getBoundingClientRect().left - el.parentElement!.getBoundingClientRect().left)).toBeLessThan(-2);
    expect([await icon.boundingBox(), await caret.boundingBox()]).toEqual(before);
    await page.emulateMedia({reducedMotion: "reduce"});
  }
  await manage.press("Enter");
  await expect(page.getByRole("searchbox")).toBeFocused();
  await expect(page.getByRole("checkbox", {name: "agentsfleet/linkwarden"})).toBeChecked();
  await page.getByRole("button", {name: "Configure branches"}).click();
  await expect(page.getByRole("combobox", {name: "Base branch for agentsfleet/linkwarden"})).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", {name: "Configure branches"})).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(manage).toBeFocused();
  await sources.locator("summary").filter({hasText: "agentsfleet/linkwarden"}).press("Enter");
  await expect(sources.getByText("main", {exact: true})).toBeVisible();
  await expect(sources.getByRole("link", {name: /Open agentsfleet\/linkwarden/})).toHaveAttribute("href", "https://github.com/agentsfleet/linkwarden");
  await sources.locator("summary").filter({hasText: "agentsfleet/docs"}).press("Enter");
  await expect(sources.getByText("Set up for write access.")).toBeVisible();
  await expect(message).toHaveValue("Keep this draft");
});

test("archived Sources can be read without checkout controls", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?visual=1&state=wake-up&archived=1");
  await page.getByRole("region", {name: "Status", exact: true}).locator("summary").first().click();
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  await expect(sources).toHaveCount(1);
  await expect(sources.getByText("agentsfleet/platform-images", {exact: true})).toBeVisible();
  await expect(sources.getByRole("button", {name: /repositories|Configure branches/i})).toHaveCount(0);
});

test("recorded file changes and source settings stay distinct in Summary", async ({page, chatProbe, isMobile}, info) => {
  await page.setViewportSize(isMobile ? {width: 375, height: 900} : {width: 1440, height: 1000});
  await page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=linkwarden");
  const rail = page.getByRole("complementary", {name: "Summary"});
  const changes = rail.getByRole("region", {name: "Changes", exact: true});
  const sources = rail.getByRole("region", {name: "Sources", exact: true});
  await expect(changes.getByRole("list", {name: "Changed files"})).toBeVisible();
  await expect(sources.getByRole("button", {name: "Add repositories"})).toBeVisible();
  await expect(sources.getByRole("list", {name: "Changed files"})).toHaveCount(0);
  await expect(rail.getByRole("region", {name: "Repositories", exact: true})).toHaveCount(0);
  await changes.evaluate(node => node.scrollIntoView({block: "start"}));
  await page.mouse.move(0, 0);
  for (const theme of ["light", "dark"]) {
    await page.evaluate(async value => {document.documentElement.dataset.theme = value; await document.fonts.ready;}, theme);
    await page.screenshot({path: info.outputPath(`changes-${theme}.png`), scale: "css", animations: "disabled"});
  }
});

test("compact results and sources keep filenames, status and actions on one line", async ({page, chatProbe, isMobile}, info) => {
  const task = {...summary(), title: "Validate the Linkwarden repair"};
  const saved = detail(task);
  const target = {kind: "existing_pr", repository: "agentsfleet/linkwarden", number: 58, branch: "restore",
    head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/agentsfleet/linkwarden/pull/58"};
  await page.route("**/durable_tasks**", route => route.fulfill({headers: {etag: `"${"a".repeat(64)}"`},
    json: new URL(route.request().url()).pathname.endsWith(task.id) ? {...saved, context: {...saved.context, target}} : {items: [task], next_cursor: null}}));
  await page.setViewportSize(isMobile ? {width: 375, height: 844} : {width: 1440, height: 1000});
  await page.goto(chatProbe + "?alignment=1&geometry=1&compactSummary=1");
  const panel = page.getByRole("complementary", {name: "Summary"});
  const results = panel.getByRole("region", {name: "Results", exact: true});
  const sources = panel.getByRole("region", {name: "Sources", exact: true});
  await expect(results.locator("summary")).toContainText(/Changes\s*2 files\s*\+18\s*−4/);
  await expect(results.getByRole("link", {name: /^Pull request #58/})).toContainText("Related");
  await expect(sources.locator("summary")).toHaveText(["agentsfleet/linkwarden", "agentsfleet/platform-observability-dashboard"]);
  await expect(sources.getByRole("button")).toHaveAccessibleName("Manage repositories and branches");
  await page.mouse.move(0, 0);
  for (const theme of ["light", "dark"]) {
    await page.evaluate(async value => {document.documentElement.dataset.theme = value; await document.fonts.ready;}, theme);
    for (const row of await sources.locator("summary, button").all()) {
      await expect(row).toHaveCSS("height", isMobile ? "44px" : "36px");
      const label = row.locator(":scope > span").first();
      await expect(label).toHaveCSS("height", "20px");
      expect(await row.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
    }
    const geometry = await panel.evaluate(node => {
      const results = node.querySelector('[aria-label="Results"]')!;
      const sources = node.querySelector('[aria-label="Sources"]')!;
      const {left, right} = results.getBoundingClientRect();
      const offsets = (element: Element) => {
        const {x, width} = element.getBoundingClientRect();
        return [Math.round(x - left), Math.round(right - x - width)];
      };
      const rows = [...results.querySelectorAll("summary, a"), ...sources.querySelectorAll("summary, button")];
      return {
        headings: [results, sources].map(section => offsets(section.querySelector("h2")!)[0]),
        rows: rows.map(row => {
          const icon = row.firstElementChild!;
          const caret = row.lastElementChild!;
          return [offsets(icon)[0], icon.getBoundingClientRect().width, offsets(icon.nextElementSibling!)[0],
            caret.getBoundingClientRect().width, offsets(caret)[1]];
        }),
        files: [...results.querySelectorAll("[data-change-paths] li")].map(file =>
          [offsets(file.firstElementChild!)[0], offsets(file.lastElementChild!)[1]]),
      };
    });
    expect(geometry.headings).toEqual([0, 0]);
    expect(geometry.rows).toEqual(Array(5).fill([0, 16, 24, 16, 0]));
    expect(geometry.files).toEqual([[24, 0], [24, 0]]);
    await results.scrollIntoViewIfNeeded();
    const clip = await panel.evaluate(node => {
      const start = node.querySelector('[aria-label="Results"]')!.getBoundingClientRect();
      const end = node.querySelector('[aria-label="Sources"]')!.getBoundingClientRect();
      return {x: start.x - 12, y: start.y + 1, width: start.width + 24, height: end.bottom - start.y - 1};
    });
    await page.screenshot({clip, path: info.outputPath(`compact-${theme}.png`), animations: "disabled", scale: "css"});
  }
});

test("long Summary names roll without moving controls and pan with reduced motion", async ({page, chatProbe, isMobile}, info) => {
  const content = "Include the deployment region and the last successful build in every release report.";
  await page.route(`**/fleets/${FLEET_ID}/memories?*`, route => route.fulfill({json: {
    items: [{key: "release-report", content, category: "core", updated_at: "2026-11-24T10:00:00Z", visibility: "fleet", writer_fleet_id: FLEET_ID}],
    total: 1, next_cursor: null,
  }}));
  await page.setViewportSize(isMobile ? {width: 375, height: 844} : {width: 720, height: 450});
  await page.clock.setFixedTime(new Date("2026-12-08T12:00:00Z"));
  await page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=restore&longLabels=1");
  const panel = page.getByRole("complementary", {name: "Summary"});
  await panel.getByText("Run activity", {exact: true}).click();
  await panel.getByText("Environment", {exact: true}).click();
  await page.evaluate(() => document.fonts.ready);
  const disclosure = (name: string) => panel.getByRole("region", {name, exact: true}).locator("summary").first();
  const rows = [
    panel.locator(".summary-plan"), disclosure("Subagents"), disclosure("Background processes"),
    disclosure("Wakes on"), disclosure("Can access"), disclosure("Remembers"),
  ];
  const path = panel.getByRole("button", {name: "workspace-restoration-verification-report.md"});
  const filename = path.locator("span");
  await expect(filename).toHaveCSS("white-space", "nowrap");
  await expect.poll(() => filename.evaluate(el => el.clientWidth - el.parentElement!.clientWidth)).toBeGreaterThan(0);
  if (!isMobile) {
    await path.hover();
    await expect(filename).toHaveCSS("transition-duration", "4s");
    await expect.poll(() => filename.evaluate(el => el.getBoundingClientRect().left - el.parentElement!.getBoundingClientRect().left),
      {timeout: 8000}).toBeGreaterThan(-1);
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  if (isMobile) await path.tap();
  else await path.press("Enter");
  await expect(filename).toHaveCSS("white-space", "normal");
  expect(await path.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await path.click();
  const grant = panel.locator(".access-name");
  for (const row of [...rows, grant]) {
    const label = row === grant ? grant : row.locator(".overflow-label");
    const text = label.locator(":scope > span");
    await row.scrollIntoViewIfNeeded();
    await page.mouse.move(0, 0);
    await page.emulateMedia({reducedMotion: "no-preference"});
    await expect(text).toHaveCSS("white-space", "nowrap");
    await expect(text).toHaveCSS("transform", "none");
    expect(await text.evaluate(el => el.scrollWidth > el.parentElement!.clientWidth)).toBe(true);
    const position = () => label.evaluate(el => {
      const {x, width, height} = el.getBoundingClientRect();
      return {x, width, height};
    });
    const before = await position();
    if (!isMobile) {
      await expect(text).toHaveCSS("text-overflow", "ellipsis");
      await row.hover();
      await expect(text).toHaveCSS("transition-duration", "4s");
      await expect.poll(() => text.evaluate(el => new DOMMatrixReadOnly(getComputedStyle(el).transform).m41)).toBeLessThan(0);
      await text.evaluate(el => el.getAnimations().forEach(animation => animation.finish()));
      expect(await text.evaluate(el => Math.abs(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right))).toBeLessThan(1);
      expect(await position()).toEqual(before);
    }
    await page.emulateMedia({reducedMotion: "reduce"});
    await expect(text).toHaveCSS("transform", "none");
    if (row === grant) {
      await expect(label).toHaveCSS("overflow-x", "auto");
    } else {
      await row.focus();
      await row.press("ArrowRight");
      expect(await label.evaluate(el => el.scrollLeft)).toBeGreaterThan(0);
      await row.press("ArrowLeft");
      expect(await label.evaluate(el => el.scrollLeft)).toBe(0);
      await row.blur();
    }
    expect(await position()).toEqual(before);
  }
  // The landscape bleeds 1px into the border. Each content row must fit its own box.
  expect(await panel.locator("summary, .summary-plan, li").evaluateAll(rows =>
    rows.filter(el => el.scrollWidth > el.clientWidth).map(el => el.textContent))).toEqual([]);
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.mouse.move(0, 0);
  await expect(grant.locator("span")).toHaveCSS("white-space", "nowrap");
  await panel.screenshot({path: info.outputPath("long-environment.png"), scale: "css", animations: "disabled"});
});
