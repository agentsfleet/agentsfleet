import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { captureFleetReceipt } from "./fixtures/fleet-receipt-screenshot";
import { catalogToolCases, linkwardenToolCases } from "../../../../../tests/fixtures/fleet-tool-cases";

const screenshotTools = new Set(["request_access", "exec_command", "file_write", "http_request", "update_plan", "trigger_list", "wait_agent", "propose_change"]);

for (const [scenario, tools] of [["catalog", catalogToolCases], ["linkwarden", linkwardenToolCases]] as const) {
  test(`actual Fleet chat renders every ${scenario} receipt at the current viewport`, async ({page, chatProbe}, info) => {
    test.setTimeout(120_000);
    await page.emulateMedia({reducedMotion: "reduce"});
    await page.goto(`${chatProbe}?alignment=1&toolCases=${scenario}`);
    const column = page.getByRole("log", {name: "Chat"});
    await column.getByRole("button", {name: /^Tool activity:/}).click();
    const rows = column.locator("li[data-tool]");
    await expect(rows).toHaveCount(tools.length);
    await expect(rows.locator("[data-tool-duration]")).toHaveCount(0);
    for (const [index, tool] of tools.entries()) {
      const cell = rows.nth(index);
      const control = cell.getByRole("button", {expanded: false}).first();
      await expect(cell).toHaveAttribute("data-tool", tool.name);
      await expect(control).toContainText(tool.label);
      await expect(control.locator("[data-tool-bullet]")).toBeVisible();
      await control.click();
      const geometry = await cell.evaluate(node => {
        const column = node.closest('[role="log"]')!.getBoundingClientRect();
        const row = node.getBoundingClientRect();
        return {inside: row.left >= column.left - 1 && row.right <= column.right + 1, scrollsAcross: node.scrollWidth > node.clientWidth + 1};
      });
      expect(geometry, tool.name).toEqual({inside: true, scrollsAcross: false});
      await expect(cell).not.toContainText("{}");
      if (screenshotTools.has(tool.name)) {
        await captureFleetReceipt(cell, info, `${index}-${tool.name}`);
      }
      await cell.getByRole("button", {expanded: true}).first().click();
    }
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });
}
