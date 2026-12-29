import { expect, type Locator, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, WORKSPACE } from "../helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";
import { frames } from "./fixtures/turn-frames";
import { NEW_FLEET } from "./fixtures/new-fleet-data";

// Use --workers=1 for comparable timings. Keep raw frame/arrival samples in
// the Playwright report so a change in p95 can be investigated afterwards.
test("420 messages preserve large Markdown history while a new reply streams", async ({page, chatProbe}, info) => {
  const history = page.locator('[role="log"] [data-role]');
  await page.setViewportSize(info.project.name.startsWith("mobile") ? {width: 390, height: 844} : {width: 1440, height: 1000});
  await page.goto(chatProbe + "?scroll=1&large=1");
  const input = page.getByRole("textbox");
  const viewport = page.locator('[data-testid="fleet-thread-root"] [role="presentation"]');
  await expect(input).toBeVisible();
  const idleFrames = await sampleIdleFrames(page);
  const firstRow = await history.first().elementHandle();
  const {initialCount, start} = await page.evaluate(() => {
    const initialCount = document.querySelectorAll('[role="log"] [data-role]').length;
    const start = performance.now();
    for (let i = 0; i < 380; i++) window.dispatchEvent(new Event("fixture:progress"));
    return {initialCount, start};
  });
  await expect(history).toHaveCount(initialCount + 380);
  const scroll = await viewport.evaluate(async (node, started) => {
    const appendMs = performance.now() - started;
    const frames: number[] = [];
    const end = node.scrollHeight - node.clientHeight;
    let previous = 0;
    await new Promise<void>(resolve => {
      function frame(now: number) {
        if (previous) frames.push(now - previous);
        previous = now;
        node.scrollTop = end * (1 - frames.length / 70);
        if (frames.length < 70) requestAnimationFrame(frame);
        else resolve();
      }
      requestAnimationFrame(frame);
    });
    return {appendMs, frames, scrollPx: end};
  }, start);
  const beforeSend = await page.locator('[data-role="assistant"]').count();
  expect(beforeSend).toBe(400);
  const tables = history.locator("table");
  await expect(tables).toHaveCount(beforeSend);
  const historical = await history.evaluateAll(rows => rows.map(node => node.textContent?.length ?? 0).reduce((total, length) => total + length, 0));
  await input.fill("Send a fresh title regression status.");
  await input.press("Enter");
  await expect(page.locator('[data-role="assistant"]')).toHaveCount(beforeSend + 1);
  await expect(page.locator('[data-role="assistant"]').last()).toBeVisible();
  const stream = await page.evaluate(async () => {
    const replies = [...document.querySelectorAll('[data-role="assistant"]')];
    const answer = replies.pop();
    if (!answer) throw new Error("Missing streamed reply");
    let historyMutations = 0;
    const historyObserver = new MutationObserver(records => {historyMutations += records.length;});
    for (const reply of replies) historyObserver.observe(reply, {subtree: true, characterData: true, childList: true});
    const arrivals: number[] = [];
    const frames: number[] = [];
    let previous = 0;
    let first = 0;
    let last = 0;
    let count = 0;
    const started = performance.now();
    const observation = new MutationObserver(() => {
      const visible = answer.textContent?.match(/Streamed evidence/g)?.length ?? 0;
      if (visible === count) return;
      count = visible;
      if (last) arrivals.push(performance.now() - last);
      if (!first) first = performance.now() - started;
      last = performance.now();
    });
    observation.observe(answer, {subtree: true, characterData: true, childList: true});
    const input = setInterval(() => window.dispatchEvent(new Event("fixture:chunk")), 12);
    await new Promise<void>(resolve => {
      function frame(now: number) {
        if (previous) frames.push(now - previous);
        previous = now;
        if (count < 60 && now - started < 18000) requestAnimationFrame(frame);
        else resolve();
      }
      requestAnimationFrame(frame);
    });
    clearInterval(input);
    observation.disconnect();
    historyMutations += historyObserver.takeRecords().length;
    historyObserver.disconnect();
    return {first, arrivals, frames, count, historyMutations};
  });
  expect(stream.count).toBeGreaterThanOrEqual(60);
  expect(await firstRow!.evaluate(node => node.isConnected)).toBe(true);
  expect(scroll.scrollPx).toBeGreaterThan(0);
  // Catch sustained freezes while allowing for the runner's own refresh rate.
  // Attach samples before assertions so a budget failure retains its evidence.
  const frameBudget = freezeBudget(idleFrames);
  const metrics = {rows: initialCount + 380, historicalMarkdownCharacters: historical, frameBudget, idleFrames, scrollP95Ms: p95(scroll.frames), streamP95Ms: p95(stream.frames),
    arrivalGapP95Ms: p95(stream.arrivals), firstChunkDomMs: stream.first, scroll, stream};
  await info.attach("conversation-timing", {body: JSON.stringify(metrics), contentType: "application/json"});
  expect(stream.historyMutations).toBe(0);
  await expect(history).toHaveCount(422);
  await expect(history.locator("table:visible")).toHaveCount(400);
  await expect(tables.last()).toContainText("24 passed");
  expect(metrics.scrollP95Ms).toBeLessThan(frameBudget);
  expect(metrics.streamP95Ms).toBeLessThan(frameBudget);
});

