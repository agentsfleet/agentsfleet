import { expect } from "@playwright/test";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";
import { test } from "./fixtures/chat-probe";

const NEWER = {...SCHEDULE_TURN, actor: "steer:operator", event_type: "chat",
  request_json: JSON.stringify({message: "Check the release"}), response_text: "Release checked."};
const OLDER = {...NEWER, turn_id: "0199a801-1000-7000-8000-000000000003",
  created_at: "2026-11-04T01:30:00Z", updated_at: "2026-11-04T01:31:00Z",
  request_json: JSON.stringify({message: "Prepare release notes"}), response_text: "Release notes ready."};

test("recovers an empty chat, keeps the earlier page reachable and retries a repeated cursor", async ({page, chatProbe}) => {
  const reads: (string | null)[] = [];
  const repeated = Promise.withResolvers<void>();
  await page.route("**/fleets/*/messages*", async route => {
    const query = new URL(route.request().url()).searchParams;
    if (query.has("limit")) return route.fulfill({json: {items: [], next_cursor: null}});
    reads.push(query.get("starting_after"));
    if (reads.length === 1) return route.fulfill({status: 503});
    if (reads.length === 2) return route.fulfill({json: {items: [NEWER], next_cursor: "release+notes"}});
    if (reads.length === 3) await repeated.promise;
    return route.fulfill({json: {items: [OLDER], next_cursor: reads.length === 3 ? "release+notes" : null}});
  });
  await page.goto(`${chatProbe}?research=1&historyGap=1`);
  const draft = page.getByRole("textbox");
  await draft.fill("Keep this draft");
  await expect(page.getByText(NEWER.response_text, {exact: true})).toBeVisible();
  await expect(draft).toBeFocused();
  await page.getByRole("button", {name: "Load earlier messages"}).focus();
  try {
    await page.keyboard.press("Enter");
    const loading = page.getByRole("button", {name: "Loading history…"});
    await expect(loading).toBeFocused();
    await expect(loading).toHaveAttribute("aria-disabled", "true");
    await page.keyboard.press("Enter");
  } finally {
    repeated.resolve();
  }
  await expect(page.getByRole("button", {name: "Retry loading history"})).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByText(OLDER.response_text, {exact: true})).toBeVisible();
  await expect(page.getByRole("button", {name: "Load earlier messages"})).toHaveCount(0);
  await expect(draft).toHaveValue("Keep this draft");
  expect(reads).toEqual([null, null, "release+notes", "release+notes"]);
});

test("offers history recovery while the live stream stays healthy", async ({page, chatProbe}) => {
  let reads = 0;
  await page.route("**/fleets/*/messages*", async route => {
    if (new URL(route.request().url()).searchParams.has("limit")) return route.fulfill({json: {items: [], next_cursor: null}});
    reads += 1;
    if (reads === 1) return route.fulfill({status: 403});
    return route.fulfill({json: {items: [NEWER], next_cursor: null}});
  });
  await page.goto(`${chatProbe}?research=1&historyGap=1`);
  const retry = page.getByRole("button", {name: "Retry history"});
  await expect(retry).toHaveAccessibleDescription("Some messages may be missing");
  await retry.press("Enter");
  await expect(page.getByText(NEWER.response_text, {exact: true})).toBeVisible();
  await expect(retry).toHaveCount(0);
  expect(reads).toBe(2);
});

test("two tabs keep independent refused drafts after a delayed storage event and dismissal", async ({context, page, chatProbe}) => {
  const other = await context.newPage();
  const route = "**/v1/workspaces/*/fleets/*/messages";
  const first = Promise.withResolvers<void>();
  const response = Promise.withResolvers<void>();
  try {
    for (const tab of [page, other]) {
      await tab.route(route, async intercepted => {
        if (intercepted.request().method() !== "POST") return intercepted.fallback();
        if (tab === page) {
          first.resolve();
          await response.promise;
        }
        return intercepted.fulfill({status: 400, json: {user_message: "Cannot send"}});
      });
      await tab.goto(`${chatProbe}?research=1&directFiles=1`);
      await expect(tab.getByRole("textbox")).toBeVisible();
    }
    const release = "Check the release";
    const build = "Check the build";
    await page.getByRole("textbox").fill(release);
    await page.getByRole("textbox").press("Enter");
    await first.promise;
    await other.getByRole("textbox").fill(build);
    await other.getByRole("textbox").press("Enter");
    await expect(other.getByRole("button", {name: "Try again"})).toHaveAccessibleDescription(build);
    response.resolve();
    for (const tab of [page, other]) {
      const retries = tab.getByRole("button", {name: "Try again"});
      await expect(retries).toHaveCount(2);
      await tab.evaluate(() => {
        const key = Object.keys(localStorage).find(name => name.startsWith("agentsfleet:pending-sends:"));
        if (!key) throw new Error("Expected a pending send ledger");
        window.dispatchEvent(new StorageEvent("storage", {key, newValue: null}));
      });
      await expect(retries.first()).toHaveAccessibleDescription(release);
      await expect(retries.last()).toHaveAccessibleDescription(build);
    }
    await other.getByRole("list", {name: "Unsent messages"}).getByRole("button", {name: "Dismiss"}).first().press("Enter");
    await expect(page.getByRole("button", {name: "Try again"})).toHaveCount(1);
    await page.reload();
    await expect(page.getByRole("button", {name: "Try again"})).toHaveAccessibleDescription(build);
  } finally {
    response.resolve();
    await other.close();
  }
});
