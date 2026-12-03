import {expect} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {FLEET_ID} from "@/tests/helpers/fleet-fixtures";

test("configuration rows keep long text and controls reachable with reduced motion", async ({page, chatProbe, isMobile}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  const content = "For each scheduled check, keep the pull request, its build results, the reviewer and the next check in the update.";
  await page.route(`**/fleets/${FLEET_ID}/memories?*`, route => route.fulfill({json: {
    items: [{key: "check-report", content, category: "core", updated_at: "2026-11-24T10:00:00Z", visibility: "fleet", writer_fleet_id: FLEET_ID}],
    total: 1, next_cursor: null,
  }}));
  await page.goto(chatProbe + "?visual=1&state=wake-up");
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
  const label = trigger.locator(".summary-action-label");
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
