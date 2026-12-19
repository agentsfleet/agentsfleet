import { detail, DURABLE_TASK_IDS, summary } from "@/tests/helpers/task-reads";
import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("task replies keep their labels inline and expose the question card", async ({ page, chatProbe, isMobile }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: isMobile ? 390 : 1280, height: 844 });
  const tasks = [{...summary(DURABLE_TASK_IDS[0], "running"), title: "lint-fixer"}, {...summary(DURABLE_TASK_IDS[1], "waiting"), title: "test-fixer"}];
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

  const blocks = page.getByTestId("task-run-block");
  await expect(blocks).toHaveCount(2);

  const first = blocks.nth(0);
  await expect(first).toHaveCSS("border-top-width", "0px");
  await expect(first).toHaveCSS("border-left-width", "0px");
  await expect(first).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(first.getByTestId("task-run-title")).toHaveText("lint-fixer");
  await expect(first.getByTestId("task-run-state")).toHaveText("In progress");
  await expect(first.getByText(/Fixed 9 of 14 lint errors; next src\/api/)).toBeVisible();

  const heading = first.getByRole("button", {name: "lint-fixer In progress"});
  await expect(heading).toHaveAttribute("aria-expanded", "true");
  await heading.click();
  await expect(first.getByText(/Fixed 9 of 14/)).toBeVisible();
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

  const second = blocks.nth(1);
  await expect(second.getByTestId("task-run-title")).toHaveText("test-fixer");
  await expect(second.getByTestId("task-run-state")).toHaveText("Waiting");
  await expect(second.getByText(/Published commit 2222222; waiting on ci\/tests/)).toBeVisible();

  await expect(page.getByText("Should lint-fixer upgrade eslint to v9 or pin v8?", {exact: true})).toHaveCount(1);
  await expect(
    page.getByRole("region", {name: "Question for you"}).getByText("Should lint-fixer upgrade eslint to v9 or pin v8?"),
  ).toBeVisible();
});
