import {expect} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {WORKSPACE, pageOf} from "../helpers/fleet-fixtures";
import {OWN_ACCOUNT} from "../helpers/workspace-fixtures";
import {APP_FAILURE_COPY} from "@/lib/apps/completion";

function prototype(route: string): string {
  return new URL(`../../../../../docs/human_app.html#${route}`, import.meta.url).href;
}

const CLOCK = new Date("2026-12-25T00:00:00Z");

test("the Workspace animation opens from the permanent preview navigation in a new tab", async ({context, page, isMobile}) => {
  await page.goto(prototype("empty"));
  const navigation = page.getByRole("navigation", {name: "Review views"});
  await navigation.getByRole("button", {name: "Terminal", exact: true}).click();
  await expect(page.getByRole("region", {name: "Orbit game"})).toBeVisible();
  const views = await navigation.locator("button, a").allTextContents();
  expect(views[views.indexOf("App loading") + 1]).toBe("Workspace animation");
  const [animation] = await Promise.all([
    context.waitForEvent("page"),
    navigation.getByRole("link", {name: /^Workspace animation/}).click(),
  ]);
  await expect(animation).toHaveURL(prototype("workspace-setup"));
  await expect(animation).toHaveTitle("Workspace animation · agentsfleet");
  await expect(page).toHaveURL(prototype("terminal"));
  await animation.emulateMedia({reducedMotion: "no-preference"});
  const setup = animation.getByRole("region", {name: "Setting up your workspace"});
  const mascot = setup.locator(".guffy-portrait");
  await mascot.evaluate(async node => { await Promise.all(node.getAnimations().map(animation => animation.finished)); });
  const replay = setup.getByRole("button", {name: "Replay animation"});
  await replay.click();
  await expect.poll(() => mascot.evaluate(node => node.getAnimations().some(animation => animation.playState === "running"))).toBe(true);
  await animation.emulateMedia({reducedMotion: "reduce"});
  await expect(replay).toBeHidden();
  await animation.close();
  await page.goto(prototype("app-connection"));
  await expect(page.getByRole("heading", {name: "App connection recovery"})).toBeFocused();
  await page.goto(prototype("compact-summary"));
  await expect(page).toHaveURL(prototype("compact-summary"));
  const landscape = page.locator("#fleet-summary .watch-sky");
  await expect(landscape).toBeInViewport({ratio: 1});
  await expect(landscape).toHaveCSS("height", isMobile ? "100px" : "76px");
});

test("Tool walkthrough presents a task run and themed code samples in both themes", async ({page}) => {
  await page.goto(prototype("tool-audit"));
  await expect(page.getByRole("navigation", {name: "Review views"}).getByRole("button", {name: "Code samples"})).toHaveCount(0);
  await page.getByRole("link", {name: "Task run design proposal", exact: true}).click();
  await expect(page).toHaveURL(prototype("task-run-preview"));
  const task = page.getByRole("region", {name: "Task run design proposal"});
  const stopped = task.getByRole("article", {name: "Example stopped task run"});
  const working = task.getByRole("article", {name: "Example working task run"});
  await expect(stopped.getByText("The goal check couldn’t finish because the run summary was cut off.")).toBeVisible();
  await expect(stopped.getByRole("button", {name: "Try again"})).toBeVisible();
  await expect(stopped.getByText("72 used · 1 didn’t work")).toBeVisible();
  await expect(stopped.getByText("Scanning frozen recovery files")).toBeHidden();
  await stopped.getByText("Technical details (110 entries)").press("Enter");
  await expect(stopped.getByText("Scanning frozen recovery files")).toBeVisible();
  await expect(stopped.getByRole("button", {name: "Copy output"})).toBeVisible();
  await expect(task.getByRole("radio")).toHaveCount(0);
  await expect(stopped).toBeVisible();
  await expect(working.getByText("Draft outreach for the first 14 accounts")).toBeVisible();
  await expect(working.getByText("Saving progress")).toBeVisible();
  await page.getByRole("link", {name: "Task report formatting", exact: true}).click();
  await expect(page).toHaveURL(prototype("tool-code-examples"));
  await page.reload();
  const report = page.getByRole("region", {name: "Task report formatting"});
  const inline = report.locator("p > code").filter({hasText: "sleep 60"});
  const fence = report.locator(".report-code");
  await expect(fence.locator("header")).toHaveText("sh");
  await expect(fence.getByRole("button", {name: "Copy code"})).toBeVisible();
  await expect(fence.locator("pre code")).toHaveText("pnpm test -- title-regression");
  await fence.locator("pre").focus();
  await expect(fence.locator("pre")).toBeFocused();
  for (const [theme, ink, background] of [
    ["dark", "rgb(245, 246, 248)", "rgb(32, 55, 80)"],
    ["light", "rgb(32, 36, 43)", "rgb(228, 240, 244)"],
  ] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(inline).toHaveCSS("color", ink);
    await expect(fence).toHaveCSS("background-color", background);
  }
});

