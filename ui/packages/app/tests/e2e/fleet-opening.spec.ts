import {expect} from "@playwright/test";
import {test} from "./fixtures/chat-probe";

test("opening a fleet keeps one centered loader until the conversation is ready", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?alignment=1&opening=1");
  const loader = page.getByRole("status", {name: "Loading page", exact: true});
  const guffy = page.locator(".guffy-loader:visible");
  await expect(loader).toBeVisible();
  await expect(guffy).toHaveCount(1);
  await page.evaluate(() => document.fonts.ready);
  const initial = await loader.boundingBox();
  const instance = await guffy.elementHandle();
  const frame = await page.getByRole("main").boundingBox();
  if (!initial || !frame || !instance) throw new Error("Missing fleet loader geometry");
  expect(Math.abs(initial.x + initial.width / 2 - frame.x - frame.width / 2)).toBeLessThanOrEqual(1);
  expect(Math.abs(initial.y + initial.height / 2 - frame.y - frame.height / 2)).toBeLessThanOrEqual(1);

  const advance = page.getByRole("button", {name: "Advance opening"});
  await advance.click();
  await expect(page.locator("[data-fleet-workspace]")).toBeVisible();
  await expect(guffy).toHaveCount(1);
  expect(await guffy.evaluate((node, previous) => node === previous, instance)).toBe(true);
  expect(await loader.boundingBox()).toEqual(initial);

  await advance.click();
  await expect(page.getByRole("log", {name: "Chat"})).toBeVisible();
  await expect(page.getByRole("form", {name: "Chat composer"})).toBeVisible();
  await expect(loader).toBeHidden();
  await expect(guffy).toHaveCount(0);
});

test("a slow stream keeps the same messages, Summary and draft in place", async ({page, chatProbe}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.clock.install();
  await page.goto(chatProbe + "?alignment=1&connecting=1");
  const cue = page.getByTestId("fleet-chat-header");
  const log = page.getByRole("log", {name: "Chat"});
  const input = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  const summary = page.getByRole("complementary", {name: "Summary", exact: true});
  await expect(page.getByRole("button", {name: "Connect stream"})).toBeVisible();
  await page.clock.fastForward(500);
  await expect(cue).toHaveCount(0);
  await expect(log).not.toBeEmpty();
  await expect(page.locator(".guffy-loader:visible")).toHaveCount(0);
  await input.fill("Keep this draft");
  const geometry = () => Promise.all([log.boundingBox(), input.boundingBox(), summary.boundingBox()]);
  const before = await geometry();
  await page.getByRole("button", {name: "Connect stream"}).click();
  await expect(page.getByRole("button", {name: "Connect stream"})).toBeHidden();
  await expect(cue).toHaveCount(0);
  expect(await geometry()).toEqual(before);
  await expect(input).toHaveValue("Keep this draft");
});

test("only an empty chat waits visibly, centered within the log", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?alignment=1&connecting=1&emptyChat=1");
  const cue = page.getByTestId("fleet-chat-header");
  await expect(cue).toHaveText("Loading conversation…");
  const bounds = await page.getByRole("log", {name: "Chat"}).boundingBox();
  const mark = await cue.boundingBox();
  if (!bounds || !mark) throw new Error("Missing empty chat geometry");
  expect(Math.abs(mark.x + mark.width / 2 - bounds.x - bounds.width / 2)).toBeLessThanOrEqual(1);
  expect(Math.abs(mark.y + mark.height / 2 - bounds.y - bounds.height / 2)).toBeLessThanOrEqual(1);
  await page.getByRole("button", {name: "Connect stream"}).click();
  await expect(cue).toHaveCount(0);
  await expect(page.getByText("Live", {exact: true})).toHaveCount(0);
});
