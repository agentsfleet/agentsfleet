import { test, expect, type Locator, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
const SCREENSHOT_HEIGHT = 1000;
test("captures desktop, tablet, and mobile evidence", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  for (const [name, width] of [["desktop", 1440], ["tablet", 768], ["mobile", 375]] as const) {
    await page.setViewportSize({ width, height: SCREENSHOT_HEIGHT });
    await page.goto("/");
    await page.evaluate(async () => { await document.fonts.ready; window.scrollTo(0, 0); });
    await page.screenshot({ path: `/tmp/agentsfleet-website-${name}.png`, fullPage: true });
  }
});

for (const colorScheme of ["dark", "light"] as const) {
  test(`the phone homepage skip link focuses the main content in ${colorScheme} mode`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    await page.goto("/");
    await page.evaluate(theme => { document.documentElement.dataset.theme = theme; }, colorScheme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("main")).toBeFocused();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
}

test("the waitlist link and illustrated handoff fit at 320px with doubled text", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/#other-agents");
  await page.evaluate(() => { document.documentElement.style.fontSize = "200%"; });
  await expect(page.getByRole("link", { name: "Try agentsfleet" }).first()).toBeVisible();
  await expect(page.locator(".exchange")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.getByRole("button", { name: /enlarge.*triage an issue/i }).click();
  await expect(page.getByRole("dialog", { name: /Triage an issue.*Task setup in agentsfleet/ })).toBeVisible();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the guide header, text and code fit with doubled text at 320px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await page.goto("/agents");
  await page.evaluate(async () => { document.documentElement.style.fontSize = "200%"; await document.fonts.ready; });
  await expect(page.getByRole("link", { name: "Back to use cases" })).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
});

test("phone navigation and footer controls retain full touch targets", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await page.goto("/");
  const targets = page.locator(".masthead a:visible, .masthead button:visible, .site-footer a:visible, .site-footer summary");
  for (const target of await targets.all()) {
    const bounds = await target.boundingBox();
    expect(bounds).toBeTruthy();
    expect(Math.min(bounds!.width, bounds!.height)).toBeGreaterThanOrEqual(44);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
});

test("the release example can play with reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  const demo = page.getByRole("region", { name: "Release 0.115" });
  await expect(demo.getByRole("button", { name: "Play" })).toBeVisible();
  await demo.getByRole("button", { name: "Play" }).click();
  await expect(demo.getByRole("button", { name: "Pause" })).toBeVisible();
  await expect(demo.locator(".work-scene")).toHaveCSS("animation-name", "none");
  await expect(page.locator(".flight .bird")).toHaveCSS("animation-name", "none");
  await expect(page.locator(".flight-replay")).toBeHidden();
  await expect(page.locator(".flight .bird img")).toHaveCSS("opacity", "1");
  await expect(page.locator(".flight .beacon")).toHaveCSS("animation-name", "none");
  await expect(page.locator(".flight .clouds")).toHaveCSS("animation-name", "none");
  await expect(page.locator(".flight .starlight")).toBeVisible();
  await page.getByRole("button", { name: "Switch to light theme" }).click();
  await expect(page.locator(".flight .starlight")).toBeHidden();
  await expect(page.locator('meta[name="theme-color"]')).toHaveAttribute("content", "#e3eef3");
  await page.getByRole("button", { name: "Switch to dark theme" }).click();
  await expect(page.locator('meta[name="theme-color"]')).toHaveAttribute("content", "#08121f");
  await expect(demo.locator(".agent-team .role-test")).toBeVisible();
  await expect(page.getByRole("heading", { level: 1 })).toHaveCSS("animation-name", "none");
});

