import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("keeps the account trigger in place and its workspace choices inside the viewport", async ({page, chatProbe}, info) => {
  const mobile = info.project.name === "mobile-chromium";
  await page.setViewportSize({width: mobile ? 320 : 1024, height: 844});
  await page.goto(`${chatProbe}?accountSettings=1`);
  const trigger = page.getByTestId("workspace-switcher");
  await expect(trigger).toBeVisible();
  await page.keyboard.press("Tab");
  await trigger.focus();
  const initialBounds = await trigger.boundingBox();
  await page.keyboard.press("Enter");
  const identity = page.getByRole("menuitem", {name: /^Switch workspace:/});
  await expect(identity).toBeFocused();
  await expect(identity).not.toHaveCSS("box-shadow", "none");
  await expect.poll(() => trigger.boundingBox()).toEqual(initialBounds);
  await page.keyboard.press("ArrowRight");
  const choices = page.getByRole("menu", {name: /^Switch workspace(?::|$)/});
  const workspace = choices.getByRole("menuitem", {name: "Release workspace"});
  await expect(workspace).toBeFocused();
  for (const width of mobile ? [320, 390] : [1024, 768, 1440]) {
    await page.setViewportSize({width, height: 844});
    await expect.poll(() => choices.evaluate(element => {
      const bounds = element.getBoundingClientRect();
      return bounds.left >= 0 && bounds.right <= innerWidth && bounds.top >= 0 && bounds.bottom <= innerHeight;
    })).toBe(true);
    const create = choices.getByRole("menuitem", {name: "Create workspace"});
    await expect.poll(() => create.evaluate(element => {
      const bounds = element.getBoundingClientRect();
      return element.contains(document.elementFromPoint(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2));
    })).toBe(true);
  }
  await page.keyboard.press("ArrowLeft");
  await expect(identity).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
});

test("Security combines keys and sessions with compact type in both appearances", async ({page, chatProbe}, info) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize(info.project.name === "chromium" ? {width: 1480, height: 1000} : {width: 390, height: 844});
  await page.goto(`${chatProbe}?accountSettings=1&avatar=1`);
  await expect(page.getByRole("region", {name: "Your account"})).toHaveCount(0);
  await expect(page.getByText("Signed in as", {exact: true})).toHaveCount(0);
  await expect(page.getByRole("button", {name: "Profile and sign-in settings"})).toHaveCount(0);
  await expect(page.getByText("platform-priming", {exact: true})).toBeVisible();
  await expect(page.getByText("Chrome on macOS")).toBeVisible();
  await expect(page.getByText("This device", {exact: true})).toBeVisible();
  await expect(page.getByText("Last active unavailable")).toBeVisible();
  for (const theme of ["dark", "light"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(page.getByRole("heading", {name: "Security", exact: true})).toBeVisible();
    await expect(page.getByRole("heading", {name: "API keys", exact: true})).toBeVisible();
    await expect(page.getByRole("heading", {name: "Active sessions", exact: true})).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    const button = page.getByRole("button", {name: "Create API key", exact: true});
    expect(await button.evaluate(element => getComputedStyle(element).fontFamily)).toContain("Manrope");
    expect(await button.evaluate(element => getComputedStyle(element).fontSize)).toBe("13px");
    const key = page.getByRole("region", {name: "Account API keys"});
    const created = key.locator("time").first();
    expect(await created.evaluate(time => time.getClientRects().length)).toBe(1);
    await expect(key.getByText("Last used", {exact: false})).toHaveCount(0);
    const account = page.getByRole("button", {name: /^Workspace and account menu/});
    const image = account.locator("[data-account-avatar] img");
    await expect(image).toBeVisible();
    expect(await image.evaluate(element => (element as HTMLImageElement).naturalWidth)).toBeGreaterThan(0);
    await account.hover();
    await expect(page.getByRole("tooltip")).toHaveText("you@example.test");
    const path = info.outputPath(`security-${theme}.png`);
    await page.screenshot({path, fullPage: true, scale: "css", animations: "disabled"});
    await info.attach(`Security-${theme}`, {path, contentType: "image/png"});
  }
  expect(errors).toEqual([]);
});

