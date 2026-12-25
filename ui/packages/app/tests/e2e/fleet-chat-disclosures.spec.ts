import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {FLEET_ID, WORKSPACE} from "../helpers/fleet-fixtures";

const TURN = "0199a801-1000-7000-8000-0000000000d7";
const BODY = "Read the failing regression and check the recorded output before changing any source.";
const CREATED_AT = "2026-12-08T11:44:00.000Z";

test.use({launchOptions: {ignoreDefaultArgs: ["--hide-scrollbars"], args: ["--disable-features=OverlayScrollbar"]}});

test("the Thought chevron keeps the transcript and Summary still throughout the disclosure", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 1440, height: 750});
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.route(`**/workspaces/${WORKSPACE}/fleets/${FLEET_ID}/messages?*`, route =>
    route.fulfill({json: {items: [], next_cursor: null, total: null}}));
  await page.goto(chatProbe + "?restoreChat=1");
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  const base = {turn_id: TURN, fencing_token: "1"};
  const frames = [
    {kind: "turn_received", actor: "steer:fixture-owner", event_type: "chat", message: "Check the release.", created_at: CREATED_AT},
    {kind: "chunk", text_kind: "reasoning", text: BODY, stream_start: true, stream_contiguous: true, stream_seq: 0},
    {kind: "chunk", text_kind: "answer", text: "The check passed.", stream_contiguous: true, stream_seq: 1},
  ];
  for (const frame of frames) expect((await page.request.post(transport, {data: {...base, ...frame}})).ok()).toBe(true);

  const thought = page.getByRole("button", {name: /^Thought/});
  const summary = page.getByRole("complementary", {name: "Summary", exact: true});
  await expect(thought).toBeVisible();
  await expect(summary).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  for (const summaryOpen of [true, false]) {
    if (!summaryOpen) {
      await page.getByRole("button", {name: "Summary", exact: true}).click();
      await expect(summary).toBeHidden();
    }
    await thought.focus();
    for (const expanded of [true, false]) {
      expect(await disclosureShift(thought)).toBeLessThanOrEqual(1);
      await expect(thought).toHaveAttribute("aria-expanded", String(expanded));
      if (expanded) await expect(page.getByText(BODY, {exact: true})).toBeVisible();
      else await expect(page.getByText(BODY, {exact: true})).toHaveCount(0);
    }
  }
});

function disclosureShift(thought: Locator): Promise<number> {
  return thought.evaluate(async button => {
    const viewport = button.closest(".fleet-thread-viewport");
    const panel = viewport?.querySelector(".fleet-summary");
    if (!viewport || !panel) throw new Error("Missing chat or Summary");
    if (viewport.getBoundingClientRect().width <= viewport.clientWidth) throw new Error("Fixture must have a classic scrollbar gutter");
    const read = () => ({thought: button.getBoundingClientRect(), summary: panel.getBoundingClientRect()});
    const start = read();
    let maxShift = 0;
    const end = performance.now() + 300;
    if (!(button instanceof HTMLElement)) throw new Error("Missing the Thought toggle");
    button.click();
    do {
      await new Promise(requestAnimationFrame);
      const sample = read();
      maxShift = Math.max(maxShift, Math.abs(sample.thought.x - start.thought.x),
        Math.abs(sample.thought.y - start.thought.y), Math.abs(sample.summary.x - start.summary.x));
    } while (performance.now() < end);
    return maxShift;
  });
}

test("the desktop Summary toggle stays aligned while opening, closing, and scrolling", async ({page, chatProbe}) => {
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
    const expanded = await toggle.boundingBox();
    await toggle.focus();
    await toggle.press("Enter");
    await expect(summary).toBeHidden();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(toggle).toBeFocused();
    expect(await toggle.boundingBox()).toEqual(expanded);
    await toggle.press("Enter");
    await expect(summary).toBeVisible();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(await toggle.boundingBox()).toEqual(expanded);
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
