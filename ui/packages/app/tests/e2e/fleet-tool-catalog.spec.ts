import { test } from "./fixtures/chat-probe";
import { verifyFleetToolVisuals } from "./fixtures/fleet-tool-visuals";
import { expect, type Locator } from "@playwright/test";
import { assignmentPreview, fullAssignment } from "@/tests/helpers/subagent-title-comparison";

for (const scenario of ["catalog", "linkwarden"] as const) {
  test(`actual Fleet chat renders every ${scenario} receipt at the current viewport`, async ({page, chatProbe}, info) => {
    test.setTimeout(120_000);
    await verifyFleetToolVisuals(page, chatProbe, info, scenario);
  });
}

test("the title comparison hand-back, wait receipt and sidebar preserve the recorded report and full assignment", async ({page, chatProbe}, info) => {
  let reads = 0;
  await page.route("**/items/1%3A1", route => {
    reads++;
    return route.fulfill({json: {arguments: {message: fullAssignment}, output: '{"agent_id":1}'}});
  });
  for (const scenario of ["title-comparison", "title-code"]) {
    await page.goto(chatProbe + "?alignment=1&toolCases=" + scenario);
    const chat = page.getByRole("log", {name: "Chat"});
    const progress = chat.getByRole("region", {name: "Subagents"});
    await page.getByText("Run activity", {exact: true}).click();
    const sidebar = page.getByRole("complementary", {name: "Summary"}).getByRole("region", {name: "Subagents"});
    await expect(progress.getByText("Subagent 1", {exact: true})).toBeVisible();
    await expect(sidebar.locator("summary")).toContainText("Subagent 1");
    await progress.getByText("Read hand-back", {exact: true}).click();
    await sidebar.locator("summary").click();
    await chat.getByRole("button", {name: /^Tool activity:/}).click();
    const receipt = chat.locator('[data-tool="wait_agent"]');
    await receipt.getByRole("button", {expanded: false}).first().click();
    for (const surface of [progress, receipt, sidebar]) {
      if (scenario === "title-comparison") await expectTitleComparison(surface);
      else await expect(surface.locator("code")).toHaveText("Research: notes");
    }
    if (scenario === "title-comparison") {
      expect(reads).toBe(0);
      for (const surface of [progress, sidebar]) {
        await expect(surface.getByText(assignmentPreview + "…", {exact: true})).toBeVisible();
        const expand = surface.getByRole("button", {name: "Read full assignment"});
        await expand.focus();
        await page.keyboard.press("Enter");
        await expect(surface.getByText(fullAssignment, {exact: true})).toBeVisible();
        await expect(surface.getByRole("button", {name: "Show preview"})).toBeFocused();
      }
      expect(reads).toBe(2);
      await progress.screenshot({path: info.outputPath("linkwarden-title-handback.png"), animations: "disabled"});
    }
  }
});

async function expectTitleComparison(surface: Locator) {
  const list = surface.locator("ol");
  await expect(list).toHaveCSS("list-style-type", "decimal");
  await expect(list.locator(":scope > li")).toHaveCount(3);
  await expect(list.locator("strong")).toHaveText(["Byte-identical:", "First differing position:", "Lengths:"]);
  await expect(list.locator("li").last()).toContainText('ACTUAL "Research notes" = 14 characters. EXPECTED "Research: notes" = 15 characters.');
}