test("a streamed answer after reasoning keeps retry history settled", async ({page, chatProbe}, info) => {
  const id = (n: number) => `0199a801-1000-7000-8000-${String(n).padStart(12, "0")}`;
  const actor = "steer:fixture-owner";
  const rows = Array.from({length: 20}, (_, index) => ({
    ...SCHEDULE_TURN, workspace_id: WORKSPACE, fleet_id: FLEET_ID, actor, event_type: "chat", turn_id: id(index),
    created_at: new Date(Date.UTC(2026, 10, 4, 3, 30, index)).toISOString(),
    request_json: JSON.stringify({message: "Check the release"}), status: index === 0 ? "fleet_error" : "processed",
    response_text: `### Check ${index}\n\n- [x] **Release** verified\n\n| Check | Result |\n| --- | --- |\n| Tests | passed |`,
  }));
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: rows, next_cursor: null, total: null}}));
  await page.addInitScript(markStreamArrivals, {
    key: JSON.stringify(["fleet-retries", WORKSPACE, FLEET_ID, "fixture-owner"]), links: JSON.stringify([[id(0), id(1)]]),
  });
  await page.goto(chatProbe + "?restoreChat=1");
  const notice = page.getByText("Previous attempt stopped — retried and succeeded below");
  await expect(notice).toBeVisible();
  const send = await frames(page, chatProbe, id(rows.length));
  await send("turn_received", {actor, event_type: "chat", message: "Verify again", created_at: "2026-11-04T03:32:00Z"});
  await send("chunk", {text_kind: "reasoning", text: "Checking", stream_start: true, stream_contiguous: true, stream_seq: 0});
  const answer = page.locator('[role="log"] [data-role="assistant"]').last();
  await expect(answer).toContainText("Checking");
  const latencies = await answer.evaluate(async (node, turnId) => {
    const samples: number[] = [];
    for (let sequence = 1; sequence <= 8; sequence++) {
      const visible = Promise.withResolvers<number>();
      const observer = new MutationObserver(() => {
        if (!node.textContent?.includes(`Result ${sequence}.`)) return;
        const received = performance.getEntriesByName("received-" + sequence)[0];
        if (received) visible.resolve(performance.now() - received.startTime);
        else visible.reject(new Error(`Missing arrival time for chunk ${sequence}`));
      });
      observer.observe(node, {subtree: true, childList: true, characterData: true});
      try {
        const response = await fetch("/fixture/conversation/frames", {method: "POST", body: JSON.stringify({
          kind: "chunk", turn_id: turnId, fencing_token: "1", text_kind: "answer",
          text: `Result ${sequence}. `, stream_seq: sequence, stream_contiguous: true,
        })});
        if (!response.ok) throw new Error("Could not send streamed answer");
        const [latency] = await Promise.all([visible.promise, new Promise(resolve => setTimeout(resolve, 250))]);
        samples.push(latency);
      } finally { observer.disconnect(); }
    }
    return samples;
  }, id(rows.length));
  await expect(answer).toContainText("Result 8.");
  await info.attach("event-to-dom-ms", {body: JSON.stringify(latencies), contentType: "application/json"});
  await expect(notice).toBeVisible();
});

