import { expect, type Locator, type Page } from "@playwright/test";
import { frames } from "./fixtures/turn-frames";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, WORKSPACE } from "../helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";

type Sample = {top: number; opacity: string; footer: number; visible: boolean};

const turn = "0199a801-1000-7000-8000-0000000000d7";
const answer = "The title regression passed.";
const row = {...SCHEDULE_TURN, turn_id: turn, fleet_id: FLEET_ID, workspace_id: WORKSPACE,
  event_type: "chat", actor: "steer:fixture-owner", response_text: answer, tool_calls: null, status: "processed"};

/** A scrollTop trace alone misses a message displaced by the previous turn's spacer. */
function trackSend(viewport: Locator) {
  return viewport.evaluateHandle(node => {
    const samples: Sample[] = [];
    const frame = () => {
      const sent = node.querySelectorAll('[data-role="user"]')[1];
      const footer = node.querySelector('[data-testid="fleet-chat-footer"]')?.getBoundingClientRect();
      if (sent || samples.length) samples.push({
        top: sent ? Math.round(sent.getBoundingClientRect().top - node.getBoundingClientRect().top) : Infinity,
        opacity: sent ? getComputedStyle(sent).opacity : "missing",
        footer: Math.round(footer?.top ?? NaN),
        visible: !!sent && !!footer && sent.getBoundingClientRect().bottom <= footer.top + 1,
      });
      id = requestAnimationFrame(frame);
    };
    let id = requestAnimationFrame(frame);
    return async () => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      cancelAnimationFrame(id);
      return samples;
    };
  });
}

function expectPinned(viewport: Locator) {
  return expect.poll(() => viewport.evaluate(node => {
    const sent = node.querySelector('[data-aui-top-anchor-user]');
    return sent ? Math.abs(sent.getBoundingClientRect().top - node.getBoundingClientRect().top) : Infinity;
  })).toBeLessThanOrEqual(1);
}

for (const immediate of [false, true]) test.describe(immediate ? "Immediate acceptance" : "Delayed acceptance", () => {
  test("a second send stays visible through admission and settles in one upward movement", async ({page, chatProbe, isMobile}, info) => {
    await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1612, height: 816});
    const created_at = new Date().toISOString();
    const previous = {...row, created_at, updated_at: created_at, turn_id: turn.slice(0, -1) + "6",
      request_json: JSON.stringify({message: "Howdy"}), response_text: "How can I help?"};
    const next = {...row, created_at, updated_at: created_at, request_json: JSON.stringify({message: "hey"})};
    let complete = false;
    const ack = Promise.withResolvers<void>();
    await page.route("**/fleets/*/messages?*", route =>
      route.fulfill({json: {items: complete ? [next, previous] : [previous], next_cursor: null, total: null}}));
    await page.route("**/fleets/*/messages", async route => {
      if (!immediate) await ack.promise;
      await route.fulfill({status: 202, json: {turn_id: turn, status: "accepted", disposition: "started", replayed: false}});
    });
    await page.route("**/fleets/*/turns/" + turn, route =>
      route.fulfill({json: complete ? next : {...next, status: "received", response_text: null}}));
    await page.goto(chatProbe + "?restoreChat=1");
    const send = await frames(page, chatProbe, turn);
    const input = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
    await expect(page.getByText(previous.response_text)).toBeVisible();
    await page.evaluate(async () => { document.documentElement.dataset.theme = "dark"; await document.fonts.ready; });
    await input.fill("hey");
    const viewport = page.locator(".fleet-thread-viewport");
    const track = await trackSend(viewport);
    await Promise.all([
      page.waitForResponse(res => res.request().method() === "POST" && res.url().endsWith("/messages")),
      input.press("Enter").then(async () => { if (!immediate) await expectPinned(viewport); }).finally(ack.resolve),
    ]);
    await send("turn_received", {actor: row.actor, event_type: "chat", message: "hey", created_at});
    await send("chunk", {text_kind: "answer", text: answer, stream_start: true, stream_contiguous: true, stream_seq: 0});
    await expect(viewport.locator('[data-role="assistant"]').last()).toContainText(answer);
    await expectPinned(viewport);
    complete = true;
    await send("turn_complete", {...next, final_reply: answer, pending_approvals: 0, fleet_status: "active"});
    await expect(viewport.locator('[data-settled="true"]').last()).toContainText(answer);
    const samples = await track.evaluate(end => end());
    await info.attach("send-frames", {body: JSON.stringify(samples), contentType: "application/json"});
    await page.screenshot({path: info.outputPath("sent.png"), scale: "css"});
    expectSteadySend(samples);
  });
});

