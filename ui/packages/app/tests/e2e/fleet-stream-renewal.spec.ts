/** Native Chromium + real incremental loopback SSE, not a FakeEventSource test.
 * This proves browser transport/registry wiring; Rust tests own server keepalives.
 * No Clerk, deployment, datastore, or production application writes. */
// Playwright workers run under Node, so its child-process and HTTP APIs own
// this fixture's process/socket lifecycle; Bun only builds the browser entry.
import { execFile } from "node:child_process";
import { createReadStream } from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import path from "node:path";
import { promisify } from "node:util";
import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { applicationCss } from "./fixtures/fleet-output-browser-assets";

const HEARTBEAT = 'event: heartbeat\ndata: {"kind":"heartbeat"}\n\n';
const OBSERVATION_TIMEOUT_MS = 60_000;
const TEST_TIMEOUT_MS = 100_000;
const HEARTBEAT_SPACING_MS = 15_100;
const BUNDLE_TIMEOUT_MS = 20_000;
const APP_ROOT = path.resolve(import.meta.dirname, "../..");
let bundlePath: string;
let css: string;
let server: http.Server;
let origin: string;
let streams: http.ServerResponse[];
let active: Set<http.ServerResponse>;
let peakActive: number;
let historyReads: number;

test.beforeAll(async () => {
  // Stream the generated module from Playwright's output directory. A larger
  // chat bundle must not overflow execFile's stdout before the browser opens.
  bundlePath = test.info().outputPath("probe.js");
  await promisify(execFile)("bun", [
    "build", "tests/e2e/fixtures/fleet-stream-browser-probe.ts", "--target=browser", "--format=esm", "--minify", "--outfile", bundlePath,
    "--define", "process.env={}",
    "--define", 'process.env.NEXT_PUBLIC_API_URL="https://api-test.agentsfleet.net"',
    "--define", 'process.env.NODE_ENV="production"',
  ], { cwd: APP_ROOT, timeout: BUNDLE_TIMEOUT_MS });
  css = await applicationCss(APP_ROOT);
});

