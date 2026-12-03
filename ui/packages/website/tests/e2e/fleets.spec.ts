import { expect, test } from "@playwright/test";

test.use({ javaScriptEnabled: false });

test("the agent guide serves authorization, operations and the response contract as HTML", async ({ page }) => {
  await page.goto("/agents");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Connect another AI agent to your fleet");
  await expect(page.getByText("Bearer <api_key>", { exact: true })).toBeVisible();
  const code = page.getByText("Bearer <api_key>", { exact: true });
  expect(await code.evaluate(async node => {
    const loaded = await document.fonts.load('16px "Commit Mono"', node.textContent ?? "");
    return loaded.length > 0 && getComputedStyle(node).fontFamily.startsWith('"Commit Mono"');
  })).toBe(true);
  const job = page.getByRole("region", { name: "Send a job and read the reply" });
  await expect(job).toContainText("POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  await expect(job).toContainText("GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  await expect(job).toContainText("turn_id");
  await expect(job).toContainText("operation_id");
  await expect(job).toContainText("Match that ID and read response_text");
  await expect(job).toContainText("same sender");
  await expect(page.getByRole("link", { name: "OpenAPI specification" })).toHaveAttribute("href", "/openapi.json");
  await expect(page.getByRole("region", { name: "Read saved notes" })).toContainText("/{fleet_id}/memories");
  await expect(page.getByRole("contentinfo")).toBeVisible();
});
