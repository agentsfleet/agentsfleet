import { expect, type Route } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { STOP_TURNS } from "./fixtures/fleet-stop-data";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";

// M253 §8, Dimension 8.6: the composer shows Stop only while a turn runs. The
// fixture mounts the production thread, composer and Stop; these routes stand
// in for the daemon's turn reads and the turn PATCH.
const TURN_ROUTE = `**/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET_ID}/turns/*`;
const ANSWER = "The staging deploy key is rotated.";

type Saved = {status: string; response_text: string | null};

function row(turnId: string, saved: Saved) {
  return {workspace_id: WORKSPACE, fleet_id: FLEET_ID, turn_id: turnId, actor: "steer:fixture-owner", event_type: "chat",
    request_json: JSON.stringify({message: "fixture"}), tool_calls: null, tokens: null, wall_ms: null, cost_nanos: null,
    failure_label: null, failure_detail: null, resumes_turn_id: null,
    created_at: new Date().toISOString(), updated_at: new Date().toISOString(), ...saved};
}

test("composer shows Stop beside the other controls while a turn runs", async ({page, chatProbe, isMobile}, info) => {
  if (isMobile) await page.setViewportSize({width: 320, height: 667});
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const saved = new Map<string, Saved>([
    [STOP_TURNS.running, {status: "received", response_text: null}],
    [STOP_TURNS.queued, {status: "queued", response_text: null}],
  ]);
  const stops: {turn: string; body: unknown}[] = [];
  await page.route(TURN_ROUTE, async (route: Route) => {
    const turn = new URL(route.request().url()).pathname.split("/").at(-1) ?? "";
    const current = saved.get(turn);
    if (current === undefined) return route.fulfill({status: 404, json: {error_code: "UZ-AGT-015"}});
    if (route.request().method() === "PATCH") {
      stops.push({turn, body: route.request().postDataJSON()});
      saved.set(turn, {status: "cancelled", response_text: null});
    }
    return route.fulfill({json: row(turn, saved.get(turn) ?? current)});
  });
  await page.goto(`${chatProbe}?fleetStop=1`);
  const stop = page.getByRole("button", {name: "Stop", exact: true});
  const composer = page.getByRole("form", {name: "Chat composer"});
  // The transcript itself; the settled-reply announcement repeats each answer.
  const log = page.getByRole("log", {name: "Chat"});
  await expect(composer).toBeVisible();

  // The first turn runs: Stop shows beside Send.
  await expect(stop).toBeVisible();
  const send = page.getByRole("button", {name: "Send", exact: true});
  await expect(send).toBeVisible();
  const attach = composer.getByRole("button", {name: "Attach an image or preview file"});
  const mention = composer.getByRole("button", {name: "Address a workspace fleet"});
  const model = composer.getByRole("combobox", {name: "Fleet model"});
  const center = (node: Element) => {
    const box = node.getBoundingClientRect();
    return box.top + box.height / 2;
  };
  const rowCenter = await send.evaluate(center);
  let previousRight = 0;
  for (const control of [attach, mention, model, stop]) {
    expect(Math.abs(await control.evaluate(center) - rowCenter)).toBeLessThanOrEqual(1);
    const {left, right} = await control.evaluate(node => {
      const box = node.getBoundingClientRect();
      return {left: box.left, right: box.right};
    });
    expect(left).toBeGreaterThan(previousRight);
    previousRight = right;
  }
  expect(await send.evaluate(node => node.getBoundingClientRect().left)).toBeGreaterThan(previousRight);
  expect(await composer.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  if (isMobile) await page.screenshot({path: info.outputPath("running-app-320px.png"), scale: "css"});

  // Its answer lands. The queued turn behind it is next, so Stop stays for it.
  saved.set(STOP_TURNS.running, {status: "processed", response_text: ANSWER});
  await expect(log.getByText(ANSWER)).toBeVisible();
  await expect(stop).toBeVisible();

  // Stop sends the PATCH for the queued turn, which reads Stopped; no turn runs, so Stop goes.
  await stop.click();
  await expect(log.getByText("Stopped.")).toBeVisible();
  await expect(stop).toHaveCount(0);
  expect(stops).toEqual([{turn: STOP_TURNS.queued, body: {status: "cancelled"}}]);
  expect(errors).toEqual([]);

  if (isMobile) {
    await page.goto(new URL("../../../../../docs/ux.html#conversation", import.meta.url).href);
    const reference = page.locator(".composer");
    await reference.locator("textarea").fill("Check the staging deploy");
    const referenceSend = reference.getByRole("button", {name: "Send message", exact: true});
    await referenceSend.click();
    const referenceStop = reference.getByRole("button", {name: "Stop", exact: true});
    await expect(referenceStop).toBeVisible();
    const referenceCenter = await referenceSend.evaluate(center);
    const referenceModel = reference.getByRole("combobox", {name: "Fleet model"});
    for (const control of [reference.locator('[data-action="attach"]'), reference.locator('[data-action="mention"]'),
      referenceModel, referenceStop]) {
      expect(Math.abs(await control.evaluate(center) - referenceCenter)).toBeLessThanOrEqual(1);
    }
    const modelRight = await referenceModel.evaluate(node => node.getBoundingClientRect().right);
    expect(await referenceModel.locator("selectedcontent").evaluate(node => node.getBoundingClientRect().right)).toBeLessThanOrEqual(modelRight);
    expect(modelRight).toBeLessThan(await referenceStop.evaluate(node => node.getBoundingClientRect().left));
    expect(await reference.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    await referenceStop.scrollIntoViewIfNeeded();
    await page.screenshot({path: info.outputPath("running-reference-320px.png"), scale: "css"});
  }
});