test("late artwork cannot start a second flight after Guffy lands", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const sheets = Promise.withResolvers<void>();
  await page.route(/\/(guffy-flight|agent-watch-motion)\.webp$/, async route => {
    await sheets.promise;
    await route.continue();
  });
  await page.goto("/", { waitUntil: "domcontentloaded" });
  const flight = page.locator(".flight");
  await flight.evaluate(node => node.getAnimations({ subtree: true }).forEach(animation => animation.finish()));
  sheets.resolve();
  await expect(page.locator(".release")).toHaveClass(/guffy-flight/);
  await expect(page.locator(".release")).not.toHaveClass(/agent-watch-motion/);
  await page.getByRole("link", { name: "Watch the demo" }).click();
  await expect(page.locator(".release")).toHaveClass(/agent-watch-motion/);
  await expect(flight.locator(".bird img")).toHaveCSS("opacity", "1");
  expect(await flight.evaluate(node => node.getAnimations({ subtree: true }).every(a => a.playState === "finished"))).toBe(true);
});

test("the mascot and the release routes animate, pause and resume with the example", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const demo = page.getByRole("region", { name: "Release 0.115" });
  await expect(page.getByRole("img", { name: /Guffy, the bird in the headset/ })).toBeInViewport();
  const flight = page.locator(".flight");
  await expect(flight.locator(".bird")).toHaveCSS("animation-name", "approach");
  await expect(flight.locator(".clouds")).toHaveCSS("animation-name", "drift");
  await flight.evaluate(node => node.getAnimations({ subtree: true }).forEach(animation => animation.finish()));
  await flight.getByRole("button", { name: "Replay Guffy’s flight" }).press("Enter");
  await expect(flight.locator(".bird img")).toHaveCSS("opacity", "0");
  expect(await flight.locator(".bird").evaluate(node => node.getAnimations().some(a => a.playState === "running"))).toBe(true);
  await page.getByRole("link", { name: "Watch the demo" }).click();
  const routes = demo.locator('.routes [data-state="busy"] .signal').first();
  await expect(routes).toBeVisible();
  await demo.getByRole("button", { name: "Pause" }).click();
  const bird = demo.locator(".work-scene");
  expect(await bird.evaluate(node => node.getAnimations().some(animation =>
    animation instanceof CSSAnimation && animation.animationName === "glide" && animation.playState === "paused"
  ))).toBe(true);
  const sprite = bird.locator(".bot-icon");
  const motion = () => sprite.evaluate(node => {
    const style = getComputedStyle(node, "::after");
    return [style.animationIterationCount, style.animationPlayState, style.opacity];
  });
  await expect.poll(motion).toEqual(["infinite", "paused", "1"]);
  await expect(routes).toHaveCSS("fill", "none");
  for (const element of [bird, routes]) {
    await expect(element).not.toHaveCSS("animation-name", "none");
    await expect(element).toHaveCSS("animation-play-state", "paused");
  }
  await demo.getByRole("button", { name: "Resume" }).click();
  await expect.poll(motion).toEqual(["infinite", "running", "1"]);
  for (const element of [bird, routes]) await expect(element).toHaveCSS("animation-play-state", "running");
  await expect(demo.locator(".task-window")).toHaveAttribute("data-stage", "ci", { timeout: 12_000 });
  await expect.poll(motion).toEqual(["infinite", "running", "1"]);
});

const jobs = [
  ["Triage an issue", "Triage an issue", ["Linear", "Jira"], "issue-brief.webp"],
  ["Investigate an alert", "Investigate an incident", ["Grafana"], "incident-brief.webp"],
  ["Reply to a ticket", "Draft a support reply", ["Zoho Desk"], "support-brief.webp"],
  ["Watch a pull request", "Follow a pull request through merge", ["GitHub"], "merge-watch.webp"],
  ["Answer in Slack", "Answer a team question", ["Slack"], "slack-brief.webp"],
] as const;

async function expectModalFocus(page: Page, dialog: Locator) {
  await expect(dialog.getByRole("button", { name: "Close screenshot" })).toBeFocused();
  expect(await dialog.evaluate(element => element.matches(":modal"))).toBe(true);
  for (const key of ["Tab", "Tab", "Tab", "Shift+Tab", "Shift+Tab", "Shift+Tab"]) {
    await page.keyboard.press(key);
    // The browser's own controls may take a tab stop between the last and first page control.
    expect(await dialog.evaluate(element => !document.hasFocus() || element.contains(document.activeElement))).toBe(true);
  }
}