test("remote session sign-out requires confirmation and unavailable sessions can be retried", async ({page, chatProbe}) => {
  await page.goto(`${chatProbe}?accountSettings=1`);
  const signOut = page.getByRole("button", {name: "Sign out Safari on iPhone"});
  await signOut.click();
  await expect(page.getByRole("alertdialog")).toBeVisible();
  await page.getByRole("button", {name: "Cancel", exact: true}).click();
  await expect(page.getByText("Safari on iPhone")).toBeVisible();
  await page.getByRole("button", {name: "Errors", exact: true}).click();
  await expect(page.getByText("Sessions could not be loaded. Try again.")).toBeVisible();
  await page.getByRole("button", {name: "Errors", exact: true}).click();
  await expect(signOut).toBeVisible();
  await signOut.click();
  await page.getByRole("alertdialog").getByRole("button", {name: "Sign out session", exact: true}).click();
  await expect(page.getByText("Safari on iPhone")).toBeHidden();
  await expect(page.getByText("This device", {exact: true})).toBeVisible();
});


test("Security keeps resource rows compact through the phone layout", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 660, height: 844});
  await page.goto(`${chatProbe}?accountSettings=1`);
  const keys = page.getByRole("region", {name: "Account API keys"});
  const headerIcon = page.locator("[data-resource-header] [data-app-header-icon]");
  const keyIcon = keys.getByRole("listitem").locator("svg").first();
  const sessionIcon = page.getByRole("region", {name: "Active sessions"}).locator("svg").first();
  await expect(keys.getByRole("button", {name: "Revoke API key platform-priming"})).toBeVisible();
  await expect(keyIcon).toBeHidden();
  await expect(sessionIcon).toBeHidden();
  await expect(headerIcon).toBeHidden();
  await page.setViewportSize({width: 1024, height: 900});
  await expect(keyIcon).toBeVisible();
  await expect(sessionIcon).toBeVisible();
  await expect(headerIcon).toBeVisible();
  expect((await keyIcon.boundingBox())?.width).toBe(16);
  expect((await sessionIcon.boundingBox())?.width).toBe(16);
});

test("Create API key names the action, explains one-time access and keeps Cancel safe", async ({page, chatProbe}, info) => {
  await page.goto(`${chatProbe}?accountSettings=1`);
  const opener = page.getByRole("button", {name: "Create API key", exact: true});
  for (const theme of ["light", "dark"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await opener.click();
    const dialog = page.getByRole("dialog", {name: "Create API key"});
    await expect(dialog.getByRole("button", {name: "Create API key", exact: true})).toBeVisible();
    await expect(dialog).toContainText("You’ll see the key once.");
    await dialog.getByRole("textbox", {name: "Name"}).fill("release-checks");
    expect(await dialog.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
    await page.screenshot({path: info.outputPath(`key-dialog-${theme}.png`), animations: "disabled"});
    await dialog.getByRole("button", {name: "Cancel"}).click();
    await expect(dialog).toHaveCount(0);
    await expect(opener).toBeFocused();
  }
});

test("Play Orbit opens the local game from the account menu only", async ({page, chatProbe}, info) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(`${chatProbe}?accountSettings=1`);
  const url = page.url();
  const trigger = page.getByTestId("workspace-switcher");
  await expect(page.getByText("Play Orbit", {exact: true})).toHaveCount(0);
  await trigger.click();
  const link = page.getByRole("menuitem", {name: /Play Orbit/});
  await expect(link).toBeVisible();
  await link.focus();
  await expect(link.locator(".orbit-mark circle").last()).toHaveCSS("animation-name", "none");
  await page.screenshot({path: info.outputPath("account-orbit.png"), animations: "disabled"});
  const opened = page.context().waitForEvent("page");
  await link.press("Enter");
  const game = await opened;
  await expect(game.getByRole("region", {name: "Orbit game"})).toBeVisible();
  await expect(page).toHaveURL(url);
  expect(await game.evaluate(() => window.opener === null)).toBe(true);
  await game.close();
});
