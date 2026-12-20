import { expect, type Locator, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { checkCompaction, checkProviderFailure, checkStartAndThinking } from "./fixtures/conversation-parity";
import { FLEET_ID, WORKSPACE } from "../helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";

const prototype = new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href;
const at = "2026-12-08T11:44:00.000Z";
const turn = "0199a801-1000-7000-8000-0000000000d7";
const request = "Compare the restored Linkwarden workspace, then rerun the title regression for pull request #11.";
const answer = "The title regression passed on the latest pull request head.";
const row = {...SCHEDULE_TURN, turn_id: turn, fleet_id: FLEET_ID, workspace_id: WORKSPACE,
  created_at: at, updated_at: at, event_type: "chat", actor: "steer:fixture-owner", request_json: JSON.stringify({message: request}),
  response_text: answer, tool_calls: null, status: "processed"};

async function theme(page: Page, value: string) {
  await page.evaluate(async mode => {document.documentElement.dataset.theme = mode; await document.fonts.ready;}, value);
}

// A chat row can start on a fractional pixel. Strip the surrounding canvas only;
// any missing or changed sprite pixel still breaks this live/reference comparison.
async function spritePixels(sprite: Locator) {
  const png = await sprite.screenshot({scale: "css", animations: "disabled"});
  return sprite.page().evaluate(async encoded => {
    const image = new Image();
    image.src = "data:image/png;base64," + encoded;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext("2d")!;
    context.drawImage(image, 0, 0);
    const pixels = new Uint32Array(context.getImageData(0, 0, image.width, image.height).data.buffer);
    const rows = Array.from({length: image.height}, (_, y) => pixels.slice(y * image.width, (y + 1) * image.width))
      .filter(row => row.some(pixel => pixel !== pixels[0]));
    const left = Math.min(...rows.map(row => row.findIndex(pixel => pixel !== pixels[0])));
    const right = Math.max(...rows.map(row => row.findLastIndex(pixel => pixel !== pixels[0])));
    return rows.map(row => Array.from(row.slice(left, right + 1)));
  }, png.toString("base64"));
}

async function frames(page: Page, chatProbe: string) {
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  return async (kind: string, data: object) => {
    const res = await page.request.post(transport, {data: {kind, turn_id: turn, fencing_token: "1", ...data}});
    expect(res.ok()).toBe(true);
    expect((await res.json()).readers).toBeGreaterThan(0);
  };
}

function senderLayout(header: Locator) {
  return header.evaluate(node => {
    const rect = node.getBoundingClientRect();
    const label = node.querySelector("strong, .truncate")!;
    const style = getComputedStyle(label);
    const box = label.getBoundingClientRect();
    return {left: box.left - rect.left, top: box.top - rect.top, height: box.height,
      fontSize: style.fontSize, weight: style.fontWeight, color: style.color};
  });
}

// Keep screenshot text rasterization independent of the runner's display settings.
test.use({
  deviceScaleFactor: 1,
  locale: "en-US",
  timezoneId: "UTC",
  launchOptions: {args: ["--disable-lcd-text", "--font-render-hinting=none"]},
});
for (const mode of ["light", "dark"]) test(`a routed Fleet run matches the ${mode} prototype through settlement`, async ({page, chatProbe, isMobile}) => {
  const ref = await page.context().newPage();
  const viewport = isMobile ? {width: 390, height: 844} : {width: 1440, height: 1000};
  for (const surface of [page, ref]) {
    await surface.setViewportSize(viewport);
    await surface.emulateMedia({reducedMotion: "reduce"});
    await surface.clock.setFixedTime(new Date(at));
  }
  let complete = false;
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: complete ? [row] : [], next_cursor: null, total: null}}));
  await page.route("**/fleets/*/turns/" + turn, route => route.fulfill({json: complete ? row : {...row, status: "received", response_text: null}}));
  await Promise.all([page.goto(chatProbe + "?restoreChat=1"), ref.goto(prototype)]);
  await Promise.all([theme(page, mode), theme(ref, mode)]);
  await ref.locator(".fleet-example-group > summary").filter({hasText: "Chat states"}).press("Enter");
  const send = await frames(page, chatProbe);
  const sample = (state: string) => ref.locator(`[data-embedded-case="chat-${state}"] .assistant-turn`);
  const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
  const sprite = reply.locator(".chat-mini-guffy");
  const draft = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  await draft.fill("A draft kept through the entire run.");
  const start = {actor: row.actor, event_type: "chat", message: request, created_at: at};
  await send("turn_admitted", start);
  const sampleCue = sample("queued").locator(".review-live-cue");
  const cue = reply.getByRole("status", {name: "Waiting to start"});
  await expect(cue).toHaveText(await sampleCue.innerText());
  for (const property of ["font-size", "line-height", "color"])
    await expect(cue).toHaveCSS(property, await sampleCue.evaluate((node, key) => getComputedStyle(node).getPropertyValue(key), property));
  expect(await senderLayout(reply.getByTestId("chat-message-header"))).toEqual(await senderLayout(sample("queued").locator(".message-meta")));
  await expect(page.getByRole("region", {name: "Progress", exact: true})).toContainText("Waiting to start");
  await expect(sprite).toHaveAttribute("data-motion", "queue");
  await expect(sprite).toHaveCSS("height", "24px");
  await expect(sprite).toHaveCSS("width", "24px");
  await send("turn_received", start);
  await expect(reply).toContainText("Run started");
  await send("tool_call_started", {name: "run_command", call_id: "1", args_redacted: {command_line: "pnpm test -- title-regression"}});
  await expect(sprite).toHaveAttribute("data-motion", "active");
  await expect(reply).toContainText("pnpm test -- title-regression");
  await expect(page.getByRole("region", {name: "Progress", exact: true})).toContainText("Running command");
  await expect(reply).toHaveScreenshot(`active-${mode}.png`, {animations: "disabled", scale: "css"});
  for (const surface of [page, ref]) await surface.emulateMedia({reducedMotion: "no-preference"});
  const timing = (target: Locator) => target.evaluate(node => {
    const animation = node.getAnimations({subtree: true}).find(item => item instanceof CSSAnimation && item.animationName.includes("nod"));
    const timing = animation?.effect?.getTiming();
    return timing && [timing.duration, timing.iterations, timing.easing];
  });
  const referenceTiming = await timing(sample("active").locator(".review-mini-guffy"));
  expect(referenceTiming).toBeTruthy();
  expect(await timing(sprite)).toEqual(referenceTiming);
  for (const surface of [page, ref]) await surface.emulateMedia({reducedMotion: "reduce"});
  const artwork = await sprite.elementHandle();
  await send("tool_call_completed", {name: "run_command", call_id: "1", status: "succeeded", ms: 450, exit_code: 0});
  const split = answer.indexOf("latest");
  await send("chunk", {text_kind: "answer", text: answer.slice(0, split), stream_start: true, stream_contiguous: true, stream_seq: 0});
  await expect(reply).toContainText(answer.slice(0, split).trim());
  await send("chunk", {text_kind: "answer", text: answer.slice(split), stream_contiguous: true, stream_seq: 1});
  await expect(reply).toContainText(answer);
  await expect(reply.locator(".fleet-text-suffix")).toHaveCount(1);
  await expect(reply.locator(".fleet-text-suffix")).toHaveText(answer.slice(split));
  await expect(sprite).toHaveAttribute("data-motion", "writing");
  complete = true;
  await send("turn_complete", {...row, final_reply: answer, pending_approvals: 0, fleet_status: "active"});
  await expect(sprite).toHaveAttribute("data-motion", "still");
  expect(await artwork!.evaluate(node => node.isConnected)).toBe(true);
  const referenceSprite = sample("settled").locator(".review-mini-guffy");
  await expect(referenceSprite).toHaveCSS("width", "24px");
  for (const target of [sprite, referenceSprite]) {
    await expect(target).toBeVisible();
    expect(await target.evaluate(node => node.getAnimations({subtree: true}).length)).toBe(0);
  }
  const referencePixels = await spritePixels(referenceSprite);
  expect(referencePixels.length).toBeGreaterThan(18);
  expect(await spritePixels(sprite)).toEqual(referencePixels);
  await expect(reply).toHaveScreenshot(`completed-${mode}.png`, {animations: "disabled", scale: "css"});
  await expect(page.getByRole("region", {name: "Result", exact: true})).toBeVisible();
  await expect(draft).toHaveValue("A draft kept through the entire run.");
  await page.reload();
  await expect(reply).toContainText(answer);
  await expect(page.getByRole("region", {name: "Result", exact: true})).toContainText("Reply ready for review");
  await ref.close();
});

