import type { Page } from "@playwright/test";
import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { NEW_FLEET } from "./fixtures/new-fleet-data";
import { FLEET_DETAIL, FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { MemoryAccessSchema } from "@/lib/api/memory-schemas";

const CREATE_PATH = `/live/v1/workspaces/${WORKSPACE}/fleets`;
const MESSAGE = "Triage the newest support tickets and draft replies for the duplicates.";
const renamed = "support-review";

test("a rename refreshes the fleet label and sidebar, and saved memories preserve an unsent message", async ({page, chatProbe, isMobile}) => {
  const activity = await serveFleet(page);
  await page.goto(`${chatProbe}?newFleet=1`);
  const firstMessage = page.getByRole("textbox", {name: "What would you like your fleet to do?"});
  await firstMessage.fill(MESSAGE);
  await firstMessage.press("Enter");
  await expect(page.getByRole("heading", {name: NEW_FLEET.name, exact: true})).toBeVisible();
  if (isMobile) await page.setViewportSize({width: 320, height: 840});
  const composer = page.getByRole("textbox");
  await composer.fill("Keep this draft.");
  const actions = page.getByRole("button", {name: "Fleet actions", exact: true});
  await actions.click();
  await page.getByRole("menuitem", {name: "Rename fleet"}).click();
  const editor = page.getByRole("textbox", {name: "Fleet name", exact: true});
  await expect(editor).toBeFocused();
  await editor.fill("Support Review");
  await editor.press("Enter");
  await expect(page.getByRole("heading", {name: renamed, exact: true})).toBeVisible();
  await expect(page.getByRole("log", {name: "Chat"}).getByText(renamed, {exact: true})).toBeVisible();
  expect(activity.mutations).toEqual([{method: "PATCH", tag: FLEET_DETAIL.etag, body: {name: renamed}}]);

  await actions.click();
  await checkMemories(page, isMobile, activity);
  await page.keyboard.press("Escape");
  await expect(actions).toBeFocused();
  await expect(composer).toHaveValue("Keep this draft.");
  if (isMobile) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: isMobile ? "Expanded navigation" : "Primary"});
  await expect(nav.getByRole("link", {name: renamed, exact: true})).toHaveAttribute("href", `/w/${WORKSPACE}/fleets/${NEW_FLEET.id}`);
});

async function serveFleet(page: Page) {
  const resource = `${CREATE_PATH}/${NEW_FLEET.id}`;
  let name: string = NEW_FLEET.name;
  const mutations: unknown[] = [];
  await page.route(`**${resource}`, async route => {
    const request = route.request();
    if (request.method() === "GET") {
      await route.fulfill({json: {...FLEET_DETAIL, id: NEW_FLEET.id, name, etag: name === renamed ? '"renamed"' : FLEET_DETAIL.etag}});
      return;
    }
    mutations.push({method: request.method(), tag: request.headers()["if-match"], body: request.postDataJSON()});
    name = renamed;
    await route.fulfill({json: {...FLEET_DETAIL, id: NEW_FLEET.id, name, etag: '"renamed"'}});
  });
  await page.route(url => url.pathname === CREATE_PATH, route => route.request().method() !== "GET" ? route.fallback() :
    route.fulfill({json: {items: [{...FLEET_DETAIL, id: NEW_FLEET.id, name}], total: null, next_cursor: null}}));
  const changes: unknown[] = [];
  let reading = true;
  await page.route(`**${resource}/memory-access`, async route => {
    const request = route.request();
    const change = MemoryAccessSchema.parse(request.postDataJSON());
    changes.push({method: request.method(), change});
    reading = change.read;
    await route.fulfill({json: change});
  });
  const requested = Promise.withResolvers<void>();
  const cursors: (string | null)[] = [];
  await page.route(url => url.pathname === `${resource}/memories` && !url.searchParams.has("category"), async route => {
    const cursor = new URL(route.request().url()).searchParams.get("starting_after");
    cursors.push(cursor);
    await requested.promise;
    const memory = {category: "core", updated_at: "2026-12-15T12:00:00Z"};
    await route.fulfill({json: {total: null, next_cursor: cursor || !reading ? null : "first:page", items: [cursor ?
      {...memory, key: "release-notes", content: "Check the release notes.", visibility: "workspace", writer_fleet_id: FLEET_ID} :
      {...memory, key: "support-queue", content: "Use the support queue.", visibility: "fleet", writer_fleet_id: NEW_FLEET.id},
    ]}});
  });
  return {mutations, requested, cursors, changes};
}

