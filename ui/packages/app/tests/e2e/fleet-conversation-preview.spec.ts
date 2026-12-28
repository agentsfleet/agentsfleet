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

test("the DeepSeek picker starts at High and clears a saved level on model change", async ({page}) => {
  await page.goto(prototype("empty"));
  const models = page.getByLabel("Fleet model", {exact: true});
  const effort = page.getByRole("button", {name: "Reasoning effort", exact: true});
  await models.selectOption("DeepSeek V4.1 Flash");
  await expect(effort).toHaveAccessibleDescription("High");
  await effort.click();
  const choices = page.getByRole("group", {name: "Effort choices"});
  await expect(choices.getByRole("button")).toHaveCount(3);
  await expect(choices.getByRole("button", {pressed: true})).toContainText("High");
  await choices.getByRole("button", {name: "Max"}).click();
  await expect(effort).toHaveAccessibleDescription("Max");
  await models.selectOption("DeepSeek V4.1 Flash 1214");
  await expect(effort).toHaveAccessibleDescription("High");
  await effort.click();
  await choices.getByRole("button", {name: "Low"}).click();
  await effort.click();
  await choices.getByRole("button", {name: "Use model default"}).click();
  await expect(effort).toHaveAccessibleDescription("High");
  await models.selectOption("GPT-4.1");
  await expect(effort).toHaveCount(0);
});

for (const [scenario, setup, action] of [
  ["disconnected", "Connect a repository provider", "Connect GitLab"],
  ["no-access", "Manage repository access", "Grant repository access"],
] as const) {
  test(`repository setup returns to the draft after ${action}`, async ({page, context, isMobile}) => {
    const url = new URL(prototype("empty"));
    url.searchParams.set("repositories", scenario);
    await page.goto(url.href);
    const draft = page.getByRole("textbox", {name: "Describe your new fleet"});
    await draft.fill("Review the release");
    await page.getByRole("button", {name: setup}).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByRole("searchbox", {name: "Search apps and MCP servers"})).toHaveValue("repositories");
    await page.getByRole("button", {name: action}).click();
    await page.getByRole("button", {name: "Return to New fleet"}).click();
    const picker = page.getByRole("button", {name: "Choose repositories"});
    await expect(picker).toBeFocused();
    await picker.click();
    const dialog = page.getByRole("dialog", {name: "Choose repositories"});
    await dialog.getByRole("checkbox").first().check();
    await expect(dialog).toBeVisible();
    if (isMobile) await page.touchscreen.tap(3, 3);
    else await page.mouse.click(3, 3);
    await expect(dialog).toBeHidden();
    await expect(picker).toBeFocused();
    await picker.click();
    await expect(dialog.getByRole("checkbox").first()).not.toBeChecked();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(draft).toHaveValue("Review the release");
    expect(context.pages()).toHaveLength(1);
  });
}

test("Guffy settles only on the first visit and stays still on reload", async ({page}) => {
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(prototype("empty"));
  const flight = page.locator(".empty-workspace .flight");
  await expect(flight).toHaveCSS("animation-name", "fleet-guffy-settle");
  await page.reload();
  await expect(flight).toHaveCSS("animation-name", "none");
  await page.emulateMedia({forcedColors: "active"});
  await expect(flight).toHaveCSS("animation-name", "none");
  await expect(flight.locator("img")).toHaveCSS("animation-name", "none");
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

test("mixed tool results stay neutral when the task ends blocked", async ({page}) => {
  await page.goto(prototype("chat-blocked"));
  const turn = page.getByRole("region", {name: "Mixed tool results", exact: true});
  const results = turn.locator('details[aria-label="2 tools, 1 command · 1 didn’t work"]');
  const heading = results.locator(":scope > summary");
  const failure = turn.getByText("Your fleet couldn’t complete this request.");
  const errorColor = await failure.evaluate(element => getComputedStyle(element).color);
  await expect(heading).toBeVisible();
  await expect(heading).not.toHaveCSS("color", errorColor);
  await heading.press("Enter");
  const failed = results.locator('details[data-state="Failed"]');
  await failed.locator("summary").press("Enter");
  await expect(failed.getByText("File not found: title-check.log", {exact: true})).toBeVisible();
  await expect(failure).toBeVisible();
});

test("an acknowledged follow-up has a receipt under the message in the preview", async ({page}) => {
  await page.goto(prototype("chat-folded"));
  const turn = page.getByRole("region", {name: "Message receipt", exact: true});
  const message = turn.locator(".user-turn");
  await expect(message.getByText("Include the CI status too.", {exact: true})).toBeVisible();
  await expect(message.locator(".message-meta")).toContainText("Sent to the active run");
  await expect(page.locator("#chat-files ~ #chat-folded")).toHaveCount(1);
  await expect(turn.locator(".assistant-turn")).toHaveCount(0);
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

test("the question uses neutral colors in chat and Summary while a failure stays red", async ({page}) => {
  for (const [theme, questionText, summaryText, red] of [
    ["dark", "rgb(209, 214, 223)", "rgb(182, 190, 203)", "rgb(255, 182, 187)"],
    ["light", "rgb(65, 77, 92)", "rgb(82, 95, 112)", "rgb(149, 60, 73)"],
  ] as const) {
    await page.goto(prototype("chat-question"));
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    const prompt = page.getByRole("region", {name: "Question for you", exact: true});
    await expect(prompt.getByText("Question for you", {exact: true})).toHaveCSS("color", questionText);
    const attention = page.locator("#review-summary-top .summary-label").first();
    await expect(attention).toHaveCSS("color", summaryText);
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

test("addressing another fleet keeps the receipt visible and leaves the active reply stoppable", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width: 320, height: 640});
  const start = new Date("2026-12-25T00:00:00Z");
  await page.clock.install({time: start});
  await page.clock.pauseAt(new Date(start.valueOf() + 1_000));
  await page.goto(prototype("empty"));
  const composer = page.locator("#message");
  await composer.fill("Monitor the release.");
  await composer.press("Enter");
  await expect(page).toHaveURL(/#fleet-1$/);
  await page.locator("#main").evaluate(main => main.scrollTop = main.scrollHeight);
  await composer.fill("@linkwarden-restore Hello");
  await composer.press("Enter");
  await expect(page).toHaveURL(/#fleet-1$/);
  const openChat = page.getByRole("button", {name: "Open chat", exact: true});
  await expect(openChat).toBeInViewport({ratio: 1});
  await expect(page.locator('[data-action="stop-turn"]')).toBeVisible();
  await expect(page.locator("#send-message")).toBeHidden();
  await page.clock.runFor(600);
  await expect(openChat).toBeInViewport({ratio: 1});
  if (isMobile) {
    await page.locator("#main").evaluate(main => { main.scrollTop = 0; });
    await page.clock.runFor(200);
    expect(await page.locator("#main").evaluate(main => main.scrollTop)).toBe(0);
  }
});