for (const mode of ["light", "dark"]) test(`starting, thinking and provider interruption match the ${mode} prototype`, async ({page, chatProbe, isMobile}) => {
  const ref = await page.context().newPage();
  const failed = {...row, status: "fleet_error", response_text: "", failure_label: "transport_loss",
    failure_detail: "the connection to the model provider was lost mid-turn"};
  let complete = false;
  const posted: string[] = [];
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: complete ? [failed] : [], next_cursor: null, total: null}}));
  await page.route("**/fleets/*/turns/" + turn, route => route.fulfill({json: complete ? failed : {...row, status: "received", response_text: null}}));
  await page.route("**/fleets/*/messages", route => {
    posted.push(route.request().postDataJSON().message);
    return route.fulfill({status: 202, json: {turn_id: "0199a801-1000-7000-8000-0000000000d8", status: "accepted", disposition: "started", replayed: false}});
  });
  for (const surface of [page, ref]) {
    await surface.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1440, height: 1000});
    await surface.clock.setFixedTime(new Date(at));
    await surface.emulateMedia({reducedMotion: "no-preference"});
  }
  await Promise.all([page.goto(chatProbe + "?restoreChat=1"), ref.goto(prototype)]);
  await Promise.all([theme(page, mode), theme(ref, mode)]);
  await ref.locator(".fleet-example-group > summary").filter({hasText: "Chat states"}).press("Enter");
  const sample = ref.locator('[data-embedded-case="chat-running"]');
  const send = await frames(page, chatProbe);
  const chat = page.getByRole("log", {name: "Chat"});
  const reply = chat.locator('[data-role="assistant"]').last();
  const draft = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  await draft.fill("Save this draft.");
  await send("turn_received", {actor: row.actor, event_type: "chat", message: request, created_at: at});
  const progress = page.getByRole("region", {name: "Progress", exact: true});
  await checkStartAndThinking(reply, sample, progress, send, at, mode);
  const compaction = await checkCompaction(reply, progress, send);
  complete = true;
  await send("turn_complete", {...failed, final_reply: "", pending_approvals: 0, fleet_status: "active"});
  const failure = reply.locator(".fleet-failure-context");
  await expect(failure).toBeVisible();
  await send("context_progress", {generation: 3, state: "summarizing"});
  await expect(compaction).toHaveCount(0);
  await expect(progress).toHaveCount(0);
  await expect(page.getByRole("region", {name: "Needs attention"})).toContainText("Review the interrupted run");
  await checkProviderFailure(failure, ref, isMobile, mode);
  await failure.getByText("Technical details").press("Enter");
  await expect(failure.getByText(failed.failure_detail)).toBeVisible();
  expect(posted).toEqual([]);
  await failure.getByRole("button", {name: "Retry request"}).press("Enter");
  await expect.poll(() => posted).toEqual([request]);
  await expect(draft).toHaveValue("Save this draft.");
  await expect(chat.getByRole("heading", {name: "The model connection dropped"})).toBeVisible();
  await ref.close();
});