test("delayed setup promises email only in the reported preview", async ({page}) => {
  for (const state of ["waiting", "reported"]) {
    const url = new URL(prototype("workspace-setup"));
    url.searchParams.set("setup", state);
    await page.goto(url.href);
    const card = page.getByRole("region", {name: "Setting up your workspace"});
    await expect(card.getByRole("status")).toHaveText("This is taking longer than usual");
    await expect(card.getByText(/We’ll email you/)).toHaveCount(state === "reported" ? 1 : 0);
    await expect(card.getByRole("link", {name: "Discord"})).toHaveAttribute("href", "https://discord.gg/H9hH2nqQjh");
    await card.getByRole("button", {name: "Check again"}).click();
    await expect(page.locator("#message")).toBeFocused();
  }
});

test("the setup demo enables Continue only after confirming readiness", async ({page}) => {
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1_000));
  await page.goto(prototype("workspace-setup"));
  const setup = page.getByRole("region", {name: "Setting up your workspace"});
  const next = setup.getByRole("button", {name: "Continue to New fleet"});
  await expect(next).toBeDisabled();
  await expect(setup.getByRole("status")).toHaveText("Creating your account");
  await page.clock.runFor(2_399);
  await expect(next).toBeDisabled();
  await page.clock.runFor(1);
  await expect(setup.getByRole("status")).toHaveText("Workspace ready");
  await expect(next).toBeEnabled();
  await next.click();
  await expect(page).toHaveURL(prototype("empty"));
  await expect(page.locator("#message")).toBeFocused();
});

test("workspace setup previews each app connection recovery with the app’s copy", async ({page}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(prototype("workspace-setup"));
  await page.getByRole("link", {name: "Connection screens"}).click();
  await expect(page).toHaveURL(prototype("app-connection"));
  await expect(page).toHaveTitle("App connection recovery · agentsfleet");
  const gallery = page.getByRole("region", {name: "App connection recovery"});
  await expect(gallery.getByRole("heading", {level: 2})).toBeFocused();
  await expect(gallery.getByRole("article")).toHaveCount(4);
  for (const {title, description} of Object.values(APP_FAILURE_COPY)) {
    const sample = gallery.getByRole("article", {name: title});
    await expect(sample.getByText(description, {exact: true})).toBeVisible();
    await expect(sample.getByRole("link", {name: "Back to Apps & tools"})).toHaveAttribute("href", "#connections");
  }
  await gallery.getByRole("link", {name: "Workspace setup"}).click();
  await expect(page).toHaveURL(prototype("workspace-setup"));
  await expect(page.getByRole("heading", {name: "Setting up your workspace"})).toBeFocused();
  await expect(page.getByRole("button", {name: "Continue to New fleet"})).toBeInViewport();
  await page.getByRole("link", {name: "Connection screens"}).click();
  await expect(page).toHaveURL(prototype("app-connection"));
  await gallery.getByRole("article", {name: "Couldn’t confirm the connection"}).getByRole("link").click();
  await expect(page).toHaveURL(prototype("connections"));
});

