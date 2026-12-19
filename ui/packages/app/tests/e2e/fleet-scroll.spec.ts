import { expect, type Locator } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

// Sample the real viewport after fonts settle. Record timings for comparison on
// the same host. Shared CI machines have variable refresh rates and CPU loads.
test.use({launchOptions: {ignoreDefaultArgs: ["--hide-scrollbars"]}});

function scrollSample(viewport: Locator) {
  return viewport.evaluate(async node => {
    const frame = () => new Promise<number>(resolve => requestAnimationFrame(resolve));
    await document.fonts.ready;
    await frame();
    await frame();
    const max = node.scrollHeight - node.clientHeight;
    const intervals: number[] = [];
    const tasks: PerformanceEntry[] = [];
    const observer = new PerformanceObserver(list => tasks.push(...list.getEntries()));
    observer.observe({type: "longtask"});
    let previous = await frame();
    let movements = 0;
    for (let step = 0; step < 120; step++) {
      // Offscreen rows start at an estimated height. Use the remaining
      // distance as the browser measures each row during the traversal.
      const top = node.scrollTop;
      const remaining = node.scrollHeight - node.clientHeight - top;
      node.scrollTop = top + remaining / (120 - step);
      const now = await frame();
      intervals.push(now - previous);
      if (node.scrollTop > top) movements++;
      previous = now;
    }
    await frame();
    tasks.push(...observer.takeRecords());
    observer.disconnect();
    intervals.sort((a, b) => a - b);
    return {
      max, movements, overflow: node.scrollWidth - node.clientWidth,
      remaining: node.scrollHeight - node.clientHeight - node.scrollTop,
      medianMs: intervals[59], p95Ms: intervals[113], worstMs: intervals.at(-1),
      over50ms: intervals.filter(duration => duration > 50).length,
      longTasks: tasks.length,
    };
  });
}

for (const count of [50, 250]) {
  test(`scrolling ${count} messages keeps the header, draft and Summary in place`, async ({page, chatProbe, isMobile}, info) => {
    await page.setViewportSize(isMobile ? {width: 393, height: 852} : {width: 1440, height: 900});
    await page.goto(chatProbe + "?alignment=1&scale=" + (count === 250 ? "long" : "1"));
    const viewport = page.locator(".fleet-thread-viewport");
    const messages = viewport.getByTestId("fleet-message");
    await expect(messages).toHaveCount(count);
    const draft = page.getByRole("form", {name: "Chat composer"}).getByRole("textbox");
    await draft.fill("Preserve this draft");
    await page.evaluate(() => document.fonts.ready);
    const heading = page.locator(".fleet-chat-heading");
    const fixed = () => Promise.all([heading.boundingBox(), draft.boundingBox(),
      page.locator(".fleet-summary").first().evaluate(node => node.scrollTop)]);
    await viewport.hover();
    await page.mouse.wheel(0, -100_000);
    await expect.poll(() => viewport.evaluate(node => node.scrollTop)).toBeLessThanOrEqual(1);
    const start = await fixed();
    const metrics = await scrollSample(viewport);
    await info.attach("scroll-timing", {body: JSON.stringify(metrics), contentType: "application/json"});
    expect(metrics.max).toBeGreaterThan(0);
    expect(metrics.movements).toBe(120);
    expect(metrics.overflow).toBeLessThanOrEqual(1);
    expect(Math.abs(metrics.remaining)).toBeLessThanOrEqual(1);
    expect(await fixed()).toEqual(start);
    await expect(draft).toHaveValue("Preserve this draft");
    await expect(messages.last()).toBeInViewport();
    const [last, input] = await Promise.all([messages.last().boundingBox(), draft.boundingBox()]);
    if (!last || !input) throw new Error("Missing final message or draft");
    expect(last.y + last.height).toBeLessThanOrEqual(input.y);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(1);
    await expect(heading).toBeInViewport({ratio: 1});
    await expect(draft).toBeInViewport({ratio: 1});
    await page.screenshot({path: info.outputPath("bottom.png"), scale: "css"});
  });
}
