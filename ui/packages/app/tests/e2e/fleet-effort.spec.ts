import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { MODEL, WORKSPACE } from "../helpers/fleet-fixtures";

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
