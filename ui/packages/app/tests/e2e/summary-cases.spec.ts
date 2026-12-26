import {expect, type Locator, type Page} from "@playwright/test";
import {FLEET_ID, SCHEDULE} from "../helpers/fleet-fixtures";
import {detail, summary, INSTANT} from "../helpers/task-reads";
import {test} from "./fixtures/chat-probe";
import {areas, recordId} from "./fixtures/summary-data";

async function supply(page: Page, size: number, failed: boolean) {
  const names = areas.slice(0, size);
  const tasks = names.map((name, index) => ({...summary(recordId(index), "waiting"), title: "Validate the " + name + " migration"}));
  const repositories = names.map((name, index) => ({id: recordId(index), provider: "github", repository: "agentsfleet/" + name,
    base_branch: "main", created_at: INSTANT}));
  const access = names.map((name, index) => ({name: index ? name : "github", label: index ? name + " tools" : "GitHub",
    namespace: index ? "mcp" : "vault", resource_type: index ? "mcp" : "app", status: "allowed", host: index ? null : "api.github.com",
    pending_gate_id: null, restricted_at: null, restriction_id: null}));
  const memories = names.map(name => ({key: name, category: "core", content: "Include " + name + " checks in the release report.",
    updated_at: INSTANT, visibility: "fleet", writer_fleet_id: FLEET_ID}));
  const schedules = names.slice(0,1).map(() => ({...SCHEDULE, description: "Every weekday at 12:30 PM UTC", cron: "30 12 * * 1-5",
    timezone: "UTC", next_run_at: "2026-12-08T12:30:00Z"}));
  const triggers = names.slice(1).map((name, index) => ({kind: "webhook", source: name + "-deployment", id: recordId(index),
    url: "https://example.test/hooks/" + name, created_at: INSTANT}));
  const responses = new Map<string, unknown>([
    ["durable_tasks", {items: tasks, next_cursor: null}], ["schedules", {items: schedules, total: schedules.length, next_cursor: null}], ["triggers", {items: triggers}],
    ["repositories", {items: repositories}], ["access", {items: access}], ["memories", {items: memories, next_cursor: null, total: names.length}],
  ]);
  for (const [i, task] of tasks.entries()) {
    const data = detail(task);
    const target = {kind: "existing_pr", number: 58 + i, repository: "agentsfleet/linkwarden", head: "a".repeat(40),
      tree: "b".repeat(40), branch: "restore-" + names[i], url: "https://github.com/agentsfleet/linkwarden/pull/" + (58 + i)};
    responses.set(task.id, {...data, context: {...data.context, target}});
  }
  await page.route(`**/fleets/${FLEET_ID}/**`, async route => {
    const key = new URL(route.request().url()).pathname.split("/").at(-1)!;
    if (!responses.has(key)) return route.fallback();
    if (failed) return route.fulfill({status: 503, json: {message: "Temporarily unavailable"}});
    return route.fulfill({headers: {etag: '"' + "a".repeat(64) + '"'}, json: responses.get(key)});
  });
  return () => {failed = false;};
}

const section = (panel: Locator, name: string) => panel.getByRole("region", {name, exact: true});

test.use({ timezoneId: "UTC" });

