import { expect, type Page } from "@playwright/test";
import type { TurnDetail } from "@/lib/api/turns";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { saveActivityRow, TURN_REFUSAL, TURN_WARNING } from "@/tests/helpers/save-activity";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";
import { test } from "./fixtures/chat-probe";
import { RESEARCH, researchTurn } from "./fixtures/web-research-data";

const FLEET = `/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET_ID}`;
const HISTORY = `${FLEET}/messages`;
const STREAM = `${FLEET}/turns/stream`;
const INITIAL_HISTORY = `${HISTORY}?limit=20`;
const REFUSAL = saveActivityRow(1, TURN_REFUSAL);
const RESUMED = saveActivityRow(2, {kind: "save_resumed", scope: "turn"});

test("fleet chat restores the save warning and its recovery without another request", async ({page, chatProbe}, info) => {
  const requests: string[] = [];
  page.on("request", request => {
    const {pathname, search} = new URL(request.url());
    if (pathname.startsWith("/live/") || pathname === "/turn-details") requests.push(pathname + search);
  });
  let saved: TurnDetail[] = [];
  await page.route(url => url.pathname === HISTORY, route => route.fulfill({json: {
    items: [...saved, researchTurn(SCHEDULE_TURN, false)], next_cursor: null, total: null,
  }}));
  // Keep the fixture's heartbeat and use the daemon's exact control frame
  // when the test commits another activity row to the fake history.
  await page.addInitScript(() => {
    const NativeSource = globalThis.EventSource;
    globalThis.EventSource = class extends NativeSource {
      constructor(url: string | URL, options?: EventSourceInit) {
        super(url, options);
        if (!String(url).endsWith("/turns/stream")) return;
        window.addEventListener("committed-save-receipt", () => {
          this.dispatchEvent(new MessageEvent("catching_up", {data: '{"kind":"catching_up","dropped":0}'}));
        });
      }
    };
  });

  const chat = page.getByRole("log", {name: "Chat"});
  const warning = chat.getByText(TURN_WARNING, {exact: true});
  const recovery = chat.getByRole("button", {name: "Saving again", exact: true});
  await readChat(page, () => page.goto(`${chatProbe}?research=1`));
  const baseline = listLoadRequests(requests);

  saved = [REFUSAL];
  await signalSave(page);
  await expect(warning).toBeVisible();
  expect(requests.splice(0).filter(isHistoryRead)).toEqual([HISTORY]);

  await readChat(page, () => page.reload());
  await expect(warning).toHaveCount(1);
  expect(listLoadRequests(requests)).toEqual(baseline);
  await warning.scrollIntoViewIfNeeded();
  await info.attach("save warning", {path: await capture(page, info.outputPath("save-warning.png")), contentType: "image/png"});

  saved = [RESUMED, REFUSAL];
  await signalSave(page);
  await expect(recovery).toBeVisible();
  await expect(warning).toHaveCount(0);
  expect(requests.splice(0).filter(isHistoryRead)).toEqual([HISTORY]);

  await readChat(page, () => page.reload());
  await expect(recovery).toHaveCount(1);
  await expect(recovery).toHaveAttribute("aria-expanded", "false");
  await expect(warning).toHaveCount(0);
  expect(listLoadRequests(requests)).toEqual(baseline);
  await recovery.scrollIntoViewIfNeeded();
  await info.attach("saving again", {path: await capture(page, info.outputPath("saving-again.png")), contentType: "image/png"});
});

async function readChat(page: Page, navigate: () => Promise<unknown>): Promise<void> {
  const tail = page.waitForResponse(response => new URL(response.url()).pathname === STREAM);
  const work = page.waitForResponse(response => new URL(response.url()).pathname === `${FLEET}/durable_tasks`);
  await navigate();
  await Promise.all([tail, work]);
  await expect(page.getByRole("log", {name: "Chat"}).getByText(RESEARCH.question, {exact: true})).toBeVisible();
}

function listLoadRequests(requests: string[]): string[] {
  expect(requests.filter(isHistoryRead)).toEqual([INITIAL_HISTORY]);
  return requests.splice(0).sort();
}

function isHistoryRead(path: string): boolean {
  return path.startsWith(HISTORY) || path.startsWith("/turn-details")
    || (path.startsWith(`${FLEET}/turns`) && path !== STREAM);
}

function signalSave(page: Page): Promise<void> {
  return page.evaluate(() => {window.dispatchEvent(new Event("committed-save-receipt"));});
}

async function capture(page: Page, path: string): Promise<string> {
  await page.screenshot({path, scale: "css", animations: "disabled"});
  return path;
}