test("workspace setup opens New fleet before sending the first task", async ({page}) => {
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1_000));
  await page.goto(prototype("sign-up"));
  await page.getByRole("button", {name: "Preview loading"}).click();
  const setup = page.getByRole("region", {name: "Setting up your workspace"});
  await expect(setup).toBeVisible();
  await expect(setup.getByRole("status")).toHaveText("Creating your account");
  await expect(page).toHaveURL(prototype("sign-up-loading"));
  await page.clock.runFor(2_400);
  await expect(page).toHaveURL(prototype("empty"));
  const composer = page.locator("#message");
  await expect(composer).toBeFocused();
  await composer.fill("Gather the latest leads.");
  await composer.press("Enter");
  await expect(page).toHaveURL(/#fleet-1$/);
});

test("the retry countdown recovers automatically and Retry now skips the wait", async ({page, isMobile}) => {
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1_000));
  await page.goto(prototype("workspace-retry"));
  await expect(page).toHaveURL(prototype("workspace-retry"));
  const countdown = page.getByRole("status").filter({hasText: /^Retrying in /});
  await expect(countdown).toHaveText("Retrying in 2s · attempt 2");
  if (!isMobile) {
    await page.locator(".workspace-opening-art").hover();
    await expect(page.locator(".workspace-opening-sweep")).toHaveCSS("animation-name", "workspace-signal-hover");
  }
  await page.clock.runFor(1_000);
  await expect(countdown).toHaveText("Retrying in 1s · attempt 2");
  await page.clock.runFor(1_000);
  await expect(page).toHaveURL(prototype("empty"));
  await expect(page.locator("#message")).toBeFocused();

  await page.goto(prototype("workspace-retry-slow"));
  const slow = page.getByRole("region", {name: "Still couldn’t open this page"});
  await expect(slow.getByText("We’ll keep trying while this page is open.")).toBeVisible();
  await expect(slow.getByRole("status")).toHaveText("Retrying in 30s · attempt 4");
  await page.clock.runFor(1_000);
  await expect(slow.getByRole("status")).toHaveText("Retrying in 29s · attempt 4");
  await page.getByRole("button", {name: "Retry now", exact: true}).click();
  await expect(page).toHaveURL(prototype("empty"));
  await expect(page.locator("#message")).toBeFocused();

  await page.goto(prototype("workspace-retry"));
  await page.getByRole("button", {name: "Sign in", exact: true}).click();
  await page.clock.runFor(2_000);
  await expect(page).toHaveURL(prototype("sign-in"));
});

test("the short opening motion respects reduced motion and fits a phone", async ({page, isMobile}) => {
  await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1440, height: 920});
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(prototype("workspace-setup"));
  const card = page.getByRole("region", {name: "Setting up your workspace"});
  await expect(card).toBeInViewport({ratio: 1});
  const mascot = card.locator(".guffy-portrait");
  await expect(mascot).toHaveCSS("animation-name", "workspace-guffy-arrive");
  if (!isMobile) {
    await card.locator(".workspace-opening-art").hover();
    await expect(card.locator(".workspace-opening-star").first()).toHaveCSS("animation-name", "workspace-star-glint");
  }
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(mascot).toHaveCSS("animation-name", "none");
  await expect(card.locator(".workspace-opening-star").first()).toHaveCSS("animation-name", "none");
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
});

test("the setup animation and both controls fit in a short landscape window", async ({page}) => {
  await page.setViewportSize({width: 568, height: 320});
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(prototype("workspace-setup"));
  await expect(page.locator(".guffy-portrait")).toBeInViewport({ratio: 1});
  await expect(page.getByRole("button", {name: "Replay animation"})).toBeInViewport({ratio: 1});
  await expect(page.getByRole("button", {name: "Continue to New fleet"})).toBeInViewport({ratio: 1});
});

test("landscape recovery offers a visible retry action and reveals the composer", async ({page}) => {
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1_000));
  for (const viewport of [{width: 568, height: 320}, {width: 932, height: 430}]) {
    await page.setViewportSize(viewport);
    await page.goto(prototype("workspace-retry"));
    await expect(page.getByRole("heading", {name: "Trying again"})).toBeInViewport({ratio: 1});
    await expect(page.getByRole("button", {name: "Retry now"})).toBeInViewport({ratio: 1});
  }
  await page.clock.runFor(2_000);
  const composer = page.locator("#message");
  await expect(composer).toBeInViewport();
  await expect(composer).toBeFocused();
});

