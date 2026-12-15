import { test, expect, type Page } from "@playwright/test";
import { AUTH_INPUT_APPEARANCE } from "@/lib/auth-control-appearance";

const AUTH_ROUTES = ["/sign-in", "/sign-up"];
const INPUT_SELECTOR = 'input[name="identifier"], input[name="emailAddress"]';
const RENDER_TIMEOUT = 30_000;

async function tokenColor(page: Page, token: string) {
  return page.evaluate((name) => {
    const probe = document.createElement("span");
    probe.style.color = `var(${name})`;
    document.body.append(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  }, token);
}

async function gradientsOutsideScenery(page: Page) {
  return page.evaluate(() => [...document.querySelectorAll("body *")]
    .filter(element => element.checkVisibility() && !element.closest('.watch-sky[data-variant="account"]'))
    .flatMap(element => [null, "::before", "::after"].flatMap(pseudo => {
      const style = getComputedStyle(element, pseudo);
      return style.backgroundImage.includes("gradient") && (!pseudo || style.content !== "none")
        ? [`${element.className}${pseudo ?? ""}`] : [];
    })));
}

for (const route of AUTH_ROUTES) {
  test(`${route} shows the standard page loader while Clerk starts`, async ({ page }) => {
    const clerkScript = /\/clerk\.browser\.js(?:\?.*)?$/;
    const release = Promise.withResolvers<void>();
    await page.route(clerkScript, async script => {
      await release.promise;
      await script.continue();
    });

    try {
      await page.goto(route, { waitUntil: "domcontentloaded" });
      const loading = page.getByRole("status", { name: `Loading ${route.slice(1)}…` });
      await expect(loading).toBeVisible();
      await expect(loading.getByText("agentsfleet")).toBeVisible();
      await expect(loading.locator(".guffy-loader svg")).toHaveCSS("animation-name", "guffy-hop");
      await page.emulateMedia({ reducedMotion: "reduce" });
      await expect(loading.locator(".guffy-loader svg")).toHaveCSS("animation-name", "none");
    } finally {
      release.resolve();
    }

    await expect(page.locator(INPUT_SELECTOR).first()).toBeVisible({ timeout: RENDER_TIMEOUT });
    await expect(page.locator(".guffy-loader")).toHaveCount(0);
  });

  test(`${route} renders shared fonts, solid surfaces, and visible input states`, async ({ page }) => {
    await page.goto(route);
    const input = page.locator(INPUT_SELECTOR).first();
    await expect(input).toBeVisible({ timeout: RENDER_TIMEOUT });
    await expect(page.locator("main > header").getByText("agentsfleet", { exact: true })).toBeVisible();
    await expect(page.locator('.cl-rootBox img[src="/brand.svg"]')).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    const pulse = await tokenColor(page, "--pulse");
    const border = await tokenColor(page, "--border");
    const radius = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--r-control").trim());
    await expect(input).toHaveCSS("border-width", "1px");
    await expect(input).toHaveCSS("border-color", border);
    await expect(input).toHaveCSS("border-radius", radius);
    await expect(input).toHaveCSS("min-height", AUTH_INPUT_APPEARANCE["&&"].minHeight);
    await expect(input).toHaveCSS("font-family", /Manrope Variable/);
    await input.hover();
    await expect(input).toHaveCSS("border-color", pulse);
    await input.focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    await expect(input).toBeFocused();
    await expect(input).toHaveCSS("outline-color", pulse);
    await expect(input).toHaveCSS("outline-width", "2px");
    await expect(input).toHaveCSS("outline-offset", "4px");
    const button = page.locator(".cl-formButtonPrimary");
    await expect(button).toHaveCSS("background-color", await tokenColor(page, "--cta"));
    await expect(button).toHaveCSS("color", await tokenColor(page, "--cta-foreground"));
    await expect(button).toHaveCSS("border-radius", radius);
    const controlHeight = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--control-height").trim());
    await expect(button).toHaveCSS("min-height", controlHeight);
    expect(await gradientsOutsideScenery(page)).toEqual([]);
    await expect(page.locator(".watch-sky .horizon")).toHaveCSS("mask-image", /radial-gradient/);
    const flight = page.locator(".flight-art");
    await expect(flight).toHaveCSS("animation-name", route === "/sign-up" ? "first-flight" : "return-flight");
    await flight.evaluate(node => node.getAnimations().forEach(animation => animation.finish()));
    await input.fill("guffy@example.com");
    const replay = page.getByRole("button", {name: "Replay flight"});
    await replay.press("Enter");
    await expect.poll(() => flight.evaluate(node => node.getAnimations()[0]?.playState)).toBe("running");
    await expect(input).toHaveValue("guffy@example.com");
    await expect(replay).toBeFocused();
    await page.emulateMedia({reducedMotion: "reduce"});
    await expect(replay).toBeHidden();
    await expect(flight).toHaveCSS("animation-name", "none");
    const card = await page.locator(".cl-cardBox").boundingBox();
    expect(card).not.toBeNull();
    expect(card!.x).toBeGreaterThanOrEqual(0);
    expect(card!.x + card!.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  });

  test(`${route} keeps invalid email correction on the local themed form`, async ({ page }) => {
    await page.goto(route);
    const input = page.locator(INPUT_SELECTOR).first();
    await expect(input).toBeVisible({ timeout: RENDER_TIMEOUT });
    await input.fill("invalid-address");
    await page.locator(".cl-formButtonPrimary").click();
    expect(await input.evaluate((element: HTMLInputElement) => element.validity.valid)).toBe(false);
    await expect(input).toBeVisible();
    expect(new URL(page.url()).pathname).toBe(route);
  });

  test(`${route} keeps the native auth footer link on the branded app`, async ({ page, baseURL }) => {
    await page.goto(route);
    await expect(page.locator(INPUT_SELECTOR).first()).toBeVisible({ timeout: RENDER_TIMEOUT });
    const destination = AUTH_ROUTES.find(candidate => candidate !== route)!;
    const link = page.locator(".cl-footerActionLink");
    const target = new URL((await link.getAttribute("href"))!, baseURL);
    expect(target.origin).toBe(new URL(baseURL!).origin);
    expect(target.pathname).toBe(destination);
    await link.click();
    await expect(page).toHaveURL(url => url.origin === target.origin && url.pathname === destination);
    await expect(page.locator('.cl-rootBox img[src="/brand.svg"]')).toBeVisible();
  });
}

test("protected dashboard opens local sign-in", async ({ page, baseURL }) => {
  await page.goto("/");
  await expect(page.locator(INPUT_SELECTOR).first()).toBeVisible({ timeout: RENDER_TIMEOUT });
  expect(new URL(page.url()).origin).toBe(new URL(baseURL!).origin);
  expect(new URL(page.url()).pathname).toBe("/sign-in");
});