for (const state of ["0", "1", "3", "4", "10", "error", "archive"]) {
  test("Summary data case " + state, async ({page, chatProbe, isMobile}, info) => {
    const failed = state === "error";
    const count = failed || state === "archive" ? 1 : Number(state);
    const recover = await supply(page, count, failed);
    await page.setViewportSize(isMobile ? {width: 375, height: 844} : {width: 1440, height: 960});
    await page.clock.setFixedTime(new Date("2026-12-08T12:00:00Z"));
    await page.goto(chatProbe + "?alignment=1&summaryCase=" + state);
    const panel = page.getByRole("complementary", {name: "Summary"});
    await page.evaluate(async () => {document.documentElement.dataset.theme = "light"; await document.fonts.ready;});
    const environment = panel.getByText("Environment", {exact: true});
    if (state === "archive") {
      await section(panel, "Status").locator("summary").first().click();
      await expect(section(panel, "Durable tasks")).toBeVisible();
      await expect(environment).toHaveCount(0);
      await expect(panel.getByRole("button", {name: /Manage repositories/})).toHaveCount(0);
      return;
    }
    await environment.click();
    const sources = section(panel, "Sources");
    const wakes = section(panel, "Wakes on");
    const grants = section(panel, "Can access");
    const memory = section(panel, "Remembers");
    await expect(section(panel, "Network").getByRole("switch")).toHaveCount(2);
    const capture = async () => {
      await page.mouse.move(0, 0);
      if (isMobile) {
        await page.getByRole("button", {name:"Summary", exact:true}).click();
        if (count >= 1 && !failed) {
          await expect(page.locator(".chat-jump")).toHaveCSS("visibility", "hidden");
        }
        await page.screenshot({path: info.outputPath("screen-" + state + ".png"), animations:"disabled", scale:"css"});
      }
      const height = await panel.evaluate(node => {
        const last = node.lastElementChild!;
        return Math.ceil(last.getBoundingClientRect().bottom - node.getBoundingClientRect().top + node.scrollTop);
      });
      await page.setViewportSize({width: isMobile ? 375 : 1440, height: height + (isMobile ? 400 : 120)});
      await panel.screenshot({path: info.outputPath("summary-" + state + ".png"), animations: "disabled", scale: "css"});
      await page.setViewportSize(isMobile ? {width:375,height:844} : {width:1440,height:960});
    };
    if (failed) {
      for (const title of ["Current work unavailable", "Repositories unavailable", "Wake-ups unavailable", "Access list unavailable", "Memory list unavailable"]) {
        await expect(panel.getByText(title, {exact: true})).toBeVisible();
      }
      await sources.locator("summary").click();
      await capture();
      recover();
      await sources.getByRole("button", {name:"Try again"}).click();
      await expect(sources.getByText("agentsfleet/callback", {exact:true})).toBeVisible();
      // The task reader retries automatically when the connection recovers.
      await expect(section(panel, "Durable tasks")).toBeVisible();
      await expect(environment).toBeVisible();
      return;
    }
    if (!count) {
      for (const text of ["Messages only", "No pinned memories", "No sources configured.", "No workspace access configured"]) {
        await expect(panel.getByText(text, {exact: true})).toBeVisible();
      }
      for (const name of ["Results", "Durable tasks", "Needs a response", "Plan", "Needs attention"]) await expect(section(panel, name)).toHaveCount(0);
      await expect(panel.getByRole("button", {name:/View all/})).toHaveCount(0);
      const heading = await sources.getByRole("heading").boundingBox();
      expect((await sources.getByText("No sources configured.").boundingBox())?.x).toBe(heading?.x);
      await capture();
      return;
    }
    await panel.getByText("Run activity", {exact: true}).click();
    await sources.getByText("Files and links", {exact: true}).click();
    const schedule = wakes.locator("summary").filter({hasText: "Next wake-up"});
    await expect(schedule).toContainText("12:30 PM");
    await expect(section(panel, "Needs a response").getByRole("heading")).toContainText(String(count));
    const groups: [string, Locator, string][] = [
      ["tasks", section(panel, "Durable tasks"), "[data-task-heading]"],
      ["files", section(panel, "Changes"), "li"],
      ["pull requests", section(panel, "Pull requests"), "a"],
      ["outputs", section(panel, "Output"), "a"],
      ["subagents", section(panel, "Subagents"), "summary"],
      ["background processes", section(panel, "Background processes"), "summary"],
      ["repositories", sources, ".source-label"],
      ["sources", sources, ".web-sources li"],
      ["attachments", sources, "li:has-text('.md')"],
      ["wake-ups", wakes, "li"],
      ["access entries", grants, "li"],
      ["memories", memory, "li"],
    ];
    for (const [name, region, selector] of groups) {
      await expect(region.locator(selector), name).toHaveCount(Math.min(count, 3));
    }
    await expect(panel.getByRole("progressbar", {name:"Plan completion"})).toHaveAttribute("max", String(count));
    await capture();
    if (isMobile && count === 10) {
      const draft = page.getByRole("textbox");
      await draft.fill("Verify the migration before publishing.");
      await page.getByRole("button", {name: "Summary", exact: true}).click();
      await expect(page.locator(".fleet-thread-viewport")).toHaveAttribute("data-log-offscreen", "");
      await panel.getByRole("button", {name: "Back to chat"}).click();
      await expect(page.locator(".fleet-thread-log")).toBeFocused();
      await expect(page.locator(".fleet-thread-viewport")).not.toHaveAttribute("data-log-offscreen", "");
      await expect(draft).toHaveValue("Verify the migration before publishing.");
      await page.screenshot({path: info.outputPath("back-in-chat.png"), scale: "css", animations: "disabled"});
      await page.getByRole("button", {name: "Summary", exact: true}).click();
    }
    const verifyInsets = () => panel.evaluate(root => {
      const x = root.querySelector('[aria-label="Sources"] > h2')!.getBoundingClientRect().x;
      const errors: string[] = [];
      for (const item of root.querySelectorAll(".summary-row > svg:first-child, [data-change-paths] li > :first-child, .summary-wake, .summary-plan > span[aria-hidden], .overflow-label, .summary-name, .summary-row > span:first-child > svg, [href='#fleet-approvals']")) {
        if (!item.getClientRects().length) continue;
        const offset = Math.round(item.getBoundingClientRect().x - x);
        // Only child text under an icon row needs the 16px icon + 8px gap.
        const flush = item.matches("svg, [href='#fleet-approvals'], .summary-plan .overflow-label, .summary-plan > span[aria-hidden]");
        const expected = flush ? 0 : 24;
        if (offset !== expected) errors.push(item.outerHTML.slice(0, 85) + " at " + offset);
      }
      return errors;
    });
    expect(await verifyInsets()).toEqual([]);
    await schedule.click();
    await expect(wakes.getByRole("button", {name: /wake-up$/})).toHaveCount(3);
    await expect(wakes.getByText("Every weekday at 12:30 PM UTC", {exact:true})).toBeVisible();
    const layout = await schedule.evaluate(node => {
      const icon = node.querySelector("svg")!.getBoundingClientRect();
      const text = node.querySelector(".summary-wake")!.getBoundingClientRect();
      const actions = node.parentElement!.querySelector("fieldset")!.getBoundingClientRect();
      const label = node.parentElement!.querySelector("fieldset p")!.getBoundingClientRect();
      const buttons = [...node.parentElement!.querySelectorAll("fieldset button")];
      return [text.left - icon.left, label.left - icon.left, buttons.length,
        buttons.every(button => button.getBoundingClientRect().right <= actions.right + 1)];
    });
    expect(layout).toEqual([24,24,3,true]);
    await wakes.screenshot({path:info.outputPath("wake-open.png"), scale:"css"});
    await schedule.click();
    // Include the visible switch box, excluding the extra invisible touch target.
    expect(await panel.evaluate(node => [...node.querySelectorAll("summary, .summary-row, [data-change-paths] li")].filter(row => {
      const bounds = row.getBoundingClientRect();
      return [...row.children].some(child => child.getBoundingClientRect().right > bounds.right + 1);
    }).map(row => row.textContent))).toEqual([]);
    for (const [name, region, selector] of groups) {
      const toggle = region.getByRole("button", {name: "View all " + count + " " + name, exact:true});
      if (count <= 3) {
        await expect(toggle).toHaveCount(0);
        continue;
      }
      await toggle.click();
      await expect(region.locator(selector)).toHaveCount(count);
      const less = region.getByRole("button", {name: "Show fewer " + name, exact:true});
      await expect(less).toHaveAttribute("aria-expanded", "true");
      await less.press("Enter");
      await expect(region.locator(selector)).toHaveCount(3);
      await expect(toggle).toBeFocused();
    }
  });
}