async function checkMemories(page: Page, isMobile: boolean, {changes, requested, cursors}: Awaited<ReturnType<typeof serveFleet>>) {
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitemcheckbox")).toHaveCount(0);
  expect(cursors).toEqual([]);
  await menu.getByRole("menuitem", {name: "Saved memories"}).click();
  const memories = page.getByRole("dialog", {name: "Saved memories"});
  await expect(memories.getByText("Loading saved memories")).toBeVisible();
  await expect(memories.getByRole("switch")).toHaveCount(1);
  const sharing = memories.getByRole("switch", {name: "Share memories"});
  await expect(sharing).toBeChecked();
  expect(changes).toEqual([]);
  const before = await memories.boundingBox();
  requested.resolve();
  await expect(memories.getByRole("region", {name: "Saved by this fleet"}).getByText("Use the support queue.")).toBeVisible();
  expect(cursors).toEqual([null]);
  const label = memories.getByText("Private", {exact: true});
  const date = memories.locator("time").first();
  await expect(date).toHaveAttribute("aria-label", /^Updated /);
  await expect(date).toHaveText(/Dec 1[56], 2026/);
  expect(await memories.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  const y = await date.evaluate(node => node.getBoundingClientRect().y);
  expect(Math.abs(await label.evaluate(node => node.getBoundingClientRect().y) - y)).toBeLessThan(6);
  if (!isMobile) await checkDate(page);
  expect(await memories.boundingBox()).toEqual(before);
  await memories.getByRole("button", {name: "Show more memories"}).click();
  const shared = memories.getByRole("region", {name: "Shared by other fleets"});
  await expect(shared.getByText("Check the release notes.")).toBeVisible();
  await expect(shared.getByRole("button")).toHaveCount(0);
  expect(cursors).toEqual([null, "first:page"]);
  const more = memories.getByRole("button", {name: "Show more memories"});
  await expect(more).toHaveCount(0);
  await sharing.click();
  await expect(sharing).not.toBeChecked();
  await expect(shared).toHaveCount(0);
  await expect(memories.getByText("Use the support queue.")).toBeVisible();
  await expect(more).toHaveCount(0);
  await sharing.press("Space");
  await expect(sharing).toBeChecked();
  await expect(more).toBeVisible();
  expect(changes).toEqual([
    {method: "PATCH", change: {read: false, publish: false}},
    {method: "PATCH", change: {read: true, publish: true}},
  ]);
}

async function checkDate(page: Page) {
  const date = page.getByRole("dialog").locator("time").first();
  const text = page.getByText("Use the support queue.", {exact: true});
  expect(Math.abs(await text.evaluate(node => node.getBoundingClientRect().y) - await date.evaluate(node => node.getBoundingClientRect().y))).toBeLessThan(6);
  const tooltip = page.getByRole("tooltip");
  await date.hover();
  await expect(tooltip).toHaveText(/^Updated Dec 1[56], 2026.*[0-9]:[0-9]{2}/);
  await text.hover();
  await page.getByRole("heading", {name: "Saved by this fleet"}).hover();
  await expect(tooltip).toHaveCount(0);
  await date.focus();
  await expect(tooltip).toHaveText(/^Updated Dec/);
  await page.keyboard.press("Tab");
  await expect(tooltip).toHaveCount(0);
}

// Value: protects=the standalone design reference uses the dashboard's date and single sharing control;
// fails_when=the bundled preview keeps older controls or omits focus details; why_new=the app probe loads no preview;
// seam=local sample data; no_claim=live permissions or timestamps.
test("the preview uses one sharing switch and consistent local record dates", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width: 320, height: 840});
  const url = new URL("../../../../../docs/human_app.html", import.meta.url);
  await page.goto(`${url.href}#conversation`);
  await page.locator("#fleet-more").click();
  await page.getByRole("menuitem", {name: "Saved memories"}).click();
  const dialog = page.getByRole("dialog", {name: "Saved memories"});
  await expect(dialog.getByRole("switch")).toHaveCount(1);
  const date = dialog.locator("time").first();
  await expect(date).toHaveText("Nov 25, 2026");
  await date.focus();
  const tip = page.getByRole("tooltip");
  await expect(tip).toHaveText("Updated Nov 25, 2026, 09:15 AM");
  expect(await tip.evaluate(element => {
    const box = element.getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight;
  })).toBe(true);
  await page.keyboard.press("Escape");
  await expect(tip).toHaveCount(0);
  const sharing = dialog.getByRole("switch", {name: "Share memories"});
  await sharing.click();
  await expect(dialog.getByText("Shared by other fleets")).toHaveCount(0);
  await sharing.press("Space");
  await expect(dialog.getByText("Shared by other fleets")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  for (const [view, expected] of [["team", "Nov 8, 2026"], ["security", "Nov 4, 2026"], ["usage", "Nov 1, 2026"]] as const) {
    await page.goto(`${url.href}#${view}`);
    const record = page.locator("time.record-date").filter({hasText: expected}).first();
    await expect(record).toBeVisible();
    if (!isMobile) {
      await record.hover();
      await expect(tip).toContainText(expected);
    }
  }
});