function markStreamArrivals(retry?: {key: string; links: string}) {
  if (retry) sessionStorage.setItem(retry.key, retry.links);
  const NativeSource = window.EventSource;
  window.EventSource = class extends NativeSource {
    constructor(url: string | URL, options?: EventSourceInit) {
      super(url, options);
      let sequence = 0;
      this.addEventListener("chunk", () => performance.mark("received-" + sequence++));
    }
  };
}

test("Send shows the message before acceptance and the first answer without a second chunk", async ({page, chatProbe}, info) => {
  const acceptance = Promise.withResolvers<void>();
  await page.route("**/fleets/*/messages", async route => {
    await acceptance.promise;
    await route.continue();
  });
  await page.addInitScript(markStreamArrivals);
  await page.goto(chatProbe + "?restoreChat=1");
  const send = await frames(page, chatProbe, NEW_FLEET.turnId);
  const message = "Check the latest release.";
  const first = "The build passed.";
  const composer = page.getByRole("form", {name: "Chat composer"});
  const log = page.getByRole("log", {name: "Chat"});
  const reply = log.locator('[data-role="assistant"]');
  await composer.getByRole("textbox").fill(message);
  await markReplyUpdates(log, first);
  const receipt = page.waitForResponse(res => res.request().method() === "POST" && res.url().endsWith("/messages"));
  try {
    await composer.getByRole("button", {name: "Send", exact: true}).click();
    await expect(log.getByText(message, {exact: true})).toBeVisible();
  } finally { acceptance.resolve(); }
  expect((await receipt).status()).toBe(202);
  await page.waitForFunction(() => performance.getEntriesByName("af:accepted").length > 0);
  await send("turn_received", {actor: "steer:fixture-owner", event_type: "chat", message, created_at: new Date().toISOString()});
  const working = reply.getByRole("status", {name: "Working", exact: true});
  await expect(working).toBeVisible();
  // Simulate a slow provider. No UI assertion depends on the timer firing on time.
  const injectedDelayMs = 1000;
  await new Promise(resolve => setTimeout(resolve, injectedDelayMs));
  await expect(working).toBeVisible();
  await send("chunk", {text_kind: "answer", text: first, stream_start: true, stream_contiguous: true, stream_seq: 0});
  await expect(reply.getByText(first, {exact: true})).toBeVisible();
  await expect(working).toHaveCount(0);
  const elapsed = await page.evaluate(sendTimings);
  await info.attach("send-to-answer", {body: JSON.stringify({injectedDelayMs, ...elapsed}), contentType: "application/json"});
  const order = [0, ...Object.values(elapsed)];
  expect(order).toEqual([...order].sort((a, b) => a - b));
  await send("chunk", {text_kind: "answer", text: " Tests passed.", stream_contiguous: true, stream_seq: 1});
  await expect(reply).toContainText(first + " Tests passed.");
  await expect(log.locator('[data-role="user"]')).toHaveCount(1);
});

function sendTimings() {
  function at(name: string) {
    const mark = performance.getEntriesByName(name, "mark")[0];
    if (!mark) throw new Error("Missing timing mark " + name);
    return mark.startTime;
  }
  const start = at("af:send");
  return {optimisticMs: at("optimistic") - start, acceptedMs: at("af:accepted") - start,
    firstFrameMs: at("af:first-frame") - start, workingMs: at("working") - start,
    firstAnswerFrameMs: at("received-0") - start, firstAnswerDispatchMs: at("af:first-answer") - start,
    firstAnswerDomMs: at("first-answer") - start};
}

function markReplyUpdates(log: Locator, first: string) {
  return log.evaluate((node, text) => {
    const observer = new MutationObserver(() => {
      const reply = node.querySelector('[data-role="assistant"]');
      if (node.querySelector('[data-role="user"]') && !performance.getEntriesByName("optimistic").length) performance.mark("optimistic");
      if (reply?.textContent?.includes("Working") && !performance.getEntriesByName("working").length) performance.mark("working");
      if (reply?.textContent?.includes(text)) {
        performance.mark("first-answer");
        observer.disconnect();
      }
    });
    observer.observe(node, {subtree: true, childList: true, characterData: true});
  }, first);
}

