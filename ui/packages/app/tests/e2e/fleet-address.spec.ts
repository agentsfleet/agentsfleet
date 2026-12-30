import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { COMPOSER_NAME, NOTICES_LABEL, RESEND_LABEL, SEND_LABEL, SEND_UNCONFIRMED_TEXT, UUID_V7 } from "@/tests/fleet-thread/steer-copy";

// The open chat is the fixture's own fleet; `agentbob` is another fleet in its workspace.
const BOB = "0199a801-1000-7000-8000-0000000000b0";
const AT = "2026-11-19T00:00:00Z";

const fleets = ["bob", "bob-archive", "chief-of-staff"].map((name, index) => ({
    id: BOB.slice(0, -1) + index, name, status: name.endsWith("archive") ? "archived" : "active",
    description: null, created_at: AT, updated_at: AT, events_processed: "0", budget_used_nanos: "0",
  }));

test("an addressed send stays in the current chat until the operator opens the recipient", async ({page, chatProbe}) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const lookups: string[] = [];
  const posts: {path: string; body: unknown}[] = [];
  await page.route("**/live/v1/workspaces/*/fleets?*", async route => {
    lookups.push(new URL(route.request().url()).search);
    await route.fulfill({json: {items: [{id: BOB, name: "agentbob", description: null, status: "active",
      created_at: AT, updated_at: AT, events_processed: "0", budget_used_nanos: "0"}], total: null, next_cursor: null}});
  });
  await page.route("**/live/v1/workspaces/*/fleets/*/messages", async route => {
    posts.push({path: new URL(route.request().url()).pathname, body: route.request().postDataJSON()});
    await route.fulfill({status: 202, json: {status: "accepted", turn_id: "0199a801-1000-7000-8000-0000000000e0", replayed: false}});
  });
  await page.goto(`${chatProbe}?address=1`);
  await page.getByRole("textbox", {name: "Message your fleet…"}).fill("@agentbob retry");
  await page.getByRole("button", {name: "Send", exact: true}).click();
  await expect(page.getByText("Sent to @agentbob", {exact: true})).toBeVisible();
  await expect(page.getByText("Replies will wake this fleet.", {exact: true})).toBeVisible();
  await expect(page).toHaveURL(`${chatProbe}?address=1`);
  await expect(page.getByLabel("Opened fleet")).toBeEmpty();
  await expect(page.getByText("@agentbob retry", {exact: true})).toHaveCount(0);
  await expect(page.getByRole("textbox", {name: COMPOSER_NAME})).toHaveValue("");
  await page.getByRole("button", {name: "Open chat", exact: true}).click();
  await expect(page.getByLabel("Opened fleet")).toHaveText(BOB);
  expect(lookups).toEqual(["?name=agentbob"]);
  expect(posts).toEqual([{path: `/live/v1/workspaces/${WORKSPACE}/fleets/${BOB}/messages`,
    body: {message: "retry", operation_id: expect.stringMatching(UUID_V7), reply_to_fleet_id: FLEET_ID}}]);
  // Nothing waits behind it: the send settled, so no unsent notice remains.
  await expect(page.getByRole("list", {name: "Unsent messages"})).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("an interrupted send offers inline retry and reuses the original operation", async ({page, chatProbe}, info) => {
  const posts: unknown[] = [];
  await page.route(`**/live/v1/workspaces/${WORKSPACE}/fleets/*/messages`, route => {
    posts.push(route.request().postDataJSON());
    if (posts.length === 1) return route.abort("failed");
    return route.fulfill({status: 202, json: {status: "accepted", turn_id: "0199a801-1000-7000-8000-0000000000e0", replayed: true}});
  });
  await page.goto(`${chatProbe}?address=1`);
  const message = "Check the release checklist when you’re ready. " + "0123456789abcdef".repeat(12);
  const input = page.getByRole("textbox", {name: COMPOSER_NAME});
  await input.fill(message);
  await page.getByRole("button", {name: SEND_LABEL, exact: true}).click();
  const notices = page.getByRole("list", {name: NOTICES_LABEL});
  const alert = notices.getByRole("alert");
  await expect(alert.getByText(SEND_UNCONFIRMED_TEXT, {exact: true})).toBeVisible();
  await expect(alert).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(input).toHaveValue(message);
  const retry = alert.getByRole("button", {name: RESEND_LABEL, exact: true});
  await expect(retry).toHaveAccessibleDescription(message);
  const returned = alert.getByText(message, {exact: true});
  await expect(returned).toHaveCSS("width", "1px");
  await input.fill("A different draft");
  await expect(returned).toBeVisible();
  // Keep the whole failed message available when a different draft is in the editor.
  await expect(returned).toHaveCSS("white-space", "pre-wrap");
  await expect(returned).toHaveCSS("overflow-wrap", "anywhere");
  expect(await returned.evaluate(node => node.scrollWidth <= node.clientWidth && node.scrollHeight <= node.clientHeight)).toBe(true);
  await expect(retry).toHaveAccessibleDescription(message);
  await input.fill(message);
  await page.screenshot({path: info.outputPath("send-interrupted.png"), animations: "disabled", scale: "css"});
  await retry.press("Enter");
  await expect.poll(() => posts.length).toBe(2);
  expect(posts[0]).toEqual({message, operation_id: expect.stringMatching(UUID_V7)});
  expect(posts[1]).toEqual(posts[0]);
  await expect(notices).toHaveCount(0);
  await expect(input).toHaveValue("");
  await expect(input).toBeFocused();
});

test("the workspace picker inserts only active fleets and keeps the unsent words", async ({page, chatProbe}, info) => {
  let reads = 0;
  await page.route(url => url.pathname === `/live/v1/workspaces/${WORKSPACE}/fleets` && !url.searchParams.has("name"), route => {
    reads++;
    return route.fulfill({json: {items: fleets, next_cursor: null, total: null}});
  });
  await page.goto(`${chatProbe}?address=1`);
  const input = page.getByRole("textbox", {name: "Message your fleet…"});
  await input.fill("Please check @");
  await input.pressSequentially("bo");
  const picker = page.getByRole("listbox", {name: "Workspace fleets"});
  await expect(picker.getByRole("option")).toHaveCount(1);
  await expect(picker.getByRole("option", {name: "@bob", exact: true})).toBeVisible();
  await expect(picker.getByRole("option", {name: "@bob", exact: true})).toHaveCSS("font-weight", "600");
  const panel = picker.locator("..");
  const composer = page.getByLabel("Chat composer", {exact: true});
  expect((await panel.boundingBox())?.width).toBeCloseTo((await composer.boundingBox())?.width ?? 0);
  await page.screenshot({path: info.outputPath("workspace-fleet-picker.png"), animations: "disabled"});
  await input.press("Enter");
  await expect(input).toHaveValue("@bob Please check");
  expect(reads).toBe(1);
  await expect(picker).toHaveCount(0);
  await input.fill("@unknown");
  await expect(page.getByRole("status").filter({hasText: "No matching fleets."})).toBeVisible();
  await input.press("Escape");
  await expect(input).toHaveValue("@unknown");
  await expect(picker).toHaveCount(0);
  await input.fill("email bob@example");
  await expect(picker).toHaveCount(0);
  await input.fill("@");
  await expect(picker.getByRole("option")).toHaveCount(2);
  await input.press("ArrowDown");
  await input.press("Enter");
  await expect(input).toHaveValue("@chief-of-staff ");
});

test("the @ toolbar opens the workspace picker and can replace the current recipient", async ({page, chatProbe}) => {
  await page.route(url => url.pathname === `/live/v1/workspaces/${WORKSPACE}/fleets` && !url.searchParams.has("name"), route =>
    route.fulfill({json: {items: fleets, next_cursor: null, total: null}}));
  await page.goto(chatProbe + "?address=1");
  const input = page.getByRole("textbox", {name: "Message your fleet…"});
  const button = page.getByRole("button", {name: "Address a workspace fleet"});
  await expect(button.locator("svg")).toHaveCSS("width", "18px");
  await button.click();
  await expect(input).toHaveValue("@");
  await page.getByRole("option", {name: "@bob", exact: true}).click();
  await input.fill("@bob Please check the deployment");
  await button.click();
  await expect(page.getByRole("option", {name: "@bob", exact: true})).toBeVisible();
  await input.press("ArrowLeft");
  await input.press("ArrowLeft");
  await input.press("Enter");
  await expect(input).toHaveValue("@bob Please check the deployment");
  await button.click();
  await input.press("Backspace");
  await input.press("Backspace");
  await input.press("Backspace");
  await page.getByRole("option", {name: "@chief-of-staff", exact: true}).click();
  await expect(input).toHaveValue("@chief-of-staff Please check the deployment");
});

test("a later refusal preserves the previous addressed receipt", async ({page, chatProbe}) => {
  await page.route("**/live/v1/workspaces/*/fleets?*", route => {
    const name = new URL(route.request().url()).searchParams.get("name");
    const items = name === "agentbob" ? [{id: BOB, name, description: null, status: "active",
      created_at: AT, updated_at: AT, events_processed: "0", budget_used_nanos: "0"}] : [];
    return route.fulfill({json: {items, total: null, next_cursor: null}});
  });
  await page.route("**/live/v1/workspaces/*/fleets/*/messages", route =>
    route.fulfill({status: 202, json: {status: "accepted", turn_id: "0199a801-1000-7000-8000-0000000000e0", replayed: false}}));
  await page.goto(`${chatProbe}?address=1`);
  const input = page.getByRole("textbox", {name: COMPOSER_NAME});
  const send = page.getByRole("button", {name: SEND_LABEL, exact: true});
  await input.fill("@agentbob Check status");
  await send.click();
  await expect(page.getByText("Sent to @agentbob", {exact: true})).toBeVisible();
  await input.fill("@carol Check status");
  await send.click();
  await expect(page.getByText(/Fleet @carol was not found/)).toBeVisible();
  await expect(page.getByText("Sent to @agentbob", {exact: true})).toBeVisible();
  await expect(input).toHaveValue("@carol Check status");
});

test("retrying a bare @ keeps the first page and retries the failed cursor", async ({page, chatProbe}) => {
  const cursors: (string | null)[] = [];
  await page.route(url => url.pathname === `/live/v1/workspaces/${WORKSPACE}/fleets` && !url.searchParams.has("name"), route => {
    const cursor = new URL(route.request().url()).searchParams.get("starting_after");
    cursors.push(cursor);
    if (cursors.length === 2) return route.fulfill({status: 500, json: {}});
    return route.fulfill({json: {
      items: cursor ? fleets.slice(2) : fleets.slice(0, 1), next_cursor: cursor ? null : "bob-page", total: null,
    }});
  });
  await page.goto(chatProbe + "?address=1");
  await page.getByRole("textbox", {name: COMPOSER_NAME}).fill("@");
  const picker = page.getByRole("listbox", {name: "Workspace fleets"});
  const first = picker.getByRole("option", {name: "@bob", exact: true});
  await expect(first).toBeVisible();
  const panel = picker.locator("..");
  await panel.getByRole("button", {name: "Load more", exact: true}).click();
  await expect(page.getByRole("textbox", {name: COMPOSER_NAME})).toBeFocused();
  await panel.getByRole("button", {name: "Retry", exact: true}).click();
  await expect(picker.getByRole("option", {name: "@chief-of-staff", exact: true})).toBeVisible();
  await expect(first).toBeVisible();
  expect(cursors).toEqual([null, "bob-page", "bob-page"]);
});
