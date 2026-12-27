import { detail, DURABLE_TASK_IDS, summary } from "@/tests/helpers/task-reads";
import { expect, type Locator, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("stopped tasks explain what happened and can resume", async ({page, chatProbe, isMobile}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  const blocked = {...summary(DURABLE_TASK_IDS[0], "blocked"), title: "Fix the title check on PR #11"};
  const tasks = [blocked, summary(DURABLE_TASK_IDS[1])];
  const target = {kind: "existing_pr" as const, repository: "agentsfleet/linkwarden", number: 11, branch: "repair",
    head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/agentsfleet/linkwarden/pull/11"};
  await page.route("**/durable_tasks**", route => {
    const pathname = new URL(route.request().url()).pathname;
    const task = tasks.find(item => pathname.endsWith(item.id));
    if (task === blocked && route.request().method() === "PATCH") {
      expect(route.request().postDataJSON()).toEqual({state: "ready", expected_generation: 1});
      blocked.status = "ready";
      blocked.generation++;
      blocked.resource_version++;
    }
    const saved = task && detail(task);
    if (saved && task === blocked) {saved.context.target = target; saved.context.checkpoint_id = task.id;}
    return route.fulfill({json: saved ?? {items: tasks, next_cursor: null}, headers: {etag: `"${"a".repeat(64)}"`}});
  });
  await page.goto(chatProbe + "?taskProgress=1&stoppedRun=1");
  const card = page.locator("[data-task-card]").first();
  await expect(card.getByTestId("task-run-state")).toHaveText("Stopped");
  await expect(card.getByText("The goal check couldn’t finish because the run summary was cut off.")).toBeVisible();
  await expect(card.getByText("Progress saved. You can try again from here.", {exact: true})).toBeVisible();
  await expect(card.getByText("2 of 2 steps done", {exact: true})).toBeVisible();
  await expect(card.getByText("2 used · 1 didn’t work", {exact: true})).toBeVisible();
  await expect(card.getByText("24 bytes acknowledged", {exact: false})).toBeHidden();
  await card.locator("summary").filter({hasText: "Goal and checks"}).press("Enter");
  const link = card.getByRole("link", {name: "agentsfleet/linkwarden #11"});
  await expect(link).toHaveAttribute("href", target.url);
  for (const width of isMobile ? [393, 320] : [1440]) {
    await page.setViewportSize({width, height: 844});
    for (const item of [link, card.getByRole("button", {name: "Try again"}), card.getByRole("button", {name: "Cancel"})]) {
      await expect(item).toBeVisible();
      expect(await item.evaluate(node => {
        const rect = node.getBoundingClientRect();
        return rect.left >= 0 && rect.right <= window.innerWidth && node.scrollWidth <= node.clientWidth;
      })).toBe(true);
    }
  }
  const resume = card.getByRole("button", {name: "Try again"});
  const resumed = page.waitForResponse(response => response.url().endsWith(blocked.id) && response.request().method() === "PATCH");
  await resume.press("Enter");
  expect((await resumed).ok()).toBe(true);
  await expect(card.getByTestId("task-run-state")).toHaveText("Queued");
  await expect(card.getByText("The goal check couldn’t finish because the run summary was cut off.")).toBeVisible();
  await expect(card.getByRole("button", {name: "Pause", exact: true})).toBeEnabled();
  await expect(card.getByRole("button", {name: "Try again"})).toHaveCount(0);
  await expect(card.getByRole("button", {name: /Fix the title check on PR #11 Queued/})).toBeFocused();
});

test("technical details keeps every entry and its Copy button reachable by keyboard", async ({page, chatProbe, isMobile}) => {
  await page.setViewportSize({width: isMobile ? 393 : 1440, height: 844});
  await page.goto(chatProbe + "?alignment=1&toolCases=linkwarden");
  const activity = page.getByRole("region", {name: "Task activity", exact: true});
  const disclosure = activity.getByText("Technical details (4 entries)");
  await expect(disclosure).toBeVisible();
  await expect(activity.getByRole("listitem")).toHaveCount(0);
  await disclosure.press("Enter");
  await expect(activity.getByRole("listitem")).toHaveCount(4);
  await expect(activity.getByRole("button", {name: "Copy output"})).toBeVisible();
  await disclosure.press("Enter");
  await expect(activity.getByRole("listitem")).toHaveCount(0);
});

test("task replies stack mobile status labels and expose the question card", async ({ page, chatProbe, isMobile }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: isMobile ? 393 : 1440, height: 844 });
  const repair = "Fix the title check on PR #11";
  const tasks = [{...summary(DURABLE_TASK_IDS[0], "running"), title: "lint-fixer"}, {...summary(DURABLE_TASK_IDS[1], "waiting"), title: repair}];
  await page.route("**/durable_tasks**", route => {
    const id = new URL(route.request().url()).pathname.split("/").at(-1);
    const task = tasks.find(task => task.id === id);
    if (task && route.request().method() === "PATCH") {
      expect(route.request().postDataJSON()).toEqual({state: "paused", expected_generation: 1});
      task.status = "paused";
      task.generation++;
      task.resource_version++;
    }
    return route.fulfill({json: task ? detail(task) : {items: tasks, next_cursor: null}, headers: {etag: `"${"a".repeat(64)}"`}});
  });
  await page.goto(`${chatProbe}?taskProgress=1`);

  const blocks = page.locator("[data-task-card]");
  await expect(blocks).toHaveCount(2);

  const first = blocks.nth(0);
  const progress = first.getByRole("region", {name: "Run progress"});
  await expect(progress.getByText("Step 2 of 2", {exact: true})).toBeVisible();
  await expect(progress.getByText("Fix the remaining errors", {exact: true})).toBeVisible();
  await expect(progress.getByText("Saving progress", {exact: true})).toBeVisible();
  await verifyTaskControls(page, first, isMobile);

  const second = blocks.nth(1);
  const repairTitle = second.getByTestId("task-run-title");
  await expect(repairTitle).toHaveText(repair);
  expect(await repairTitle.evaluate(node => node.clientHeight <= Number.parseFloat(getComputedStyle(node).lineHeight))).toBe(true);
  await expect(second.getByTestId("task-run-state")).toHaveText("Waiting");
  const update = second.locator("xpath=ancestor::*[@data-role='assistant']");
  await expect(update.getByText(/Published commit 2222222; waiting on ci\/tests/)).toBeVisible();
  const taskSummary = page.getByRole("region", {name: "Durable tasks"});
  await taskSummary.getByRole("button", {name: "Latest update"}).last().click();
  await expect(update.locator("[data-task-update]")).toBeFocused();

  await verifyQuestionCard(page);
});

async function verifyQuestionCard(page: Page) {
  await expect(page.getByText("Should lint-fixer upgrade eslint to v9 or pin v8?", {exact: true})).toHaveCount(1);
  const question = page.getByRole("region", {name: "Question for you"});
  await expect(question.getByText("Should lint-fixer upgrade eslint to v9 or pin v8?")).toBeVisible();
  const reference = await page.context().newPage();
  await reference.goto(new URL("../../../../../docs/human_app.html#linkwarden-question", import.meta.url).href);
  const sample = reference.getByRole("region", {name: "Question for you"});
  for (const [theme, neutral] of [["dark", "rgb(209, 214, 223)"], ["light", "rgb(65, 77, 92)"]] as const) {
    for (const surface of [page, reference]) {
      await surface.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    }
    for (const heading of [question.getByRole("heading"), sample.locator(".inline-chat-label")]) {
      await expect(heading).toHaveCSS("color", neutral);
      await expect(heading.locator("svg")).toHaveCSS("color", neutral);
    }
    await expect(question).toHaveCSS("border-top-color", await sample.evaluate(node => getComputedStyle(node).borderTopColor));
    await expect(question).toHaveCSS("background-color", await sample.evaluate(node => getComputedStyle(node).backgroundColor));
  }
  await reference.close();
}

test("replies from a later task update or Summary focus the same composer and preserve its draft", async ({page, chatProbe, isMobile}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.setViewportSize({width: isMobile ? 393 : 1440, height: 844});
  const tasks = [{...summary(DURABLE_TASK_IDS[0], "running"), title: "lint-fixer"}, {...summary(DURABLE_TASK_IDS[1], "waiting"), title: "test-fixer"}];
  await page.route("**/durable_tasks**", route => {
    const task = tasks.find(item => route.request().url().endsWith(item.id));
    if (!task) return route.fulfill({json: {items: tasks, next_cursor: null}});
    const saved = detail(task);
    saved.context.objective = task === tasks[0] ? "Fix the 14 lint errors on PR #88." : "Fix flaky checkout tests on PR #88. Ask before merging.";
    return route.fulfill({json: saved});
  });
  await page.goto(chatProbe + "?taskProgress=1&reply=1");
  const chat = page.getByRole("log", {name: "Chat"});
  const update = chat.locator("[data-role=assistant]").filter({hasText: "Two checks passed"});
  const work = page.getByRole("region", {name: "Durable tasks"});
  await expect(work.getByText("Two checks passed. Should I merge now?")).toBeVisible();
  await expect(chat.locator("[data-task-card]")).toHaveCount(2);
  await expect(update.locator("[data-task-update]")).toHaveText("test-fixer");
  await expect(update.getByRole("button", {name: "Quote reply"})).toBeVisible();
  if (isMobile) await page.getByRole("button", {name: "Summary", exact: true}).click();
  const latest = work.getByRole("button", {name: "Latest update"}).last();
  await expect(latest).toHaveAccessibleDescription("test-fixer");
  await latest.click();
  await expect(update.locator("[data-task-update]")).toBeFocused();
  const composer = page.getByPlaceholder("Message your fleet…");
  await composer.fill("Wait for approval.");
  await update.getByRole("button", {name: "Reply to task"}).click();
  await expect(composer).toBeFocused();
  await expect(page.getByText("Replying to test-fixer")).toBeVisible();
  await page.getByRole("button", {name: "Cancel task reply"}).click();
  await expect(composer).toHaveValue("Wait for approval.");
  if (isMobile) await page.getByRole("button", {name: "Summary", exact: true}).click();
  await work.getByRole("button", {name: "Reply to task"}).first().click();
  await expect(page.getByText("Replying to lint-fixer")).toBeInViewport();
  await expect(composer).toBeFocused();
  await expect(composer).toHaveValue("Wait for approval.");
});

async function verifyTaskControls(page: Page, first: Locator, isMobile: boolean) {
  await expect(first).toHaveCSS("border-top-width", "0px");
  await expect(first).toHaveCSS("border-left-width", "0px");
  await expect(first).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(first.getByTestId("task-run-title")).toHaveText("lint-fixer");
  await expect(first.getByTestId("task-run-state")).toHaveText("Working");
  // Both boxes are read in one frame: the thread may still be scrolling to its end.
  const {title, state} = await first.evaluate(node => {
    const box = (id: string) => {
      const rect = node.querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect();
      return rect ? {x: rect.x, y: rect.y, height: rect.height} : undefined;
    };
    return {title: box("task-run-title"), state: box("task-run-state")};
  });
  if (!title || !state) throw new Error("Missing task title or status");
  if (isMobile) {
    expect(state.y).toBeGreaterThanOrEqual(title.y + title.height);
    expect(state.x).toBeCloseTo(title.x, 0);
  } else {
    expect(state.x).toBeGreaterThan(title.x);
    expect(state.y + state.height / 2).toBeCloseTo(title.y + title.height / 2, 0);
  }
  const reply = first.locator("xpath=ancestor::*[@data-role='assistant']");
  await expect(reply.getByText(/Fixed 9 of 14 lint errors; next src\/api/)).toBeVisible();

  const heading = first.getByRole("button", {name: "lint-fixer Working"});
  await expect(heading).toHaveAttribute("aria-expanded", "true");
  await heading.click();
  await expect(reply.getByText(/Fixed 9 of 14/)).toBeVisible();
  await page.getByRole("region", {name: "Durable tasks"}).getByRole("button", {name: "lint-fixer In progress"}).click();
  await expect(heading).toBeFocused();
  await expect(heading).toHaveAttribute("aria-expanded", "true");
  const goal = first.locator("summary").filter({hasText: "Goal and checks"});
  await goal.click();
  const headingBox = await first.getByRole("heading", {name: "Goal", exact: true}).boundingBox();
  const triggerBox = await goal.boundingBox();
  if (!headingBox || !triggerBox) throw new Error("Missing goal heading or disclosure");
  expect(headingBox.x - triggerBox.x).toBeCloseTo(24, 0);
  const edit = first.getByRole("button", {name: /^Edit completion check 1/});
  await edit.click();
  await page.keyboard.press("Escape");
  await expect(edit).toBeFocused();
  const pause = first.getByRole("button", {name: "Pause"});
  if (isMobile) expect((await pause.boundingBox())?.height).toBeGreaterThanOrEqual(44);
  await pause.focus();
  await pause.press("Enter");
  await expect(first.getByRole("button", {name: "Resume"})).toBeVisible();
  await expect(first.getByRole("button", {name: "lint-fixer Paused"})).toBeFocused();
}
