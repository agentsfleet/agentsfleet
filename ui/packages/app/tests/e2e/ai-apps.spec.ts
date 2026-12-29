import { expect, type Locator, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

const resource = "https://mcp-dev.example.test/mcp";

for (const width of [320, 390, 1440]) {
  test(`copies one setup value at a time from Apps & tools by keyboard at ${width}px`, async ({page, chatProbe}) => {
    await page.setViewportSize({width, height: 844});
    await page.route("**/api/ai-apps", route => route.fulfill({json: {resource}}));
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.goto(chatProbe + "?resourcePages=1&resource=apps");
    const shortcut = page.getByRole("button", {name: "Connect your AI agent"});
    await expect(shortcut.locator("[data-app-marks]")).toBeVisible();
    await expect(shortcut.locator("circle")).toHaveCount(3);
    await expect(page.getByRole("heading", {name: "Apps & tools", exact: true})).toBeVisible();
    await expect(page.getByText("Ask a fleet from your AI app", {exact: true})).toHaveCount(0);
    await expect(page.getByRole("button", {name: "Copy setup prompt", exact: true})).toHaveCount(0);
    await expect(page.getByRole("button", {name: "Manual setup", exact: true})).toHaveCount(0);
    const caption = shortcut.getByText("Copy prompt");
    if (width === 1440) await expect(caption).toBeVisible();
    else await expect(caption).toBeHidden();
    expect(await shortcut.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    await shortcut.focus();
    await shortcut.press("Enter");
    const panel = page.getByRole("dialog", {name: "AI app setup"});
    await expect(panel.getByText("Copied. Paste into your AI app.")).toBeVisible();
    await expect(panel.locator("code")).toBeHidden();
    const toggle = panel.locator("summary");
    await expect(toggle.getByText("Show prompt")).toBeVisible();
    await toggle.press("Enter");
    await expect(panel.locator("code")).toBeVisible();
    await expect(toggle.getByText("Hide prompt")).toBeVisible();
    await expect(panel.locator("code")).toHaveText(await page.evaluate(() => navigator.clipboard.readText()));
    await toggle.press("Space");
    await expect(panel.locator("code")).toBeHidden();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain("https://agentsfleet.net/agents");
    expect(await page.evaluate(() => navigator.clipboard.readText())).toContain("Use only this deployment’s MCP server: " + resource);
    await panel.getByRole("button", {name: "Manual setup"}).press("Enter");
    await panel.getByRole("button", {name: "Copy server URL"}).press("Enter");
    await expect(panel.getByText("Copied", {exact: true})).toBeVisible();
    await shortcut.press("Enter");
    await expect(panel).toBeHidden();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(resource);
    await shortcut.press("Enter");
    await expect(panel).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    await expect(shortcut).toBeFocused();
    await shortcut.press("Enter");
    await expect(panel.getByText("Copied. Paste into your AI app.")).toBeVisible();
    await panel.getByRole("button", {name: "Manual setup"}).press("Enter");
    await checkManualSetup(page, panel);
  });
}

async function checkManualSetup(page: Page, panel: Locator) {
  for (const [app, value] of [
    ["Other app", resource], ["Claude", resource],
    ["Claude Code", "claude mcp add --scope user --transport http agentsfleet " + resource],
    ["Grok Build", '"agentsfleet": {"url": "' + resource + '"}'],
    ["ChatGPT", resource], ["VS Code", resource],
  ] as const) {
    const choice = panel.getByRole("button", {name: app, exact: true});
    await choice.press("Enter");
    await expect(choice).toHaveAttribute("aria-pressed", "true");
    await expect(panel.locator('[aria-pressed="true"]')).toHaveCount(1);
    await expect(panel.locator("code")).toHaveText(value);
    await panel.getByRole("button", {name: /^Copy /}).press("Enter");
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(value);
    await expect(panel.getByText("Copied", {exact: true})).toBeVisible();
    expect(await panel.evaluate(el => el.scrollWidth <= el.clientWidth && el.getBoundingClientRect().right <= innerWidth)).toBe(true);
  }
}
