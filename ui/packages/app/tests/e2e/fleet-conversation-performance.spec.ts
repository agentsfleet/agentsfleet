import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

// Use --workers=1 for comparable timings. Keep raw frame/arrival samples in
// the Playwright report so a change in p95 can be investigated afterwards.
test("420 messages preserve large Markdown history while a new reply streams", async ({page, chatProbe}, info) => {
  const history = page.locator('[role="log"] [data-role]');
  await page.setViewportSize(info.project.name.startsWith("mobile") ? {width: 390, height: 844} : {width: 1440, height: 1000});
  await page.goto(chatProbe + "?scroll=1&large=1");
  const input = page.getByRole("textbox");
  const viewport = page.locator('[data-testid="fleet-thread-root"] [role="presentation"]');
  await expect(input).toBeVisible();
  const idleFrames = await page.evaluate(async () => {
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
  await expect(history.locator("table")).toHaveCount(beforeSend);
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
  const p95 = (samples: number[]) => [...samples].sort((a, b) => a - b)[Math.ceil(samples.length * .95) - 1];
  // Catch sustained freezes while allowing for the runner's own refresh rate.
  // Attach samples before assertions so a budget failure retains its evidence.
  const frameBudget = Math.max(100, 4 * p95(idleFrames)!);
  const metrics = {rows: initialCount + 380, historicalMarkdownCharacters: historical, frameBudget, idleFrames, scrollP95Ms: p95(scroll.frames), streamP95Ms: p95(stream.frames),
    arrivalGapP95Ms: p95(stream.arrivals), firstChunkDomMs: stream.first, scroll, stream};
  await info.attach("conversation-timing", {body: JSON.stringify(metrics), contentType: "application/json"});
  expect(stream.historyMutations).toBe(0);
  expect(metrics.scrollP95Ms).toBeLessThan(frameBudget);
  expect(metrics.streamP95Ms).toBeLessThan(frameBudget);
});
