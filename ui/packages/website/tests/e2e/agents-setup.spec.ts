import { expect, test } from "@playwright/test";

for (const width of [320, 390, 1440]) {
  test(`AI setup keeps the prompt, server and installer distinct at ${width}px`, async ({page}) => {
    const resource = "https://mcp.example.test/mcp";
    await page.setViewportSize({width, height: 844});
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.route("**/agents/discovery", route => route.fulfill({json: {resource}}));
    await page.goto("/agents");
    await expect(page.locator(".setup-prompt [data-app-marks] circle")).toHaveCount(3);
    const pill = page.locator(".setup-prompt");
    expect(await pill.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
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
    await manual.getByRole("button", {name: "Grok Build"}).click();
    await expect(manual.locator("[data-hint]")).toContainText(".cursor/mcp.json");
    await manual.getByRole("button", {name: "Copy"}).click();
    await expect.poll(clipboard).toBe('"agentsfleet": {"url": "' + resource + '"}');
    await page.getByRole("region", {name: "Use the terminal"}).getByRole("button", {name: "Copy"}).click();
    await expect.poll(clipboard).toBe("curl -fsSL https://agentsfleet.dev | bash");
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  });
}

test("blocked clipboard exposes the full mobile prompt for manual copying", async ({page}) => {
  await page.setViewportSize({width: 320, height: 844});
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {value: {writeText: async () => {throw new Error("blocked");}}});
  });
  await page.goto("/agents");
  await page.getByRole("button", {name: "Copy setup prompt"}).click();
  await expect(page.getByText(/Couldn’t copy/)).toBeVisible();
  const prompt = page.locator(".setup-prompt p");
  await expect(prompt).toBeVisible();
  await expect(prompt).toContainText("and show me its reply.");
  expect(await prompt.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("large text keeps the copy confirmation and manual setup inside the page", async ({page}) => {
  const resource = "https://mcp.agentsfleet.net/mcp";
  await page.context().grantPermissions(["clipboard-write"]);
  await page.route("**/agents/discovery", route => route.fulfill({json: {resource}}));
  await page.setViewportSize({width: 320, height: 844});
  await page.goto("/agents");
  await page.evaluate(async () => {
    document.documentElement.style.fontSize = "200%";
    await document.fonts.ready;
  });
  await page.getByRole("button", {name: "Copy setup prompt"}).click();
  const message = page.getByText(/Setup prompt copied/);
  await expect(message).toBeVisible();
  const manual = page.locator("#manual");
  await manual.locator("summary").first().click();
  await manual.getByRole("button", {name: "Claude Code"}).click();
  await expect(manual.locator("[data-options] code")).toContainText(resource);
  for (const width of [320, 390, 540, 768]) {
    await page.setViewportSize({width, height: 844});
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
    const statusBottom = await message.evaluate(el => el.getBoundingClientRect().bottom);
    expect(statusBottom).toBeLessThanOrEqual(await manual.evaluate(el => el.getBoundingClientRect().top));
  }
});