async function expectKeyboardScreenshot(page: Page, panel: Locator, label: string, file: string, width: number) {
  const merged = file === "merge-watch.webp";
  const imageFile = merged && width === 390 ? "merge-watch-detail.webp" : file;
  const opener = panel.getByRole("button", { name: /Enlarge/i });
  await opener.scrollIntoViewIfNeeded();
  const image = opener.locator("img");
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0)).toBe(true);
  expect(await image.evaluate((img: HTMLImageElement) => img.currentSrc.split("/").at(-1))).toBe(imageFile);
  await expect(image).toHaveAttribute("alt", merged ? /Merge watch is waiting/ : /Unsent task in the New fleet composer/);
  await expect(panel.locator("figcaption")).toHaveText(merged ? "Merge watch in agentsfleet" : "Task setup in agentsfleet");

  await opener.press("Enter");
  const dialog = page.getByRole("dialog", {name: new RegExp(label)});
  await expect(dialog).toBeVisible();
  await expectModalFocus(page, dialog);
  await expect(dialog.locator("img")).toHaveAttribute("src", "/illustrations/" + file);
  await expect(dialog.locator("img")).toHaveAttribute("width", merged ? "1800" : "984");
  await expect(dialog.locator("img")).toHaveAttribute("height", merged ? "1028" : "464");
  const imageArea = dialog.getByRole("region", { name: "Full screenshot, scroll to explore" });
  if (width === 390) {
    expect(await imageArea.evaluate(node => node.scrollWidth > node.clientWidth)).toBe(true);
    await imageArea.focus();
    await imageArea.press("ArrowRight");
    await expect.poll(() => imageArea.evaluate(node => node.scrollLeft)).toBeGreaterThan(0);
    expect(await page.evaluate(() => document.documentElement.scrollWidth === innerWidth)).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(opener).toBeFocused();
  await opener.press("Space");
  await dialog.getByRole("button", { name: "Close screenshot" }).click();
  await expect(dialog).toBeHidden();
}

test.describe("Product screenshots and use cases without JavaScript", () => {
  test.use({ javaScriptEnabled: false });

  for (const width of [390, 1440]) {
    test(`at ${width}px, five selectable jobs have matching inputs, results and keyboard-accessible screenshots`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("/#works-with");
      const board = page.locator(".job-gallery");
      const choices = board.getByRole("group", { name: "Choose a job for your fleet" });
      await expect(choices.getByRole("radio")).toHaveCount(jobs.length);
      await expect(choices.getByRole("radio", { name: jobs[0][0] })).toBeChecked();
      for (const [label, title, apps, file] of jobs) {
        const selected = choices.getByRole("radio", { name: label });
        await expect(selected).toBeChecked();
        const panel = board.getByRole("article", { name: title });
        await expect(board.getByRole("article")).toHaveCount(1);
        await expect(panel.getByRole("heading", { name: title })).toBeVisible();
        await expect(panel.locator(".work-apps span")).toHaveText([...apps]);
        await expect(panel.locator(".job-start p")).not.toBeEmpty();
        await expect(panel.locator(".job-core > p")).not.toBeEmpty();
        await expect(panel.locator(".job-result p")).not.toBeEmpty();
        await expect(panel.locator(".edge-label")).toHaveText(["Starts with", "What you get"]);
        await expectKeyboardScreenshot(page, panel, label, file, width);
        await selected.press("ArrowRight");
      }
      await expect(choices.getByRole("radio", { name: jobs[0][0] })).toBeChecked();
      await choices.locator("label").last().click();
      await expect(choices.getByRole("radio", { name: "Answer in Slack" })).toBeChecked();
      await page.emulateMedia({ media: "print" });
      await expect(board.getByRole("article")).toHaveCount(jobs.length);
    });
  }
});
