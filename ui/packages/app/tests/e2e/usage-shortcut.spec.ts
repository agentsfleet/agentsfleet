import { test } from "./fixtures/chat-probe";
import { expect } from "@playwright/test";

test("the Usage shortcut shares the account row and reveals the balance", async ({page, chatProbe, isMobile}) => {
  await page.goto(`${chatProbe}?alignment=1`);
  const rail = page.getByRole("navigation", {name: "Primary"});
  const usage = rail.getByRole("link", {name: "Usage · Credits $5.00"});
  if (isMobile) {
    await expect(usage).toBeHidden();
    await rail.getByTestId("workspace-switcher").click();
    await expect(page.getByRole("menuitem", {name: /^Usage/})).toHaveAttribute("href", "/settings/billing");
    return;
  }
  await expect(usage).toHaveAttribute("href", "/settings/billing");
  const avatar = await rail.getByTestId("workspace-switcher").boundingBox();
  const ring = await usage.boundingBox();
  if (!avatar || !ring) throw new Error("Missing account controls");
  expect(Math.abs(avatar.y + avatar.height / 2 - ring.y - ring.height / 2)).toBeLessThan(1);
  expect(avatar.x + avatar.width).toBeLessThanOrEqual(ring.x);
  const circle = usage.locator("svg");
  const avatarIcon = rail.locator("[data-account-avatar]");
  await expect(circle).toHaveCSS("width", await avatarIcon.evaluate(node => getComputedStyle(node).width));
  await expect(circle.locator("rect")).toHaveAttribute("width", "7");
  await expect(circle.locator("circle")).toHaveAttribute("stroke-width", "1.5");
  for (const [mode, tone] of [["dark", "rgb(182, 190, 203)"], ["light", "rgb(82, 95, 112)"]] as const) {
    await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, mode);
    await expect(usage).toHaveCSS("color", tone);
  }
  await usage.hover();
  await expect(page.getByRole("tooltip")).toContainText("$5.00");
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(usage.locator("svg")).toHaveCSS("transform", "none");
});

test("exhausted credits use the same failure ink in the dashboard and reference", async ({page, chatProbe, isMobile}, info) => {
  const mock = new URL("../../../../../docs/human_app.html?credits=exhausted#usage", import.meta.url);
  for (const [source, url] of [["app", `${chatProbe}?alignment=1&exhausted=1`], ["mock", mock.href]] as const) {
    await page.setViewportSize({width: isMobile ? 320 : 1440, height: 900});
    await page.goto(url);
    if (isMobile) {
      const account = source === "app" ? page.getByTestId("workspace-switcher") : page.locator("#account-toggle");
      await account.click();
      const usage = page.getByRole(source === "app" ? "menuitem" : "button", {name: /^Usage.*Credits exhausted/});
      const cue = usage.getByText("Credits exhausted", {exact: true});
      for (const [mode, ink] of [["dark", "rgb(255, 182, 187)"], ["light", "rgb(149, 60, 73)"]] as const) {
        await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, mode);
        await expect(cue).toBeVisible();
        await expect(cue).toHaveCSS("color", ink);
      }
      continue;
    }
    const ring = page.getByRole(source === "app" ? "link" : "button", {name: /Usage.*Credit balance exhausted/});
    await expect(ring.locator("svg path")).toBeVisible();
    const avatar = page.locator(source === "app" ? '[data-testid="workspace-switcher"] [data-account-avatar]' : "#account-toggle .avatar");
    const size = await avatar.boundingBox();
    const badge = await ring.locator("svg").boundingBox();
    if (!size || !badge) throw new Error("Missing avatar or Usage circle");
    expect([badge.width, badge.height, badge.y]).toEqual([size.width, size.height, size.y]);
    for (const [mode, tone] of [["dark", "rgb(255, 182, 187)"], ["light", "rgb(149, 60, 73)"]] as const) {
      await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, mode);
      await expect(ring).toHaveCSS("color", tone);
      await ring.screenshot({path: info.outputPath(`exhausted-${mode}-${source}.png`), animations: "disabled"});
    }
  }
});

test("the search keycap follows the platform and opens the keyboard search", async ({page, chatProbe}) => {
  await page.addInitScript(() => Object.defineProperty(navigator, "platform", {
    value: new URLSearchParams(location.search).get("platform"), configurable: true,
  }));
  for (const [platform, label, key] of [["MacIntel", "⌘K", "Meta+k"], ["Linux x86_64", "Ctrl K", "Control+k"]] as const) {
    await page.goto(chatProbe + "?alignment=1&platform=" + encodeURIComponent(platform));
    const keycap = page.getByRole("button", {name: "Search fleets and pages"}).locator("kbd");
    await expect(keycap).toHaveText(label);
    await expect(keycap).toHaveCSS("font-size", "12px");
    await expect(keycap).toHaveCSS("color", "rgb(209, 214, 223)");
    await page.keyboard.press(key);
    await expect(page.getByRole("dialog")).toBeVisible();
    await page.keyboard.press("Escape");
  }
});
