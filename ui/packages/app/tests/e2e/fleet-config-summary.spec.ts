import {expect} from "@playwright/test";
import type {FleetAccessEntry} from "@/lib/api/fleet-detail";
import {test} from "./fixtures/chat-probe";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {newFleetTurn} from "./fixtures/new-fleet-data";
import {FLEET_ID} from "@/tests/helpers/fleet-fixtures";
import {appCatalogue} from "@/tests/helpers/hosted-catalogue";

test("configuration rows keep long text and controls reachable with reduced motion", async ({page, chatProbe, isMobile}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  const content = "For each scheduled check, keep the pull request, its build results, the reviewer and the next check in the update.";
  await page.route(url => url.pathname.endsWith(`/fleets/${FLEET_ID}/memories`), route => route.fulfill({json: {
    items: [{key: "check-report", content, category: "core", updated_at: "2026-11-24T10:00:00Z", visibility: "fleet", writer_fleet_id: FLEET_ID}],
    total: 1, next_cursor: null,
  }}));
  await page.goto(chatProbe + "?visual=1&state=wake-up");
  await page.getByText("Environment", {exact: true}).click();
  const wakes = page.getByRole("region", {name: "Wakes on"});
  const schedule = wakes.locator("details").filter({hasText: "Every 30 minutes"});
  const toggle = schedule.locator("summary");
  await expect(toggle).toBeVisible();
  await expect(schedule).not.toHaveAttribute("open", "");
  if (isMobile) await toggle.tap();
  else {await toggle.focus(); await toggle.press("Enter");}
  await expect(schedule.getByText("Check pull request #58", {exact: true})).toBeVisible();
  await expect(schedule.getByText("*/30 * * * * · UTC", {exact: true})).toBeVisible();
  await toggle.click();
  await wakes.getByRole("button", {name: "Delete schedule: Every 30 minutes"}).click();
  const dialog = page.getByRole("alertdialog", {name: "Delete this schedule?"});
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", {name: "Cancel"}).click();
  await expect(toggle).toBeVisible();

  const memory = page.getByRole("region", {name: "Remembers"});
  const trigger = memory.locator("summary");
  const label = trigger.locator(".overflow-label");
  const full = memory.locator("details > div").getByText(content, {exact: true});
  const remove = memory.getByRole("button", {name: "Remove pinned memory: check-report"});
  await expect(label.locator("span")).toHaveCSS("white-space", "nowrap");
  await expect(full).toBeHidden();
  await trigger.focus();
  const before = await remove.boundingBox();
  await trigger.press("ArrowRight");
  expect(await label.evaluate(node => node.scrollLeft)).toBeGreaterThan(0);
  expect(await remove.boundingBox()).toEqual(before);
  if (isMobile) await trigger.tap();
  else await trigger.press("Enter");
  await expect(full).toBeVisible();
  expect(await full.evaluate(node => node.scrollWidth <= node.clientWidth && node.clientHeight > parseFloat(getComputedStyle(node).lineHeight))).toBe(true);
  await expect(remove).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(await page.evaluate(() => innerWidth));
});

test("configuration starts with the first visible heading after work finishes loading", async ({page, chatProbe, isMobile}, info) => {
  await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1000, height: 360});
  const taskPage = Promise.withResolvers<void>();
  // Give the conversation a scrollable request without a saved result so this
  // still exercises a Summary with configuration as its only content.
  const request = newFleetTurn(SCHEDULE_TURN, Array(24).fill("Review the title and record the result of each check.").join("\n\n"));
  await page.route(`**/fleets/${FLEET_ID}/messages?*`, route => route.fulfill({json: {
    items: [{...request, fleet_id: FLEET_ID, response_text: null}],
    total: 1, next_cursor: null,
  }}));
  await page.route(url => url.pathname.endsWith(`/fleets/${FLEET_ID}/durable_tasks`), async route => {
    await taskPage.promise;
    await route.fulfill({json: {items: [], next_cursor: null}});
  });
  await page.goto(`${chatProbe}?research=1`);
  const rail = page.getByRole("complementary", {name: "Summary", exact: true});
  const work = rail.getByRole("region", {name: "Current work"});
  const wakes = rail.getByRole("region", {name: "Wakes on"});
  await expect(work.getByText("Reading current work…")).toBeAttached();
  await expect(wakes).toHaveCount(0);
  taskPage.resolve();

  for (const state of ["settled", "reopened"]) {
    if (state === "reopened") await page.reload();
    await expect(work).toBeEmpty();
    await expect(rail.getByRole("heading")).toHaveText(["Sources"]);
    await rail.getByText("Environment", {exact: true}).press("Enter");
    await expect(rail.getByRole("heading")).toHaveText(["Sources", "Wakes on", "Can access", "Remembers", "Network"]);
    const sources = rail.getByRole("region", {name: "Sources", exact: true});
    await expect(sources).toHaveCSS("border-top-width", "0px");
    await expect(sources).toHaveCSS("padding-top", "0px");
    for (const name of ["Wakes on", "Can access", "Remembers", "Network"]) {
      await expect(rail.getByRole("region", {name, exact: true})).toHaveCSS("border-top-width", "1px");
    }
    const scroller = isMobile ? page.locator(".fleet-thread-viewport") : rail;
    await scroller.hover();
    await page.mouse.wheel(0, 1600);
    await expect.poll(() => scroller.evaluate(el => el.scrollTop)).toBeGreaterThan(0);
    await page.mouse.wheel(0, -10000);
    await expect.poll(() => scroller.evaluate(el => el.scrollTop)).toBe(0);
    const heading = sources.getByRole("heading");
    await expect(heading).toBeInViewport({ratio: 1});
    await expect(rail.locator(".fleet-summary-banner")).toBeVisible();
    expect(await heading.evaluate(el => {
      const sidebar = el.closest("aside");
      const banner = sidebar?.querySelector(".fleet-summary-banner");
      if (!sidebar || !banner) throw new Error("Missing Summary panel or landscape");
      return Math.round(el.getBoundingClientRect().top - banner.getBoundingClientRect().bottom
        - parseFloat(getComputedStyle(sidebar).paddingTop));
    })).toBe(0);
  }
  await page.screenshot({path: info.outputPath("config-only-summary.png"), animations: "disabled", scale: "css"});
});