test("Restore and verify switches Summary examples in place", async ({page, isMobile}) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize(isMobile ? {width: 375, height: 844} : {width: 1440, height: 960});
  await page.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href);
  const rail = page.locator("#fleet-summary");
  const choose = async (value: string) => {
    await page.locator("#fleet-more").click();
    await page.getByRole("menuitem", {name: "Summary examples"}).click();
    await page.locator('#modal [data-summary-example="' + value + '"]').first().click();
    await expect(rail).toHaveAttribute("data-example", value);
  };
  const missing = new Set<string>();
  for (const value of ["0", "1", "3", "4", "10", "long", "error", "archive", "default"]) {
    await choose(value);
    await expect(rail).toBeVisible();
    for (const glyph of await rail.locator("[data-icon]:empty").evaluateAll(nodes => nodes.map(node => node.getAttribute("data-icon")!))) missing.add(glyph);
    if (value === "0") await expect(rail.getByText("No sources configured.")).toBeVisible();
    if (["1", "3", "4", "10", "long"].includes(value)) {
      const count = value === "long" ? 1 : Number(value);
      if (isMobile) await expect(page.locator("#restore-jump")).toBeHidden();
      const heading = await rail.getByText("Plan", {exact: true}).boundingBox();
      for (const selector of [".example-plan .overflow-label", ".example-plan + div", ".summary-approval a"]) {
        expect((await rail.locator(selector).boundingBox())?.x, selector).toBe(heading?.x);
      }
      await rail.locator(".run-activity > summary").click();
      await rail.locator(".chat-evidence > summary").click();
      const controls = rail.locator("[data-summary-preview]");
      if (count <= 3) await expect(controls).toHaveCount(0);
      else {
        expect(await controls.count()).toBeGreaterThanOrEqual(10);
        for (const control of await controls.all()) {
          const list = page.locator("#" + await control.getAttribute("aria-controls") + " > ul > li");
          await expect(list).toHaveCount(3);
          await control.click();
          await expect(list).toHaveCount(count);
          await control.click();
          await expect(list).toHaveCount(3);
        }
      }
      expect(await rail.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    }
    if (value === "error") {
      await rail.getByText("Repositories unavailable").click();
      await rail.getByText("Try again").filter({visible:true}).first().click();
      await expect(rail).toHaveAttribute("data-example", "1");
    }
    if (value === "archive") await expect(rail.getByText("Archived", {exact:true})).toBeVisible();
    if (value === "default") await expect(rail.locator(".restore-summary-task")).toBeVisible();
  }
  expect(errors).toEqual([]);
  expect([...missing]).toEqual([]);
});
