import { expect, type Locator, type Page } from "@playwright/test";
import { detail } from "@/tests/helpers/task-reads";
import { test } from "./fixtures/chat-probe";
import { conversation, invitation, taskRevision, turnId } from "./fixtures/fleet-tool-conversation";
import { frames } from "./fixtures/turn-frames";

// Keep timings as evidence. Gate on the work performed rather than CI clock speed.
test("task revisions and a streamed follow-up leave unrelated tool history intact", async ({page, chatProbe}, info) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize({width: 1440, height: 1000});
  let current = taskRevision(1);
  let historyReads = 0;
  await page.route("**/fleets/*/messages?*", route => {
    historyReads++;
    return route.fulfill({json: {items: [...conversation].reverse(), next_cursor: null, total: null}});
  });
  await page.route("**/durable_tasks**", route => {
    const list = new URL(route.request().url()).pathname.endsWith("/durable_tasks");
    return route.fulfill({json: list ? {items: [current], next_cursor: null} : detail(current),
      headers: {etag: `"${String(current.resource_version).padStart(64, "0")}"`}});
  });
  await page.goto(chatProbe + "?restoreChat=1");
  const log = page.getByRole("log", {name: "Chat"});
  const replies = log.locator('[data-role="assistant"]');
  const {api, calls} = await inspectHistory(log, replies, current.title);
  const history = await replies.elementHandles();
  const samples: number[] = [];
  for (let version = 2; version <= 9; version++) {
    current = taskRevision(version);
    const timing = await measureTaskUpdate(log, current);
    expect(timing.mutations).toBe(0);
    samples.push(timing.elapsed);
  }
  await streamFollowup(page, chatProbe, replies);
  await expect(api).toContainText('"passed":24');
  expect(await Promise.all(history.map(handle => handle.evaluate(row => row.isConnected)))).toEqual(history.map(() => true));
  const transcript = await log.innerHTML();
  for (const field of [invitation.link, invitation.id, "authorization:", "api_key", "Bearer "]) expect(transcript).not.toContain(field);
  expect(historyReads).toBe(1);
  expect(errors).toEqual([]);
  await info.attach("task-refresh", {body: JSON.stringify({turns: history.length, calls: calls.length, postToTaskDomMs: samples}),
    contentType: "application/json"});
});

async function inspectHistory(log: Locator, replies: Locator, title: string) {
  await expect(log.locator('[data-role="user"]')).toHaveCount(9);
  await expect(replies).toHaveCount(9);
  await expect(replies).toContainText([
    "sign requests to releases.example.test", "review-model", "24 passing tests",
    "IANA reserves example.com", "I started a task", "The background verifier is running.",
    "gpt-4.1 is now in the model catalogue", "gpt-4.1 (openai)", "The invitation was sent.",
  ]);
  await expect(log.locator("[data-task-card]")).toContainText(title);
  await expect(log.getByRole("table")).toHaveCount(1);
  const groups = log.getByRole("button", {name: /^Tool activity:/});
  await expect(groups).toHaveCount(4);
  for (const group of await groups.all()) await group.click();
  const calls = conversation.flatMap(turn => turn.tool_calls?.calls ?? []);
  await expect(log.locator("li[data-tool]")).toHaveCount(calls.length);
  for (const {name} of calls) await expect(log.locator(`li[data-tool="${name}"]`)).toHaveCount(1);
  const api = log.locator('li[data-tool="http_request"]');
  await api.getByRole("button").first().click();
  await expect(api).toContainText('"passed":24');
  const background = log.locator('li[data-tool="manage_process"]');
  await background.getByRole("button").first().click();
  await expect(background).toContainText("Checking callback 2 of 3");
  return {api, calls};
}

function measureTaskUpdate(log: Locator, current: ReturnType<typeof taskRevision>) {
  return log.evaluate(async (node, task) => {
    const card = node.querySelector("[data-task-card]");
    if (!card) throw new Error("Missing task card");
    const visible = Promise.withResolvers<number>();
    const changes = new MutationObserver(() => {
      if (card.textContent?.includes(task.title)) visible.resolve(performance.now());
    });
    changes.observe(card, {subtree: true, characterData: true, childList: true});
    let mutations = 0;
    const unrelated = new MutationObserver(records => {mutations += records.length;});
    for (const row of node.querySelectorAll('[data-role="assistant"]')) {
      if (!row.contains(card)) unrelated.observe(row, {subtree: true, characterData: true, childList: true});
    }
    const start = performance.now();
    const response = await fetch("/fixture/conversation/frames", {method: "POST", body: JSON.stringify({
      kind: "durable_task_changed", durable_task_id: task.id, resource_version: task.resource_version,
    })});
    if (!response.ok) throw new Error("Failed to publish task update");
    const elapsed = (await visible.promise) - start;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    mutations += unrelated.takeRecords().length;
    unrelated.disconnect();
    changes.disconnect();
    return {elapsed, mutations};
  }, current);
}

async function streamFollowup(page: Page, chatProbe: string, replies: Locator) {
  const send = await frames(page, chatProbe, turnId(10));
  await send("turn_received", {actor: "steer:fixture-owner", event_type: "chat", message: "Summarize the release checks",
    created_at: "2026-11-04T03:40:00Z"});
  await send("chunk", {text_kind: "reasoning", text: "Reading results", stream_start: true, stream_seq: 0, stream_contiguous: true});
  await expect(replies.last()).toContainText("Reading results");
  const chunks = ["The release ", "API passed ", "**24 checks**. ", "The verifier ", "is still running."];
  for (const [index, text] of chunks.entries()) {
    await send("chunk", {text_kind: "answer", text, stream_seq: index + 1, stream_contiguous: true});
  }
  await expect(replies).toHaveCount(10);
  await expect(replies.last()).toContainText("The release API passed 24 checks. The verifier is still running.");
  await expect(replies.last().locator("strong")).toHaveText("24 checks");
}