// Synthetic launch review. Measure the renderer from each chunk to its visible
// text, independently of network latency and the stream decoder's batching.
for (const {calls, open, chunks} of [{calls: 19, open: true, chunks: 80}, {calls: 95, open: false, chunks: 70}]) {
  test(`streaming leaves ${calls} ${open ? "expanded" : "collapsed"} tool calls and earlier messages untouched`, async ({page, chatProbe}, info) => {
    await page.goto(chatProbe + "?scroll=1&tools=" + (open ? "single" : "many"));
    const replies = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]');
    await expect(replies).toHaveCount(20);
    const idleFrames = await sampleIdleFrames(page);
    const input = page.getByRole("textbox");
    await input.fill("Review the launch page.");
    await input.press("Enter");
    await expect(replies).toHaveCount(21);
    const answer = replies.last();
    const group = answer.getByRole("button", {name: /^Tool activity:/});
    await expect(group).toBeVisible();
    if (open) await group.click();
    const rows = answer.locator("li[data-tool]");
    await expect(rows).toHaveCount(open ? calls : 0);
    const results = Array.from({length: chunks}, (_, i) => `Check ${i + 1} passed on the launch page.`);
    const evidence = await measureToolStream(answer, results);
    const chunkP95Ms = p95(evidence.samples);
    const budgetMs = freezeBudget(idleFrames);
    await info.attach("tool-stream-timing", {body: JSON.stringify({calls, open, chunks, chunkP95Ms, budgetMs, idleFrames, ...evidence}),
      contentType: "application/json"});
    expect(evidence.mutations).toBe(0);
    expect(evidence.detached).toBe(0);
    await expect(answer.locator("p").filter({hasText: /^Check \d+ passed/})).toHaveText(results);
    await expect(group).toHaveAttribute("aria-expanded", String(open));
    if (!open) await group.click();
    await expect(rows).toHaveCount(calls);
    expect(chunkP95Ms).toBeLessThan(budgetMs);
  });
}

function measureToolStream(answer: Locator, results: string[]) {
  return answer.evaluate(async (node, chunks) => {
    const history = [...document.querySelectorAll('[role="log"] [data-role]')].filter(row => row !== node);
    const activity = node.querySelectorAll('[aria-label="Work activity"], [data-activity-group]');
    if (activity.length !== 2) throw new Error("Expected the work trace and tool activity disclosure");
    const settled = [...history, ...activity];
    let mutations = 0;
    const observer = new MutationObserver(records => {mutations += records.length;});
    const options = {subtree: true, childList: true, characterData: true};
    for (const row of settled) observer.observe(row, options);
    const samples: number[] = [];
    try {
      for (const text of chunks) {
        await new Promise(requestAnimationFrame);
        const visible = Promise.withResolvers<number>();
        const next = new MutationObserver(() => {
          if (node.textContent?.includes(text)) visible.resolve(performance.now());
        });
        next.observe(node, options);
        try {
          const start = performance.now();
          window.dispatchEvent(new CustomEvent("fixture:chunk", {detail: text + "\n\n"}));
          samples.push((await visible.promise) - start);
        } finally { next.disconnect(); }
      }
      mutations += observer.takeRecords().length;
      return {samples, mutations, detached: settled.filter(row => !row.isConnected).length};
    } finally { observer.disconnect(); }
  }, results);
}

function sampleIdleFrames(page: Page) {
  return page.evaluate(async () => {
    await document.fonts.ready;
    const samples: number[] = [];
    let last = await new Promise<number>(resolve => requestAnimationFrame(resolve));
    for (let n = 0; n < 30; n++) {
      const next = await new Promise<number>(resolve => requestAnimationFrame(resolve));
      samples.push(next - last);
      last = next;
    }
    return samples;
  });
}

function p95(samples: number[]) {
  const value = [...samples].sort((a, b) => a - b)[Math.ceil(samples.length * .95) - 1];
  if (value === undefined) throw new Error("Missing timing samples");
  return value;
}

function freezeBudget(idleFrames: number[]) {
  return Math.max(100, 4 * p95(idleFrames));
}
