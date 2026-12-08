import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("task replies keep their labels inline and expose the question card", async ({ page, chatProbe, isMobile }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: isMobile ? 390 : 1280, height: 844 });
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

  const second = blocks.nth(1);
  await expect(second.getByTestId("task-run-title")).toHaveText("test-fixer");
  await expect(second.getByTestId("task-run-state")).toHaveText("Waiting");
  await expect(second.getByText(/Published commit 2222222; waiting on ci\/tests/)).toBeVisible();

  await expect(page.getByText("Should lint-fixer upgrade eslint to v9 or pin v8?", {exact: true})).toHaveCount(1);
  await expect(
    page.getByRole("region", {name: "Question for you"}).getByText("Should lint-fixer upgrade eslint to v9 or pin v8?"),
  ).toBeVisible();
});