test("sidebar selection stays current when the pink ring ends and respects reduced motion", async ({page, chatProbe, isMobile}) => {
  await page.goto(chatProbe + "?restoreChat=1");
  const menu = page.getByRole("button", {name: "Open navigation", exact: true});
  if (isMobile) await menu.click();
  const row = page.getByRole("link", {name: "Restore and verify", exact: true}).filter({visible: true});
  const light = row.locator(".fleet-light");
  await expect(row).toHaveAttribute("aria-current", "page");
  const ring = () => light.evaluate(dot => getComputedStyle(dot, "::after").animationName);
  await page.emulateMedia({reducedMotion: "reduce"});
  await row.press("Enter");
  if (isMobile) await menu.click();
  await expect.poll(ring).toBe("none");
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect.poll(ring).toBe("none");
  await row.press("Enter");
  if (isMobile) {
    await menu.click();
  } else {
    await expect.poll(ring).toBe("fleet-selection-ring");
    await expect(row).toBeFocused();
    const appearance = (marker: Locator) => marker.evaluate(node => {
      const style = getComputedStyle(node, "::after");
      return [style.borderTopColor, style.borderTopWidth, style.animationDuration, style.animationIterationCount];
    });
    const selected = await appearance(light);
    const reference = await page.context().newPage();
    await reference.goto(prototype);
    const referenceRow = reference.locator('.fleet-row[data-view="linkwarden-restore"]');
    await referenceRow.click();
    expect(selected).toEqual(await appearance(referenceRow.locator(".fleet-light")));
    await reference.close();
  }
  await expect.poll(ring).toBe("none");
  await expect(row).toHaveAttribute("aria-current", "page");
});

