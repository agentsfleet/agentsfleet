import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("MCP chat opens recorded tool names and scoped results on demand", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?alignment=1&toolCases=mcp");
  await page.getByRole("button", {name: /^Tool activity:/}).click();
  const search = page.locator('[data-tool="tool_search"]');
  await search.getByRole("button", {expanded: false}).click();
  await expect(search.getByRole("listitem")).toContainText("mcp__linear__list_issues");
  const call = page.locator('[data-tool="mcp__linear__list_issues"]');
  await call.getByRole("button", {expanded: false}).click();
  await expect(call).toContainText("linear · list issues");
  await call.getByText("Arguments", {exact: true}).click();
  await expect(call).toContainText("regression");
  await call.getByText("Result", {exact: true}).click();
  await expect(call).toContainText("Restore check");
  await expect(call).not.toContainText("sensitive-fixture");
});
