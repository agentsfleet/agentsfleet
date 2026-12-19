import type { Page } from "@playwright/test";

const P95 = 0.95;
const PROBE_KEY = "__replyFrameProbe";
type LongTask = { startMs: number; durationMs: number };
type ProbeResult = { longTasks: number; tasks: LongTask[]; frames: number; p95FrameMs: number };

// Long tasks from the browser's own observer; frame gaps from consecutive
// animation frames, so a slow render shows as a long frame even under 50 ms.
export async function startFrameProbe(page: Page): Promise<void> {
  await page.evaluate((key) => {
    const probe = { longTasks: 0, tasks: [] as LongTask[], gaps: [] as number[], running: true };
    const origin = performance.now();
    // Each long task keeps when it started, from the probe's start, and how long it held the thread,
    // so a failure says which moment of the reply cost it.
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        probe.longTasks += 1;
        probe.tasks.push({ startMs: Math.round(entry.startTime - origin), durationMs: Math.round(entry.duration) });
      }
    }).observe({ type: "longtask" });
    let last = performance.now();
    const tick = (now: number) => {
      probe.gaps.push(now - last);
      last = now;
      if (probe.running) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    (window as unknown as Record<string, typeof probe>)[key] = probe;
  }, PROBE_KEY);
}

export async function stopFrameProbe(page: Page): Promise<ProbeResult> {
  return page.evaluate(({ key, p95 }) => {
    const probe = (window as unknown as Record<string, { longTasks: number; tasks: LongTask[]; gaps: number[]; running: boolean }>)[key];
    if (probe === undefined) throw new Error("frame probe was never started");
    probe.running = false;
    const sorted = [...probe.gaps].sort((a, b) => a - b);
    const at = Math.max(0, Math.ceil(sorted.length * p95) - 1);
    return { longTasks: probe.longTasks, tasks: probe.tasks, frames: sorted.length, p95FrameMs: sorted[at] ?? 0 };
  }, { key: PROBE_KEY, p95: P95 });
}
