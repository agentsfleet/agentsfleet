import { expect, test } from "@playwright/test";

for (const width of [390, 1440]) {
  test(`AI setup keeps the prompt, server and installer distinct at ${width}px`, async ({page}) => {
    const resource = "https://mcp.example.test/mcp";
    await page.setViewportSize({width, height: 844});
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.route("**/agents/discovery", route => route.fulfill({json: {resource}}));
    await page.goto("/agents");
    const clipboard = () => page.evaluate(() => navigator.clipboard.readText());
    await page.getByRole("button", {name: "Copy setup prompt"}).click();
    await expect(page.getByText(/Setup prompt copied/)).toBeVisible();
    expect(await clipboard()).toBe(await page.getByText(/Connect me to agentsfleet in this app/).textContent());
    await page.getByText("Manual setup", {exact: true}).click();
    const manual = page.locator("#manual");
    await expect(manual.getByText(resource, {exact: true})).toBeVisible();
    await manual.getByRole("button", { name: "Claude Code" }).click();
    await expect(manual.getByRole("button", { pressed: true })).toHaveText("Claude Code");
    await manual.getByRole("button", {name: "Copy"}).click();
    await expect.poll(clipboard).toBe("claude mcp add --scope user --transport http agentsfleet " + resource);
    await page.getByRole("region", {name: "Use the terminal"}).getByRole("button", {name: "Copy"}).click();
    await expect.poll(clipboard).toBe("curl -fsSL https://agentsfleet.dev | bash");
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  });
}
