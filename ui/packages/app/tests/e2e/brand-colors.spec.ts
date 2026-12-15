import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("the fleet and account logos keep the README colors independently of the controls", async ({page, chatProbe}) => {
  const logo = await page.context().newPage();
  const account = await page.context().newPage();
  await page.goto(chatProbe + "?visual=1&state=activity");
  await account.goto(new URL("../../../../../docs/human_app.html#sign-in", import.meta.url).href);
  const home = page.getByRole("link", {name: "agentsfleet home"});
  for (const theme of ["dark", "light"]) {
    await logo.goto(new URL(`../../../../../branding/agentsfleet-${theme}.svg`, import.meta.url).href);
    const ray = await logo.locator("circle").evaluate(node => getComputedStyle(node).fill);
    const type = await logo.locator("g[aria-label=agentsfleet]").evaluate(node => getComputedStyle(node).fill);
    for (const view of [page, account]) {
      await view.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    }
    await expect(home.locator("svg path").first()).toHaveCSS("stroke", ray);
    await expect(home.locator("svg circle")).toHaveCSS("fill", ray);
    await expect(home.getByText("agentsfleet", {exact: true})).toHaveCSS("color", type);
    await expect(account.locator(".auth-loading-brand svg")).toHaveCSS("color", ray);
    await expect(account.locator(".auth-loading-brand")).toHaveCSS("color", type);
    const action = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--pulse").trim());
    expect(action).toBe(theme === "dark" ? "#c1f0d6" : "#24593d");
  }
});
