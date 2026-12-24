import {expect, test} from "@playwright/test";

const prototype = (route = "linkwarden-restore") =>
  new URL("../../../../../docs/human_app.html#" + route, import.meta.url).href;

test("a new fleet uses its override and the next draft starts at workspace default", async ({page}) => {
  await page.goto(prototype("empty"));
  const picker = page.getByLabel("Fleet model", {exact: true});
  await expect(picker).toHaveValue("");
  await picker.selectOption("GPT-4.1");
  await page.getByRole("textbox", {name: "Describe your new fleet"}).fill("Check the latest build.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(picker).toHaveValue("GPT-4.1");
  await page.locator(".rail").getByRole("button", {name: "New fleet", exact: true}).click();
  await expect(picker).toHaveValue("");
});

test("a tool failure remains in the details while the fleet is thinking", async ({page}) => {
  const example = new URL(prototype("chat-running"));
  example.searchParams.set("tool-retry", "1");
  await page.goto(example.href);
  const sample = page.getByRole("log", {name: "Sample run"});
  await expect(sample.getByText("Thinking", {exact: true})).toBeVisible();
  await expect(page.getByRole("region", {name: "Needs attention"})).toHaveCount(0);
  const tools = sample.locator('details[aria-label="Tool results"]');
  await tools.locator(":scope > summary").press("Enter");
  await tools.locator('[data-tool="shell"] > summary').press("Enter");
  await expect(tools.getByText("1 test failed", {exact: true})).toBeVisible();
});

test("chat states are visible together within the fleet while its draft stays put", async ({page, context}) => {
  await page.goto(prototype("chat-outcomes"));
  const draft = page.getByRole("textbox", {name: "Message Chat outcomes"});
  const editor = await draft.elementHandle();
  await draft.fill("Keep this draft while I review.");
  await page.locator(".fleet-example-group > summary").filter({hasText: "Chat states"}).press("Enter");

  const examples = [
    ["queued", "Queued"], ["running", "Working"], ["context", "Compacting conversation context"],
    ["active", "Re-running the title regression"], ["writing", "The title regression passed on the latest pull request head."],
    ["question", "Question for you"], ["failure", "The test runner stopped responding"],
    ["reconnect", "The last update was for the title regression"], ["resumed", "Waiting for the next update"],
    ["stopped", "Run stopped."], ["settled", "The result is ready for review."],
  ] as const;
  for (const [state, text] of examples) {
    const example = page.locator(`[data-embedded-case="chat-${state}"]`);
    await expect(example).toContainText(text);
    await expect(example).toBeVisible();
  }
  const thinking = page.getByRole("region", {name: "When reasoning arrives"});
  await expect(thinking.getByText("Thinking", {exact: true})).toBeVisible();
  const results = thinking.locator('details[aria-label="Tool results"]');
  await results.locator(":scope > summary").press("Enter");
  await results.locator('[data-tool="shell"] > summary').press("Enter");
  await expect(results.getByText("1 test failed", {exact: true})).toBeVisible();

  const history = page.locator('[data-embedded-case="chat-history"]');
  await expect(history.locator(".review-history-turn")).toHaveCount(0);
  await history.getByText("Show 400 earlier messages", {exact: true}).press("Enter");
  await expect(history.locator(".review-history-turn")).toHaveCount(400);
  await expect(draft).toHaveValue("Keep this draft while I review.");
  expect(await editor!.evaluate(input => input === document.querySelector("#message"))).toBe(true);
  await expect(page).toHaveURL(prototype("chat-outcomes"));
  expect(context.pages()).toHaveLength(1);
});

test("the question uses amber in chat and Summary while a failure stays red", async ({page}) => {
  for (const [theme, amber, red] of [
    ["dark", "rgb(223, 182, 152)", "rgb(255, 182, 187)"],
    ["light", "rgb(134, 81, 46)", "rgb(149, 60, 73)"],
  ] as const) {
    await page.goto(prototype("chat-question"));
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    const prompt = page.getByRole("region", {name: "Question for you", exact: true});
    await expect(prompt.getByText("Question for you", {exact: true})).toHaveCSS("color", amber);
    const attention = page.locator("#review-summary-top .summary-label").first();
    await expect(attention).toHaveCSS("color", amber);
    await page.goto(prototype("chat-failure"));
    await expect(attention).toHaveCSS("color", red);
  }
});

test("the recovery example shows the last known work and requires fresh evidence after reconnect", async ({page}) => {
  await page.goto(prototype("chat-reconnect"));
  const sample = page.getByRole("log", {name: "Sample run"});
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  await expect(summary.getByRole("region", {name: "Needs attention"})).toContainText("Reconnect live updates");
  await page.locator("#review-connection-notice").getByRole("button", {name: "Reconnect"}).press("Enter");
  await expect(sample).toContainText("Waiting for the next update");
  await expect(sample).toContainText("Re-running the title regression");
  await page.goto(prototype("chat-failure"));
  await expect(summary.getByRole("region", {name: "Needs attention"})).toContainText("interrupted title check");
});

test("a sample run shows queued, tool activity, arriving text and completion in place", async ({page}) => {
  const at = new Date("2026-12-08T11:44:00Z");
  await page.clock.install({time: at});
  await page.clock.pauseAt(new Date(at.valueOf() + 1000));
  await page.goto(prototype());
  const draft = page.getByRole("textbox", {name: "Message Restore and verify"});
  await draft.fill("Keep this draft while I review.");
  await page.getByRole("button", {name: "Play sample run"}).press("Enter");
  const sample = page.getByRole("log", {name: "Sample run"});
  await expect(sample).toContainText("Queued");
  await page.clock.runFor(1200);
  await expect(sample).toContainText("Working");
  await expect(sample.getByText("Plan", {exact: true})).toHaveCount(0);
  await page.clock.runFor(1000);
  await expect(sample).toContainText("Re-running the title regression");
  await expect(sample.locator("#review-turn-body")).toBeInViewport();
  await page.clock.runFor(1800);
  await expect(sample.locator("#review-stream-text")).toContainText("latest pull request head");
  await page.clock.runFor(1200);
  await expect(sample).toContainText("The result is ready for review.");
  await expect(draft).toHaveValue("Keep this draft while I review.");
  await expect(page.getByRole("complementary", {name: "Fleet summary"}).getByRole("region", {name: "Changes", exact: true})).toBeVisible();
});