test.beforeEach(async () => {
  streams = [];
  active = new Set();
  peakActive = 0;
  historyReads = 0;
  server = http.createServer((req, res) => {
    if (req.url?.endsWith("/stream")) {
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
      res.flushHeaders();
      streams.push(res);
      active.add(res);
      peakActive = Math.max(peakActive, active.size);
      res.on("close", () => active.delete(res));
    } else if (req.url?.startsWith("/live/")) {
      historyReads += 1;
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ items: [], next_cursor: null }));
    } else if (req.url === "/probe.js") {
      res.writeHead(200, { "content-type": "text/javascript" });
      const source = createReadStream(bundlePath);
      res.once("close", () => source.destroy());
      source.on("error", error => res.destroy(error)).pipe(res);
    } else {
      res.writeHead(200, { "content-type": "text/html" });
      res.end(`<html data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><style>${css}</style></head><body><button id="start">Start</button><button id="stop">Stop</button><output id="transport-status"></output><pre></pre><div id="reply-root"></div><script type="module" src="/probe.js"></script></body></html>`);
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

test.afterEach(async ({ page }) => {
  await page.goto("about:blank");
  server.closeAllConnections();
  await new Promise<void>((resolve) => server.close(() => resolve()));
  expect(active.size).toBe(0);
});

async function startProbe(page: Page): Promise<void> {
  await page.goto(origin);
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect.poll(() => streams.length).toBe(1);
  // HTTP headers alone must never turn the connection green.
  await expect(page.locator("#transport-status")).toHaveText("connecting");
}

function currentStream(): http.ServerResponse {
  const stream = streams.at(-1);
  if (!stream) throw new Error("No native EventSource request arrived");
  return stream;
}

test("named heartbeat dispatch and quiet EOF renew without status flicker or duplicate connections", async ({ page }, testInfo) => {
  test.setTimeout(TEST_TIMEOUT_MS);
  const started = performance.now();
  await startProbe(page);
  currentStream().write(HEARTBEAT);
  await expect(page.locator("#transport-status")).toHaveText("live");
  // Real elapsed time and separately flushed bytes establish stable liveness.
  for (let beat = 0; beat < 2; beat += 1) {
    await new Promise<void>((resolve) => setTimeout(resolve, HEARTBEAT_SPACING_MS));
    currentStream().write(HEARTBEAT);
  }
  // TCP preserves the heartbeat bytes before this clean EOF.
  currentStream().end();
  await expect.poll(() => streams.length).toBe(2);
  await expect(page.locator("#transport-status")).toHaveText("live");
  // History recovery starts on transport open; heartbeat alone proves LIVE.
  await expect.poll(() => historyReads).toBe(1);
  currentStream().write(HEARTBEAT);
  await expect.poll(() => historyReads).toBe(1);
  await expect(page.locator("pre")).toHaveText('["connecting","live"]');
  expect(peakActive).toBe(1);
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect.poll(() => active.size).toBe(0);
  expect(streams).toHaveLength(2);
  await evidence(testInfo, started);
});

test("an open but silent native stream is replaced automatically and resumes on heartbeat", async ({ page }, testInfo) => {
  test.setTimeout(TEST_TIMEOUT_MS);
  const started = performance.now();
  await startProbe(page);
  currentStream().write(HEARTBEAT);
  await expect(page.locator("#transport-status")).toHaveText("live");
  // Leave the HTTP socket OPEN: no EOF/error and no more keepalive bytes.
  await expect.poll(() => streams.length, { timeout: OBSERVATION_TIMEOUT_MS }).toBe(2);
  await expect(page.locator("#transport-status")).toHaveText("reconnecting");
  currentStream().write(HEARTBEAT);
  await expect(page.locator("#transport-status")).toHaveText("live");
  await expect.poll(() => historyReads).toBe(1);
  expect(peakActive).toBe(1);
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect.poll(() => active.size).toBe(0);
  await evidence(testInfo, started);
});

test("replacement attempts reset the rendered answer and announce once per observed attempt", async ({page}, info) => {
  const errors: string[] = []; page.on("pageerror", error => errors.push(error.message));
  await startProbe(page);
  const turn_id = "019f0000-0000-7000-8000-000000000001";
  const send = (kind: string, payload: Record<string, unknown>) => currentStream().write(
    `event: ${kind}\ndata: ${JSON.stringify({kind, turn_id, ...payload})}\n\n`);
  send("heartbeat", {});
  send("turn_received", {actor: "steer:browser-owner", event_type: "chat", message: "Review the interrupted run"});
  const chunk = (fencing_token: string, text: string) => send("chunk", {fencing_token, text,
    text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0});
  chunk("9", "Old provisional answer");
  await expect(page.getByText("Old provisional answer", {exact: true})).toBeVisible();
  await expect(page.getByText("Run restarted", {exact: true})).toHaveCount(0);
  send("run_restarted", {fencing_token: "10"});
  await expect(page.getByText("Run restarted", {exact: true})).toBeVisible();
  await expect(page.getByText("Old provisional answer", {exact: true})).toHaveCount(0);
  const announcement = page.getByTestId("settled-reply-status");
  await expect(announcement).toHaveText("Run restarted.");
  await announcement.locator("span").evaluate(node => node.setAttribute("data-observed", "kept"));
  send("run_restarted", {fencing_token: "10"});
  chunk("10", "Current provisional answer");
  await expect(page.getByText("Current provisional answer", {exact: true})).toBeVisible();
  await expect(announcement.locator("span")).toHaveAttribute("data-observed", "kept");
  chunk("11", "Replacement after a lost restart notice");
  await expect(page.getByText("Replacement after a lost restart notice", {exact: true})).toBeVisible();
  await expect(announcement.locator("span")).not.toHaveAttribute("data-observed");
  chunk("10", "Delayed stale answer");
  send("turn_complete", {status: "processed", final_reply: "Saved winning answer"});
  await expect(page.getByText("Saved winning answer", {exact: true})).toBeVisible();
  await expect(page.getByText("Delayed stale answer", {exact: true})).toHaveCount(0);
  await expect(page.getByText("Run restarted", {exact: true})).toHaveCount(1);
  expect(errors).toEqual([]);
  await info.attach("checkpoint-restart-rendered", {body: await page.screenshot(), contentType: "image/png"});
});

test("twenty completed turns use one native stream and no history polling", async ({page}, info) => {
  const started = performance.now();
  await startProbe(page);
  const send = (kind: string, turn_id: string, payload: Record<string, unknown>) => currentStream().write(
    `event: ${kind}\ndata: ${JSON.stringify({kind, turn_id, fencing_token: "1", ...payload})}\n\n`);
  currentStream().write(HEARTBEAT);
  await expect(page.locator("#transport-status")).toHaveText("live");

  for (let turn = 1; turn <= 20; turn += 1) {
    const id = `019f0000-0000-7000-8000-${String(turn).padStart(12, "0")}`;
    const created_at = new Date(turn).toISOString();
    send("turn_received", id, {actor: "steer:browser-owner", event_type: "chat",
      message: `Runtime request ${turn}`, created_at});
    const preview = `Provisional response ${turn}`;
    send("chunk", id, {text: preview, text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0});
    await expect(page.getByText(preview, {exact: true})).toBeVisible();
    const final_reply = `Completed response ${turn}`;
    send("turn_complete", id, {actor: "steer:browser-owner", event_type: "chat",
      status: "processed", created_at, updated_at: created_at, final_reply});
    await expect(page.getByText(final_reply, {exact: true})).toBeVisible();
  }

  await expect(page.getByText(/^Completed response \d+$/)).toHaveCount(20);
  expect(streams).toHaveLength(1);
  expect(peakActive).toBe(1);
  expect(historyReads).toBe(0);
  await page.getByRole("button", {name: "Stop", exact: true}).click();
  await expect.poll(() => active.size).toBe(0);
  await evidence(info, started);
});

async function evidence(info: TestInfo, started: number): Promise<void> {
  await info.attach("native-eventsource-evidence", {
    contentType: "application/json",
    body: JSON.stringify({
      transport: "native Chromium EventSource over incremental loopback HTTP",
      clock: "real elapsed time, no fake timers",
      elapsedMs: performance.now() - started,
      streamRequests: streams.length, peakActive, activeAfterCleanup: active.size, historyReads,
    }),
  });
}
