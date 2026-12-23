import { expect, type Locator, type Route } from "@playwright/test";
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

async function expectComposerRow(controls: Locator[], touch: boolean) {
  let previousRight = 0;
  for (const control of controls) {
    const box = await control.evaluate(node => {
      const form = node.closest("form, .composer");
      const send = form?.querySelector('[aria-label="Send"], [aria-label="Send message"]');
      if (!send) throw new Error("The composer is missing its Send button");
      // A streamed reply can move the whole composer between browser reads.
      const button = node.getBoundingClientRect();
      const anchor = send.getBoundingClientRect();
      return {left: button.left, right: button.right, size: Math.min(button.width, button.height),
        offset: (button.top + button.height / 2) - (anchor.top + anchor.height / 2)};
    });
    expect(Math.abs(box.offset)).toBeLessThanOrEqual(1);
    expect(box.left).toBeGreaterThan(previousRight);
    if (touch) expect(box.size).toBeGreaterThanOrEqual(44);
    previousRight = box.right;
  }
}

test("composer swaps Send for Stop until the user drafts a follow-up", async ({page, chatProbe, isMobile}, info) => {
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

  // An empty running composer gives the primary slot to Stop.
  await expect(stop).toBeVisible();
  const send = page.getByRole("button", {name: "Send", exact: true});
  await expect(send).toHaveCount(0);
  const draft = composer.getByRole("textbox");
  await draft.fill("Keep this follow-up");
  await expect(send).toBeEnabled();
  const attach = composer.getByRole("button", {name: "Attach files"});
  const mention = composer.getByRole("button", {name: "Address a workspace fleet"});
  const model = composer.getByRole("combobox", {name: "Fleet model"});
  await expect(stop).toHaveCount(0);
  await expectComposerRow([attach, mention, model, send], isMobile);
  expect(await composer.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  if (isMobile) {
    const selectedModel = "Claude Sonnet 4.7 Extended Thinking";
    await expect(model).toHaveAccessibleDescription(selectedModel);
    await expect(model.locator('[data-composer-part="model-name"]')).not.toHaveCSS("width", "1px");
    await model.click();
    await expect(page.getByRole("option", {name: selectedModel})).toBeVisible();
    await page.keyboard.press("Escape");
    await page.screenshot({path: info.outputPath("running-app-320px.png"), scale: "css"});
  }

  // Its answer lands. The queued turn behind it is next, so Stop stays for it.
  saved.set(STOP_TURNS.running, {status: "processed", response_text: ANSWER});
  await expect(log.getByText(ANSWER)).toBeVisible();
  await expect(draft).toHaveValue("Keep this follow-up");
  await expect(stop).toHaveCount(0);
  await draft.clear();
  await expect(send).toHaveCount(0);
  await expect(stop).toBeVisible();

  // Stop sends the PATCH for the queued turn, which reads Stopped; no turn runs, so Stop goes.
  await stop.click();
  await expect(log.getByText("Stopped.")).toBeVisible();
  await expect(stop).toHaveCount(0);
  await expect(draft).toHaveValue("");
  await expect(send).toBeVisible();
  expect(stops).toEqual([{turn: STOP_TURNS.queued, body: {status: "cancelled"}}]);
  expect(errors).toEqual([]);

  if (isMobile) {
    // Hold the reference's simulated turn while measuring its running controls.
    const time = new Date("2026-11-15T12:00:00Z");
    await page.clock.install({time});
    await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
    const referenceUrl = new URL("/human_app.html", chatProbe);
    await page.route(referenceUrl.href, route => route.fulfill({
      path: new URL("../../../../../docs/human_app.html", import.meta.url).pathname,
    }));
    await page.goto(referenceUrl.href + "#conversation");
    const reference = page.locator(".composer");
    await reference.locator("textarea").fill("Check the staging deploy");
    const referenceSend = reference.getByRole("button", {name: "Send message", exact: true});
    await referenceSend.click();
    const referenceStop = reference.getByRole("button", {name: "Stop", exact: true});
    await expect(referenceStop).toBeVisible();
    await expect(referenceSend).toBeHidden();
    await reference.locator("textarea").fill("Keep this follow-up");
    await expect(referenceSend).toBeVisible();
    await expect(referenceStop).toBeHidden();
    const referenceModel = reference.getByRole("combobox", {name: "Fleet model"});
    await expectComposerRow([reference.locator('[data-action="attach"]'), reference.locator('[data-action="mention"]'),
      referenceModel, referenceSend], true);
    await expect(referenceModel).toHaveAccessibleDescription("MiniMax M3.1 Flash");
    await expect(referenceModel).not.toHaveCSS("color", "rgba(0, 0, 0, 0)");
    const modelRight = await referenceModel.evaluate(node => node.getBoundingClientRect().right);
    expect(await referenceModel.locator("selectedcontent").evaluate(node => node.getBoundingClientRect().right)).toBeLessThanOrEqual(modelRight);
    expect(modelRight).toBeLessThan(await referenceSend.evaluate(node => node.getBoundingClientRect().left));
    expect(await reference.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    await referenceSend.scrollIntoViewIfNeeded();
    await page.screenshot({path: info.outputPath("running-reference-320px.png"), scale: "css"});
    const nextModel = await referenceModel.locator("option:not(:checked):not(:disabled)").first().innerText();
    await referenceModel.selectOption({label: nextModel});
    await expect(referenceModel).toHaveAccessibleDescription(nextModel);
    await reference.locator("textarea").clear();
    await expect(referenceStop).toBeVisible();
    await expect(referenceSend).toBeHidden();
    await page.clock.runFor(4_000);
    await expect(referenceStop).toBeHidden();
    await expect(referenceModel).not.toHaveCSS("color", "rgba(0, 0, 0, 0)");
  }
});