function expectSteadySend(samples: Sample[]) {
  const first = samples[0];
  const last = samples.at(-1);
  if (!first || !last) throw new Error("No send frames captured");
  let visible = false;
  let closest = Infinity;
  for (const sample of samples) {
    closest = Math.min(closest, sample.top);
    expect(sample.top).toBeLessThanOrEqual(closest + 1);
    expect(sample.opacity).toBe("1");
    expect(sample.footer).toBe(first.footer);
    if (visible) expect(sample.visible).toBe(true);
    visible ||= sample.visible;
  }
  expect(last.visible).toBe(true);
  expect(last.top).toBe(12);
}

for (const [connected, label] of [
  [false, "Connect a repository provider"],
  [true, "Manage repository access"],
] as const) {
  for (const draft of [true, false]) {
    test((draft ? "New fleet" : "Summary") + " opens Apps & tools directly for " + label, async ({page, chatProbe, isMobile, context}) => {
      let reads = 0;
      await page.route("**/live/v1/tenants/me/apps/github/repositories?*", route => {
        reads++;
        return route.fulfill({json: {connected, items: [], next_cursor: null}});
      });
      await page.route("**/settings/apps?*", route => route.fulfill({contentType: "text/html", body: "<h1>Apps &amp; tools</h1>"}));
      await page.setViewportSize(isMobile ? {width: 375, height: 812} : {width: 1612, height: 816});
      await page.goto(chatProbe + (draft ? "?newFleet=1" : "?alignment=1&geometry=1&toolCases=linkwarden"));
      if (!draft && isMobile) await page.getByRole("button", {name: "Summary", exact: true}).click();
      const setup = page.getByRole("link", {name: label});
      await expect(setup).toBeVisible();
      const path = "/settings/apps?workspace_id=" + WORKSPACE;
      await expect(setup).toHaveAttribute("href", path);
      await expect(page.getByRole("button", {name: /^(Choose|Add) repositories/})).toHaveCount(0);
      await expect(page.getByRole("dialog", {name: "Choose repositories"})).toHaveCount(0);
      expect(reads).toBe(1);
      await setup.click();
      await expect(page).toHaveURL(chatProbe + path);
      expect(context.pages()).toHaveLength(1);
    });
  }
}

async function stubRepositories(page: Page) {
  const first = Promise.withResolvers<void>();
  const save = Promise.withResolvers<void>();
  let writes = 0;
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", async route => {
    await first.promise;
    await route.fulfill({json: {connected: true, items: [{full_name: "agentsfleet/platform-images", default_branch: "main", private: false}], next_cursor: null}});
  });
  await page.route("**/fleets/*/repositories", async route => {
    if (route.request().method() === "GET") return route.fulfill({json: {items: []}});
    writes++;
    await save.promise;
    await route.fulfill({json: {...route.request().postDataJSON(), id: "0199a801-1000-7000-8000-0000000000e9",
      created_at: "2026-11-24T10:00:00Z", base_branch: null}});
  });
  return {first, save, writes: () => writes};
}

async function openOnFirstFrame(trigger: Locator) {
  const firstPaint = await trigger.evaluateHandle(button => ({ready: new Promise<boolean>(resolve => {
    button.addEventListener("click", () => requestAnimationFrame(() => {
      resolve(!!document.querySelector('[role="dialog"] input[type="search"]') && !!button.getClientRects().length);
    }), {once: true});
  })}));
  await trigger.click();
  expect(await firstPaint.evaluate(frame => frame.ready)).toBe(true);
}