test("the operator’s accepted message shows confirmed work, keeps a partial answer on stop and updates Summary", async ({page, chatProbe}) => {
  const stopped = {...row, status: "cancelled", response_text: "The saved title matched."};
  let complete = false;
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: complete ? [stopped] : [], next_cursor: null, total: null}}));
  await page.route("**/fleets/*/messages", route => route.fulfill({status: 202, json: {turn_id: turn, status: "accepted", disposition: "started", replayed: false}}));
  await page.route("**/fleets/*/turns/" + turn, route => route.fulfill({json: complete ? stopped : {...row, status: "received", response_text: null}}));
  await page.goto(chatProbe + "?restoreChat=1");
  const send = await frames(page, chatProbe);
  const input = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
  await input.fill(request);
  await Promise.all([page.waitForResponse(res => res.request().method() === "POST" && res.url().endsWith("/messages")), input.press("Enter")]);
  const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
  const sprite = reply.locator(".chat-mini-guffy");
  const start = {actor: row.actor, event_type: "chat", message: request, created_at: at};
  await send("turn_admitted", start);
  await expect(reply).toContainText("Waiting to start");
  await send("turn_received", start);
  await expect(reply).toContainText("Run started");
  await send("context_progress", {generation: 1, state: "summarizing"});
  await expect(sprite).toHaveAttribute("data-motion", "context");
  await send("context_progress", {generation: 1, state: "resuming"});
  await send("tool_call_started", {name: "run_command", call_id: "1", args_redacted: {command_line: "pnpm test -- title-regression"}});
  await expect(sprite).toHaveAttribute("data-motion", "active");
  await expect(reply).not.toContainText("Continuing…");
  await send("chunk", {text_kind: "answer", text: stopped.response_text, stream_start: true, stream_contiguous: true, stream_seq: 0});
  await expect(reply).toContainText(stopped.response_text);
  complete = true;
  await send("turn_complete", {...stopped, final_reply: stopped.response_text, pending_approvals: 0, fleet_status: "active"});
  await expect(sprite).toHaveAttribute("data-motion", "still");
  await expect(reply).toContainText(stopped.response_text);
  await expect(reply).toContainText("Stopped.");
  await expect(page.getByRole("region", {name: "Progress", exact: true})).toContainText("Run stopped");
});