test("recovery waits for the workspace switcher to close", async ({page}) => {
  await page.clock.install({time: CLOCK});
  await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1_000));
  await page.goto(prototype("workspace-retry"));
  await page.keyboard.press("Control+k");
  const switcher = page.getByRole("dialog", {name: "Go to"});
  const query = switcher.getByRole("searchbox", {name: "Search fleets and pages"});
  await query.fill("Models");
  await page.clock.runFor(2_000);
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("Models");
  await expect(page).toHaveURL(prototype("workspace-retry"));
  await switcher.getByRole("button", {name: "Close dialog"}).click();
  await expect(switcher).toBeHidden();
  await page.clock.runFor(100);
  await expect(page).toHaveURL(prototype("empty"));
  await expect(page.locator("#message")).toBeFocused();
});

test.describe("Standalone recovery", () => {
  // Use a whole number of device pixels per CSS pixel for the full-viewport comparison.
  test.use({deviceScaleFactor: 2});

  test("an extended outage opens the composer automatically when workspace reads recover", async ({page, chatProbe}) => {
    const workspace = {id: WORKSPACE, name: "Release workspace", created_at: CLOCK.toISOString(), ...OWN_ACCOUNT};
    let reads = 0;
    let available = false;
    await page.route("**/v1/tenants/me/workspaces*", route => {
      reads++;
      return available
        ? route.fulfill({json: {...pageOf([workspace]), tenant_id: OWN_ACCOUNT.account.tenant_id}})
        : route.fulfill({status: 503, json: {title: "Service unavailable"}});
    });
    await page.clock.install({time: CLOCK});
    await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1000));
    await page.goto(chatProbe + "/?entryOutage&newFleet=1");
    await expect(page.getByRole("heading", {name: "We’re reconnecting"})).toBeVisible();
    for (const delay of [3000, 6000, 12000]) {
      const timer = await page.getByRole("timer").elementHandle();
      await page.clock.fastForward(delay);
      await timer.waitForElementState("hidden");
    }
    await expect(page.getByRole("heading", {name: "We’re still reconnecting"})).toBeVisible();
    expect(reads).toBe(3);
    available = true;
    await page.clock.fastForward(30000);
    const draft = page.getByRole("form", {name: "New fleet composer"}).getByRole("textbox");
    await expect(draft).toBeEditable();
    await draft.fill("Continue the review");
    await page.clock.fastForward(60000);
    await expect(draft).toHaveValue("Continue the review");
    expect(reads).toBe(4);
  });

  test("the standalone outage matches the review and keeps recovery open during Orbit", async ({page, chatProbe, isMobile}) => {
    await page.setViewportSize(isMobile ? {width: 390, height: 844} : {width: 1473, height: 463});
    await page.emulateMedia({reducedMotion: "reduce"});
    await page.clock.install({time: CLOCK});
    await page.clock.pauseAt(new Date(CLOCK.valueOf() + 1000));
    await page.goto(chatProbe + "/?entryOutage");
    await expect(page.getByRole("heading", {name: "We’re reconnecting"})).toBeVisible();
    const timer = page.getByRole("timer");
    const countdown = await timer.innerText();
    const actual = await page.screenshot();
    const [game] = await Promise.all([
      page.context().waitForEvent("page"),
      page.getByRole("link", {name: /Play Orbit/}).click(),
    ]);
    await game.getByRole("button", {name: "Serve", exact: true}).click();
    await expect(game.getByRole("status")).toHaveText("In play");
    await game.close();
    await expect(timer).toBeVisible();

    await page.goto(prototype("workspace-outage"));
    // The design shows a fixed sample. Production staggers the actual wait per browser.
    await page.getByRole("timer").evaluate((node, text) => { node.textContent = text; }, countdown);
    const design = await page.screenshot();
    if (!actual.equals(design)) {
      await test.info().attach("entry", {body: actual, contentType: "image/png"});
      await test.info().attach("design", {body: design, contentType: "image/png"});
    }
    expect(actual.equals(design)).toBe(true);
  });
});