test("Summary opens Add repositories immediately and keeps the actions still through save and reopen", async ({page, chatProbe, isMobile}, info) => {
  const {first, save, writes} = await stubRepositories(page);
  await page.setViewportSize(isMobile ? {width: 375, height: 812} : {width: 1612, height: 816});
  await page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=linkwarden");
  const dialog = page.getByRole("dialog", {name: "Choose repositories"});
  const search = dialog.getByRole("searchbox");
  const item = dialog.getByRole("checkbox", {name: "agentsfleet/platform-images"});
  const input = page.getByRole("textbox");
  await input.fill("Keep this draft");
  if (isMobile) await page.getByRole("button", {name: "Summary", exact: true}).click();
  const trigger = page.getByRole("button", {name: "Add repositories"});
  await trigger.scrollIntoViewIfNeeded();
  await page.evaluate(() => document.fonts.ready);
  const submit = dialog.locator('button[type="submit"]');
  const position = () => Promise.all([dialog, search, submit].map(node => node.boundingBox()));
  await expect(trigger).toBeDisabled();
  await expect(dialog).toHaveCount(0);
  first.resolve();
  await expect(trigger).toBeEnabled();
  await openOnFirstFrame(trigger);
  await expect(search).toBeFocused();
  const start = await position();
  await page.screenshot({path: info.outputPath("loading.png"), scale: "css"});
  await search.fill("platform");
  await expect(item).toBeVisible();
  await expect(submit).toBeDisabled();
  await search.press("ArrowDown");
  await page.keyboard.press("Space");
  await expect(item).toBeChecked();
  await expect(submit).toBeEnabled();
  await expect(submit).toHaveCSS("transition-property", "none");
  await page.screenshot({path: info.outputPath("checked.png"), scale: "css"});
  expect(await position()).toEqual(start);
  await submit.click();
  await expect.poll(writes).toBe(1);
  await expect(dialog.getByText("Saving…")).toBeVisible();
  await expect(submit).toBeDisabled();
  await page.screenshot({path: info.outputPath("saving.png"), scale: "css"});
  expect(await position()).toEqual(start);
  save.resolve();
  await reopenWithoutSaving(page, search, item);
  await expect(input).toHaveValue("Keep this draft");
  expect(writes()).toBe(1);
});

async function reopenWithoutSaving(page: Page, search: Locator, item: Locator) {
  const manage = page.getByRole("button", {name: "Manage repositories and branches"});
  await expect(manage).toBeFocused();
  await manage.press("Enter");
  await expect(search).toBeFocused();
  await expect(item).toBeChecked();
  await item.uncheck();
  await page.keyboard.press("Escape");
  await expect(manage).toBeFocused();
  await manage.click();
  await expect(item).toBeChecked();
  await page.keyboard.press("Escape");
  await expect(manage).toBeFocused();
}

test("two short lines fit below the top inset and a long prompt leaves space for the answer", async ({page, chatProbe}) => {
  for (const lines of [2, 16]) {
    await page.goto(chatProbe + "?scroll=1");
    const input = page.getByRole("textbox");
    await input.fill(Array.from({length: lines}, (_, i) => "Step " + (i + 1)).join("\n"));
    await page.evaluate(() => document.fonts.ready);
    await input.press("Enter");
    const question = page.locator("[data-aui-top-anchor-user]");
    await expect(question).toContainText("Step " + lines);
    // Both sizes finish with a short reply and enough reserved space to pin
    // the question. Wait for the end of that travel, not a passing frame.
    const viewport = page.locator(".fleet-thread-viewport");
    await expect.poll(() => viewport.evaluate(node =>
      Math.abs(node.scrollHeight - node.clientHeight - node.scrollTop))).toBeLessThanOrEqual(1);
    const frame = await viewport.boundingBox();
    const prompt = await question.boundingBox();
    if (!frame || !prompt) throw new Error("Missing question or viewport");
    const top = prompt.y - frame.y;
    if (lines === 2) {
      expect(Math.abs(top)).toBeLessThanOrEqual(1);
    } else {
      expect(top + prompt.height).toBeLessThanOrEqual(100);
      expect(top + prompt.height).toBeGreaterThan(50);
    }
  }
});
