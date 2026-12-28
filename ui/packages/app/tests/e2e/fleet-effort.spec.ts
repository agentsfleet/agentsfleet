import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, MODEL, TURN_ID, WORKSPACE } from "../helpers/fleet-fixtures";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";

const MODELS_PATH = `/live/v1/workspaces/${WORKSPACE}/models`;
const DIRECT_CREATE_PATH = `/v1/workspaces/${WORKSPACE}/fleets`;
const SHARED_MODEL = {
  ...MODEL, is_default: true,
  reasoning: {levels: ["low", "high", "max"], provider_default: "high", effective_default: "max"},
};

test("reasoning effort inherits the platform choice until a new fleet sets its own value", async ({page, chatProbe}) => {
  let modelReads = 0;
  await page.route(`**${MODELS_PATH}`, route => {
    modelReads++;
    return route.fulfill({json: {items: [SHARED_MODEL], next_cursor: null}});
  });
  await page.goto(`${chatProbe}?newFleet=1`);
  const form = page.getByRole("form", {name: "New fleet composer"});
  const effort = form.getByRole("combobox", {name: "Reasoning effort"});
  await expect(effort).toHaveText("Max · Default");
  await effort.click();
  await expect(page.getByRole("option", {name: "Use model default · Max", exact: true})).toHaveAttribute("data-state", "checked");
  await page.getByRole("option", {name: "Max", exact: true}).click();
  await expect(effort).toHaveText("Max");
  await effort.click();
  await page.getByRole("option", {name: "Use model default · Max", exact: true}).click();
  await effort.click();
  await page.getByRole("option", {name: "Low", exact: true}).click();
  await expect(effort).toHaveText("Low");
  await effort.click();
  await page.getByRole("option", {name: "Use model default · Max", exact: true}).click();
  await expect(effort).toHaveText("Max · Default");
  await effort.click();
  await page.getByRole("option", {name: "High", exact: true}).click();
  expect(modelReads).toBe(1);
  await form.getByRole("textbox").fill("Check the latest build.");
  const [request] = await Promise.all([
    page.waitForRequest(request => request.method() === "POST" && new URL(request.url()).pathname === DIRECT_CREATE_PATH),
    form.getByRole("button", {name: "Send", exact: true}).click(),
  ]);
  expect(request.postDataJSON()).toMatchObject({model_ref: MODEL.ref, reasoning_effort: "high"});
});

test("resending an unconfirmed create keeps its original effort", async ({page, chatProbe}) => {
  const creates: unknown[] = [];
  await page.route(`**${MODELS_PATH}`, route => route.fulfill({json: {items: [SHARED_MODEL], next_cursor: null}}));
  await page.route(`**${DIRECT_CREATE_PATH}`, route => {
    if (route.request().method() !== "POST") return route.fallback();
    creates.push(route.request().postDataJSON());
    if (creates.length === 1) return route.abort("connectionreset");
    return route.continue();
  });
  await page.goto(`${chatProbe}?newFleet=1`);
  const form = page.getByRole("form", {name: "New fleet composer"});
  const effort = form.getByRole("combobox", {name: "Reasoning effort"});
  await effort.click();
  await page.getByRole("option", {name: "Low", exact: true}).click();
  await form.getByRole("textbox").fill("Check the latest build.");
  await form.getByRole("button", {name: "Send", exact: true}).click();
  const resend = page.getByRole("button", {name: "Resend", exact: true});
  await expect(resend).toBeVisible();
  await effort.click();
  await page.getByRole("option", {name: "High", exact: true}).click();
  await resend.click();
  await expect.poll(() => creates.length).toBe(2);
  expect(creates[0]).toMatchObject({model_ref: MODEL.ref, reasoning_effort: "low"});
  expect(creates[1]).toEqual(creates[0]);
});

test("an unavailable effort adds one quiet notice to the completed reply, live and after reload", async ({page, chatProbe}) => {
  const answer = "The release is ready.";
  const notice = "Medium is unavailable. Used model default (High).";
  const start = {actor: "steer:fixture-owner", event_type: "chat", message: "Review the release.", created_at: SCHEDULE_TURN.created_at};
  const saved = {...SCHEDULE_TURN, ...start, turn_id: TURN_ID, fleet_id: FLEET_ID, workspace_id: WORKSPACE,
    request_json: JSON.stringify({message: start.message}), response_text: answer, tool_calls: null, status: "processed",
    effort_fallback: {requested: "medium", default_level: "high"}};
  let done = false;
  let modelReads = 0;
  page.on("request", request => {if (new URL(request.url()).pathname === MODELS_PATH) modelReads++;});
  await page.route("**/fleets/*/messages?*", route => route.fulfill({json: {items: done ? [saved] : [], next_cursor: null}}));
  await page.goto(chatProbe + "?restoreChat=1");
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  const initialReads = modelReads;
  const send = async (kind: string, fields: object) => {
    expect((await page.request.post(transport, {data: {kind, turn_id: TURN_ID, fencing_token: "1", ...fields}})).ok()).toBe(true);
  };
  const reply = page.getByRole("log", {name: "Chat"}).locator('[data-role="assistant"]');
  await send("turn_received", start);
  await send("chunk", {text_kind: "answer", text: answer, stream_start: true, stream_contiguous: true, stream_seq: 0});
  await expect(reply.getByText(answer, {exact: true})).toBeVisible();
  await expect(reply.getByText(notice)).toHaveCount(0);
  done = true;
  await send("turn_complete", {...saved, final_reply: answer, pending_approvals: 0, fleet_status: "active"});
  await expect(reply.getByText(notice, {exact: true})).toBeVisible();
  await expect(reply.locator(".fleet-markdown")).toHaveText(answer);
  await expect(reply.getByRole("alert")).toHaveCount(0);
  expect(modelReads).toBe(initialReads);
  await page.reload();
  await expect(reply.getByText(notice, {exact: true})).toBeVisible();
  await expect(reply.locator(".fleet-markdown")).toHaveText(answer);
});