test("package help opens inline and leaves both network settings alone", async ({page, chatProbe, isMobile}) => {
  await page.goto(chatProbe + "?research=1");
  await page.getByText("Environment", {exact: true}).click();
  const network = page.getByRole("region", {name: "Network", exact: true});
  const help = network.getByRole("button", {name: "About package downloads"});
  const note = network.getByText(/Public internet already includes package downloads/);
  const values = () => network.getByRole("switch").evaluateAll(nodes => nodes.map(node => node.getAttribute("aria-checked")));
  await expect(help).toBeVisible();
  const before = await values();
  await expect(note).toBeHidden();
  if (isMobile) await help.tap();
  else await help.press("Enter");
  await expect(note).toBeVisible();
  await expect(help).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  // The switches extend their touch targets into the gutter. The note itself must fit.
  expect(await note.evaluate(node => {
    const rect = node.getBoundingClientRect();
    return rect.left >= 0 && rect.right <= innerWidth && node.scrollWidth <= node.clientWidth + 1;
  })).toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  if (isMobile) await help.tap();
  else {
    await help.press("Escape");
    await expect(help).toBeFocused();
  }
  await expect(note).toBeHidden();
  expect(await values()).toEqual(before);
});

test("a long access list opens on demand with its row actions", async ({page, chatProbe, isMobile}) => {
  const connected = ["github", "jira", "linear", "pushover", "slack", "zoho", "hubspot-mcp", "notion-mcp", "sentry-mcp", "x-mcp"];
  let items: FleetAccessEntry[] = appCatalogue.filter(({id}) => connected.includes(id))
    .map(({id, display_name, mcp}) => ({name: id, label: display_name, namespace: mcp ? "mcp" : "vault",
      resource_type: mcp ? "mcp" : "app", status: "allowed", host: null, restriction_id: null, pending_gate_id: null, restricted_at: null}));
  await page.route(`**/fleets/${FLEET_ID}/access`, route => route.fulfill({json: {items}}));
  await page.route(`**/fleets/${FLEET_ID}/access-restrictions`, route => {
    const sentry = items.find(item => item.label === "Sentry");
    if (!sentry) throw new Error("Missing Sentry access fixture");
    const id = "0199a801-1000-7000-8000-0000000000d8";
    const created_at = "2026-12-24T20:17:24Z";
    items = items.map(item => item === sentry ? {...item, status: "restricted", restriction_id: id, restricted_at: created_at} : item);
    return route.fulfill({status: 201, json: {id, name: sentry.name, namespace: sentry.namespace, created_at}});
  });
  await page.goto(chatProbe + "?visual=1&state=completed");
  await page.getByText("Environment", {exact: true}).click();
  const access = page.getByRole("region", {name: "Can access", exact: true});
  const rows = access.getByRole("listitem");
  const toggle = access.getByRole("button", {name: "View all 10 access entries"});
  const sentry = access.getByRole("button", {name: "Restrict access: Sentry"});
  await expect(rows).toHaveCount(3);
  await expect(sentry).toHaveCount(0);
  const previewHeight = await access.evaluate(element => element.getBoundingClientRect().height);
  if (isMobile) await toggle.tap();
  else await toggle.press("Enter");
  await expect(rows).toHaveCount(10);
  expect(await access.evaluate(element => element.getBoundingClientRect().height)).toBeGreaterThan(previewHeight);
  await sentry.click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await expect(access.getByRole("button", {name: "Allow access: Sentry"})).toBeVisible();
  await access.getByRole("button", {name: "Show fewer access entries"}).press("Enter");
  await expect(toggle).toBeFocused();
  await expect(rows).toHaveCount(3);
});
