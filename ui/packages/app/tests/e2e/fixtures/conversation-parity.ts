import { expect, type Locator, type Page } from "@playwright/test";

type Send = (kind: string, data: object) => Promise<void>;

export async function checkWidth(target: Locator) {
  const {content, available} = await target.evaluate(node => ({content: node.scrollWidth, available: node.clientWidth}));
  expect(content, `Horizontal overflow in ${target.toString()}`).toBeLessThanOrEqual(available);
}

export async function checkStartAndThinking(reply: Locator, sample: Locator, progress: Locator, send: Send, at: string, isMobile: boolean) {
  const page = reply.page();
  const expected = await sweepTiming(sample.locator(".review-run-start"));
  expect(expected.initial).not.toBe(expected.advanced);
  const started = reply.getByText("Run started", {exact: true});
  for (const label of [started, progress.getByText("Run started")]) {
    await expect(label).toBeVisible();
    expect(await sweepTiming(label)).toEqual(expected);
  }
  await page.emulateMedia({forcedColors: "active"});
  await expect(started).toHaveCSS("animation-name", "none");
  await page.emulateMedia({forcedColors: "none", reducedMotion: "reduce"});
  await sample.page().emulateMedia({reducedMotion: "reduce"});
  await expect(started).toHaveCSS("color", await sample.locator(".review-run-start").evaluate(node => getComputedStyle(node).color));
  await expect(started).toHaveCSS("animation-name", "none");
  await send("chunk", {text_kind: "reasoning", text: "Let me explore the restored entries.", stream_start: true, stream_contiguous: true, stream_seq: 0});
  const thinking = reply.getByRole("button", {name: "Thinking", exact: true});
  await expect(thinking).toBeVisible();
  await expect(progress).toContainText("Thinking");
  await page.clock.setFixedTime(new Date(Date.parse(at) + 2000));
  await expect(thinking.locator("[data-waiting-elapsed]")).toHaveText("2s");
  const layout = await thinkingLayout(sample.locator(".review-thought summary"));
  expect(layout.delta).toBe(0);
  expect(layout.textOverflow).toBe("ellipsis");
  expect(layout.truncated).toBe(isMobile);
  expect(await thinkingLayout(thinking)).toEqual(layout);
  await expect(thinking.locator("[data-thought-preview]")).toBeVisible();
  await expect(thinking.locator("[data-thought-preview]")).toHaveText("Let me explore the restored entries.");
  await checkWidth(thinking);
}

export async function checkCompaction(reply: Locator, progress: Locator, send: Send) {
  await send("context_progress", {generation: 1, state: "summarizing"});
  const compaction = reply.getByText("Compacting conversation context", {exact: true});
  await expect(compaction).toBeVisible();
  const cue = await compaction.elementHandle();
  for (const generation of [1, 2, 1]) await send("context_progress", {generation, state: "summarizing"});
  await expect(reply.getByText("Summarizing earlier messages.")).toBeVisible();
  await expect(reply.getByRole("status")).toHaveCount(1);
  await expect(reply.getByRole("button", {name: "Thinking", exact: true})).toHaveCount(0);
  expect(await cue.evaluate(node => node.isConnected)).toBe(true);
  await expect(progress).toContainText("Compacting conversation context");
  return compaction;
}

export async function checkProviderFailure(failure: Locator, ref: Page, isMobile: boolean) {
  const page = failure.page();
  await ref.getByRole("button", {name: "Review this interruption"}).press("Enter");
  const preview = ref.locator("#review-current .review-failure");
  for (const tag of ["h2", "p", ".retry-note button"]) {
    const copy = await preview.locator(tag).first().innerText();
    await expect(failure.getByText(copy.trim(), {exact: true})).toBeVisible();
  }
  if (isMobile) await page.getByRole("button", {name: "Summary", exact: true}).click();
  const attention = page.getByRole("region", {name: "Needs attention"});
  await attention.getByText("Review the interrupted run").click();
  await attention.getByRole("link", {name: "Review in conversation"}).click();
  const retry = failure.getByRole("button", {name: "Retry request"});
  await expect(retry).toBeInViewport({ratio: 1});
  expect(await retry.evaluate(node => {
    const {x, y, width, height} = node.getBoundingClientRect();
    return node.contains(document.elementFromPoint(x + width / 2, y + height / 2));
  })).toBe(true);
  await checkFailureLayout(failure, preview);
}

export async function checkFailureLayout(failure: Locator, preview: Locator) {
  const frame = (card: Locator) => card.evaluate(node => {
    const {borderInlineStartWidth, borderInlineStartColor, paddingBlockStart, paddingInlineStart} = getComputedStyle(node);
    const title = node.querySelector("h2");
    const body = node.querySelector("p");
    if (!title || !body) throw new Error("Missing failure heading or recovery text");
    const heading = getComputedStyle(title);
    const copy = getComputedStyle(body);
    return {borderInlineStartWidth, borderInlineStartColor, paddingBlockStart, paddingInlineStart,
      heading: [heading.fontSize, heading.lineHeight], copy: [copy.fontSize, copy.lineHeight]};
  });
  expect(await frame(failure)).toEqual(await frame(preview));
  await checkWidth(failure);
}

async function sweepTiming(label: Locator) {
  return label.evaluate(node => {
    const sweep = node.getAnimations().find(item => item instanceof CSSAnimation && item.animationName === "chat-status-sweep");
    if (!sweep) throw new Error("Missing status sweep");
    sweep.pause();
    sweep.currentTime = 0;
    const initial = getComputedStyle(node).backgroundPositionX;
    sweep.currentTime = 180;
    const advanced = getComputedStyle(node).backgroundPositionX;
    if (!sweep.effect) throw new Error("Missing status sweep effect");
    const timing = sweep.effect.getTiming();
    return {initial, advanced, duration: timing.duration, delay: timing.delay, easing: timing.easing};
  });
}

async function thinkingLayout(button: Locator) {
  return button.evaluate(node => {
    const label = node.querySelector("[data-chat-loading]");
    const elapsed = node.querySelector("[data-waiting-elapsed], .review-thought-time");
    const preview = node.querySelector("[data-thought-preview], .review-thought-preview");
    if (!label || !elapsed || !preview) throw new Error("Thinking needs a label, elapsed time and preview");
    const positions = [label, elapsed, preview].map(text => {
      const range = document.createRange();
      range.selectNodeContents(text);
      return range.getBoundingClientRect().top;
    });
    const {fontSize, lineHeight, fontWeight} = getComputedStyle(label);
    const {textOverflow, whiteSpace, overflowX} = getComputedStyle(preview);
    const truncated = preview.scrollWidth > preview.clientWidth;
    return {textOverflow, whiteSpace, overflowX, truncated, delta: Math.max(...positions) - Math.min(...positions), fontSize, lineHeight, fontWeight};
  });
}