for (const mode of ["light", "dark"]) test(`reconnection requires fresh tool evidence and a failure stays actionable in ${mode}`, async ({page, chatProbe, isMobile}) => {
  await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1440, height: 1000});
  await page.clock.setFixedTime(new Date(at));
  await page.emulateMedia({reducedMotion: "reduce"});
  const cause = "The test runner stopped responding";
  const failed = {...row, status: "fleet_error", response_text: "", failure_label: "transport_loss", failure_detail: cause};
  let complete = false;
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: complete ? [failed] : [], next_cursor: null, total: null}}));
  await page.route("**/fleets/*/turns/" + turn, route => route.fulfill({json: complete ? failed : {...row, status: "received", response_text: null}}));
  await page.goto(chatProbe + "?restoreChat=1");
  await theme(page, mode);
  const send = await frames(page, chatProbe);
  const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]').last();
  const sprite = reply.locator(".chat-mini-guffy");
  await send("turn_received", {actor: row.actor, event_type: "chat", message: request, created_at: at});
  const steps = [{step: "Compare workspace", status: "completed"}, {step: "Re-run the title regression", status: "in_progress"}];
  await send("tool_call_started", {name: "update_plan", call_id: "plan", args_redacted: {plan: steps}});
  await send("tool_call_completed", {name: "update_plan", call_id: "plan", status: "succeeded", ms: 10});
  const action = {name: "run_command", call_id: "title"};
  await send("tool_call_started", {...action, args_redacted: {command_line: "pnpm test -- title-regression"}});
  await expect(reply.getByRole("button", {name: /Tool activity:/})).toContainText(steps[1]!.step);
  const progress = page.getByRole("region", {name: "Progress", exact: true});
  await expect(progress).toContainText("1 of 2 steps complete");
  const artwork = await sprite.elementHandle();
  await page.request.delete(chatProbe + "/fixture/conversation/frames");
  await expect(sprite).toHaveAttribute("data-motion", "still");
  await expect(reply).toContainText("Waiting for the next update", {timeout: 12000});
  await expect(progress).toContainText("Last confirmed progress");
  await send("tool_call_progress", {...action, elapsed_ms: 600});
  await expect(sprite).toHaveAttribute("data-motion", "active");
  expect(await artwork!.evaluate(node => node.isConnected)).toBe(true);
  await send("tool_call_completed", {...action, status: "failed", ms: 920, exit_code: 1});
  complete = true;
  await send("turn_complete", {...failed, final_reply: "", pending_approvals: 0, fleet_status: "active"});
  const failure = reply.locator(".fleet-failure-context");
  const ref = await page.context().newPage();
  await ref.setViewportSize(page.viewportSize()!);
  await ref.emulateMedia({reducedMotion: "reduce"});
  await ref.goto(prototype.replace("linkwarden-restore", "chat-failure"));
  await theme(ref, mode);
  const preview = ref.locator(".review-failure").first();
  await expect(preview).toBeVisible();
  for (const card of [preview, failure]) {
    await expect(card.getByRole("heading", {level: 2, name: cause})).toBeVisible();
    await expect(card.getByText("Failed: running command · pnpm test -- title-regression")).toBeVisible();
    await expect(card.getByText("Resend the original request to try again.")).toBeVisible();
    await expect(card.getByRole("button", {name: "Retry request"})).toBeEnabled();
    const details = card.getByText("Technical details", {exact: true});
    await details.press("Enter");
    await expect(card.getByText("Reason: transport_loss")).toBeVisible();
    await details.press("Enter");
    await expect(card.getByText("Reason: transport_loss")).toBeHidden();
  }
  const frame = (card: Locator) => card.evaluate(node => {
    const {borderInlineStartWidth, borderInlineStartColor, paddingBlockStart, paddingInlineStart} = getComputedStyle(node);
    const heading = getComputedStyle(node.querySelector("h2")!);
    const copy = getComputedStyle(node.querySelector("p")!);
    return {borderInlineStartWidth, borderInlineStartColor, paddingBlockStart, paddingInlineStart,
      heading: [heading.fontSize, heading.lineHeight], copy: [copy.fontSize, copy.lineHeight]};
  });
  expect(await frame(failure)).toEqual(await frame(preview));
  await expect(sprite).toHaveAttribute("data-motion", "still");
  await expect(page.getByRole("region", {name: "Needs attention"})).toBeVisible();
  await expect(failure).toHaveScreenshot(`failed-${mode}.png`, {animations: "disabled", scale: "css"});
});
