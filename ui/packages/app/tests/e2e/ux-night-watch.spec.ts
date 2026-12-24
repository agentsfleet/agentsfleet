import {copyFile} from "node:fs/promises";
import {pathToFileURL} from "node:url";
import {expect, test} from "@playwright/test";

const review = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

test("the conversation has one retry action and reports when the check succeeds", async ({page}) => {
  const time = new Date("2026-11-23T00:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.goto(review("failure"));
  await expect(page.locator(".error-card")).toHaveCount(0);
  await page.getByRole("button", {name: "Retry request"}).click();
  await expect(page.getByRole("button", {name: "Trying again…"})).toBeDisabled();
  await page.clock.fastForward(700);
  await expect(page.getByText("Reconnected. Release v2.8.1 is healthy.", {exact: true}).first()).toBeVisible();
  await expect(page.getByRole("button", {name: "Retry request"})).toHaveCount(0);
});

test("an addressed preview opens the new turn and quotes its streamed reply", async ({page}) => {
  const time = new Date("2026-11-23T00:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("empty"));
  const input = page.locator("#message");
  await input.fill("Monitor the rollout.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page).toHaveURL(/#fleet-1$/);
  await page.clock.runFor(2_000);
  await input.fill("@linkwarden-restore Hello");
  await input.press("Enter");
  const reply = page.locator("[data-preview-reply]");
  await expect(page).toHaveURL(/#linkwarden-restore$/);
  await expect(page.getByText("Hello", {exact: true})).toBeInViewport();
  await expect(reply.getByRole("status", {name: "Sending…"})).toBeVisible();
  await page.clock.runFor(2_000);
  const answer = "Hello! What would you like me to check on the release?";
  await expect(reply.getByText(answer, {exact: true})).toBeVisible();
  await reply.getByRole("button", {name: "Quote response"}).click();
  await expect(input).toHaveValue(`> ${answer}\n\n`);
});

test("stopping a waiting or streaming preview keeps the stopped result and composer focus", async ({page}) => {
  const time = new Date("2026-11-23T00:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.goto(review("conversation"));
  const input = page.locator("#message");
  for (const waiting of [true, false]) {
    await input.fill("Hello");
    await input.press("Enter");
    const reply = page.locator("[data-preview-reply]").last();
    if (waiting) await expect(reply.getByRole("status", {name: "Sending…"})).toBeVisible();
    else {
      await page.clock.runFor(550);
      await expect(reply.locator(".preview-reply-text")).toBeVisible();
    }
    await page.getByRole("button", {name: "Stop", exact: true}).click();
    await page.clock.runFor(2_000);
    await expect(reply.getByText("Stopped.", {exact: true})).toBeVisible();
    await expect(input).toBeFocused();
  }
});

test("workspace search finds a fleet by address and keeps a draft across pages", async ({page}) => {
  await page.goto(review("empty"));
  await page.getByRole("textbox", {name:"Describe your new fleet"}).fill("Keep my draft.");
  await page.keyboard.press("Control+k");
  const query = page.getByRole("searchbox", {name:"Search fleets and pages"});
  await expect(query).toBeFocused();
  await query.fill("no such fleet");
  await expect(page.getByRole("dialog").getByRole("status")).toContainText("No matches");
  await query.fill("@linkwarden");
  await query.press("ArrowDown");
  const result = page.getByRole("dialog").getByRole("button", {name:"Restore and verify"});
  await expect(result).toBeFocused();
  await result.press("Enter");
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await page.getByRole("button", {name:"Search fleets and pages"}).click();
  await query.fill("New fleet");
  await query.press("Enter");
  await expect(page.getByRole("textbox", {name:"Describe your new fleet"})).toHaveValue("Keep my draft.");
});

test("the summary opens the plan and lets me draft a decision before sending it", async ({page,isMobile}) => {
  const time = new Date("2026-12-08T12:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.goto(review("linkwarden-question"));
  const toggle = page.locator("#summary-toggle");
  const summary = page.locator("#fleet-summary");
  if (!isMobile) {
    await toggle.click();
    await expect(summary).toBeHidden();
  }
  await toggle.click();
  await summary.getByRole("button", {name:"Show plan"}).click();
  await expect(page.locator("#restore-plan > summary")).toBeFocused();
  if (isMobile) await toggle.click();
  await summary.getByRole("button", {name:"Review question"}).click();
  const preference = page.getByRole("button", {name:"My preference…"});
  await expect(preference).toBeInViewport();
  await preference.click();
  const draft = page.getByPlaceholder("Reply to the fleet’s question…");
  await expect(draft).toHaveValue("My preference is ");
  await expect(draft).toBeFocused();
  await page.getByRole("button", {name:"Ask for details"}).click();
  await expect(draft).toHaveValue("Could you explain the options and trade-offs?");
  await draft.fill("Strip punctuation.");
  await expect(preference).toBeHidden();
  await expect(summary).toContainText("2 of 3 steps");
  await draft.press("Enter");
  await page.clock.fastForward(6501);
  await expect(summary).toContainText("3 of 3 steps");
  await expect(page.getByRole("region", {name:"Question for you"})).toHaveCount(0);
});

test("a standalone Terminal deep link loads the court and both typefaces offline", async ({page}, info) => {
  const file = pathToFileURL(info.outputPath("human_app.html"));
  await copyFile(new URL(review("terminal")), file);
  await page.context().setOffline(true);
  await page.goto(file.href + "#terminal");
  const game = page.getByRole("region", {name: "Orbit game"});
  await expect(game.locator("canvas")).toBeVisible();
  for (const font of ['700 13px Manrope', '400 13px "Commit Mono"']) {
    expect(await page.evaluate(async face => (await document.fonts.load(face)).length, font)).toBeGreaterThan(0);
  }
  await game.getByRole("button", {name: "Serve", exact: true}).click();
  await expect(game.getByRole("status")).toHaveText("In play");
});

test("Terminal opens Orbit directly and stays out of workspace navigation", async ({page}) => {
  await page.goto(review("empty"));
  await expect(page.locator(".rail [data-view=terminal]")).toHaveCount(0);
  await page.getByRole("navigation", {name:"Review views"}).getByRole("button", {name:"Terminal"}).click();
  const game = page.getByRole("region", {name:"Orbit game"});
  await expect(game.locator("canvas")).toBeFocused();
  await expect(page.getByLabel("Command", {exact:true})).toHaveCount(0);
  await game.getByRole("button", {name:"Quit"}).click();
  await page.getByRole("button", {name:"Play again"}).click();
  await expect(game.getByRole("status")).toHaveText("Ready to serve");
});

test("the account game runs without a shell or access to fleet data", async ({page}) => {
  await page.context().setOffline(true);
  await page.goto(new URL("../../public/orbit.html", import.meta.url).href);
  const game = page.getByRole("region", {name: "Orbit game"});
  await expect(game.locator("canvas")).toBeFocused();
  await game.getByRole("button", {name: "Serve", exact: true}).click();
  await expect(game.getByRole("status")).toHaveText("In play");
  await game.getByRole("button", {name: "Quit"}).click();
  await expect(page.getByRole("button", {name: "Play again"})).toBeFocused();
});

test("Night Watch replays Guffy’s flight without clearing the draft and respects reduced motion", async ({page}) => {
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(review("empty"));
  const draft = page.getByRole("textbox", {name: "Describe your new fleet"});
  await draft.fill("Watch the next release.");
  const flight = page.locator(".flight");
  const replay = page.getByRole("button", {name: "Replay Guffy’s flight"});
  await flight.evaluate(node => node.getAnimations({subtree: true}).forEach(animation => animation.finish()));
  await expect(flight.locator("img")).toHaveCSS("opacity", "1");
  await replay.press("Enter");
  await expect(flight.locator("img")).toHaveCSS("opacity", "0");
  await page.getByRole("button", {name: "Switch color theme"}).click();
  await expect(draft).toHaveValue("Watch the next release.");
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(replay).toBeHidden();
  await expect(flight.locator("img")).toHaveCSS("opacity", "1");
  await expect(flight).toHaveCSS("animation-name", "none");
  await page.getByRole("link", {name: "Review Night Watch"}).click();
  await expect(page.getByRole("navigation", {name: "Night Watch walkthrough"})).toBeVisible();
});

test("Sign-off and App loading open Guffy, and sign-in and sign-up have direct tabs", async ({page}) => {
  await page.goto(review("review"));
  for (const approval of ["Conversation approved", "App loading spinner approved", "CLI progress spinner and Orbit approved"]) {
    await expect(page.getByText(approval, {exact: true})).toBeVisible();
  }
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.getByRole("link", {name: "Guffy loader"}).click();
  const loader = page.getByRole("status", {name: "Opening your workspace…"});
  const guffy = loader.locator(".guffy-loader svg");
  await expect(guffy).toHaveCSS("animation-name", "guffy-hop");
  await expect(loader.getByText("agentsfleet")).toBeVisible();
  await expect(page.getByLabel("App loading preview")).toHaveCount(0);
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(guffy).toHaveCSS("animation-name", "none");
  for (const name of ["Sign in", "Sign up"]) {
    await page.getByRole("button", {name, exact: true}).click();
    await expect(page.getByRole("img", {name: /Guffy/})).toBeVisible();
    const greeting = name === "Sign in" ? "Welcome back." : "Start with a goal.";
    await expect(page.getByRole("heading", {name: greeting})).toBeVisible();
    await page.getByRole("button", {name: "Preview loading"}).click();
    await expect(page.getByRole("heading", {name: greeting})).toBeVisible();
    const status = page.getByRole("status");
    await expect(status.locator(".guffy-loader svg")).toBeVisible();
    await expect(status.getByText("agentsfleet")).toBeVisible();
  }
  await page.getByRole("button", {name: "App loading"}).click();
  await expect(guffy).toBeVisible();
});

test("Guffy returns at night and arrives at dawn with a single arrival", async ({page}) => {
  for (const [view, animation] of [["sign-in", "return-flight"], ["sign-up", "first-flight"]] as const) {
    await page.emulateMedia({reducedMotion: "no-preference"});
    await page.goto(review(view));
    const flight = page.locator(".flight");
    await expect(flight).toHaveCSS("animation-name", animation);
    await flight.locator("img").evaluate(async (image: HTMLImageElement) => {
      await image.decode();
      const sprite = new Image();
      if (!image.parentElement) throw new Error("Missing sprite container");
      sprite.src = getComputedStyle(image.parentElement, "::before").backgroundImage.slice(5, -2);
      await sprite.decode();
    });
    expect(await page.evaluate(async () => (await document.fonts.load("600 13px Manrope")).length)).toBeGreaterThan(0);
    await expect(page.locator(".horizon")).toHaveCSS("mask-image", /radial-gradient/);
    await flight.evaluate(node => node.getAnimations().forEach(item => item.finish()));
    await expect(page.locator(".guffy-hello button")).toHaveCount(0);
    await page.emulateMedia({reducedMotion: "reduce"});
    await expect(flight).toHaveCSS("animation-name", "none");
    await expect(flight.locator("img")).toHaveCSS("opacity", "1");
  }
});

test("CLI sign-in mirrors the local result without asking for authorization", async ({page}) => {
  await page.goto(review("cli-sign-in"));
  const result = page.getByRole("main");
  await expect(result.getByRole("heading", {name: "Authorization granted"})).toBeVisible();
  await expect(result.getByText("Return to your terminal to continue.")).toBeVisible();
  await expect(result.getByRole("button")).toHaveCount(0);
  await expect(result.getByLabel("Verification code")).toHaveCount(0);
});

test("native issue and support connections are independent of MCP servers", async ({page}) => {
  await page.goto(review("connections"));
  const apps = page.getByRole("region", {name:"Apps", exact:true});
  for (const name of ["Linear", "Jira", "Zoho Desk"]) {
    const connect = apps.getByRole("button", {name:"Connect " + name, exact:true});
    await connect.click();
    const disconnect = apps.getByRole("button", {name:"Disconnect " + name, exact:true});
    await expect(disconnect).toBeFocused();
    await disconnect.press("Enter");
    await expect(connect).toBeFocused();
  }
  await expect(page.getByRole("listitem", {name:"Linear"})).toContainText("Connected");
});

test("Orbit serves immediately and reports pickups, returns and misses in both motion modes", async ({page, isMobile}) => {
  const start = new Date("2026-12-08T12:00:00Z");
  await page.clock.install({time: start});
  await page.clock.pauseAt(new Date(start.valueOf() + 1_000));
  if (isMobile) await page.setViewportSize({width: 320, height: 640});
  await page.goto(review("orbit"));
  const game = page.getByRole("region", {name: "Orbit game"});
  const court = game.locator("canvas");
  const hint = game.getByRole("status");
  if (isMobile) {
    await page.evaluate(() => document.fonts.ready);
    await page.clock.runFor(400);
    await expect(game.getByRole("button", {name: "Serve", exact: true})).toBeInViewport({ratio: 1});
    const controls = await game.getByRole("button").evaluateAll(buttons => buttons.map(button => {
      const rect = button.getBoundingClientRect();
      return {width: Math.round(rect.width), height: Math.round(rect.height), bottom: rect.bottom};
    }));
    expect(controls).toHaveLength(6);
    expect(controls.every(rect => rect.width >= 44 && rect.height >= 44 && rect.bottom <= 640)).toBe(true);
  }
  const action = async (name: string, key: string) => {
    if (isMobile) await game.getByRole("button", {name}).tap();
    else await court.press(key);
  };
  for (const motion of ["no-preference", "reduce"] as const) {
    await page.emulateMedia({reducedMotion: motion});
    await action("Restart", "r");
    await expect(hint).toHaveText("Ready to serve");
    await action("Serve", "Space");
    await page.clock.runFor(620);
    await expect(hint).toHaveText("Star collected · +50");
    await expect(game.locator("[data-points]")).toHaveText("00050");
    for (let moves = 0; moves < 11; moves++) await action("Move right", "ArrowRight");
    await page.clock.runFor(985);
    await expect(hint).toHaveText("Rally ×1 · +10");
    await expect(game.locator("[data-points]")).toHaveText("00060");
    await expect(game.locator("[data-lives]")).toHaveText("3");
    await action("Restart", "r");
    await action("Serve", "Space");
    await page.clock.runFor(2000);
    await expect(hint).toHaveText("Missed · Serve again");
    await expect(game.locator("[data-lives]")).toHaveText("2");
    await expect(game.locator(".orbit-lives .spent")).toHaveCount(1);
    await expect(game.locator("[data-best]")).toHaveText("00060");
  }
  await action("Quit", "q");
  await expect(page.getByRole("button", {name: "Play again"})).toBeFocused();
  await expect(game).toHaveCount(0);
});

test("the recorded Linkwarden title comparison preserves the assignment and formats its hand-back", async ({page}) => {
  await page.goto(review("guffbolt-review"));
  const helper = page.getByRole("region", {name: "Subagent 1", exact: true});
  await helper.locator("summary").filter({hasText: "Read full assignment"}).click();
  const assignment = helper.locator("details .assignment-text");
  await expect(assignment).toHaveText("Compare two strings exactly, with no tools. ACTUAL (output of the candidate transformation that removes colons from the input \"Research: notes\"): \"Research notes\". EXPECTED: \"Research: notes\". Report: (1) whether they are byte-identical (yes/no), (2) the first differing character position (1-based) and both characters there, (3) the character lengths of each string. Be terse and precise.");
  const disclosure = helper.locator("summary").filter({hasText: "Read hand-back"});
  await disclosure.focus();
  await page.keyboard.press("Enter");
  const rows = helper.getByRole("listitem");
  await expect(rows).toHaveText([
    "Byte-identical: no.",
    'First differing position: 9. ACTUAL has a space (" "), EXPECTED has a colon (":").',
    'Lengths: ACTUAL "Research notes" = 14 characters. EXPECTED "Research: notes" = 15 characters.',
  ]);
  await expect(rows.locator("strong")).toHaveText(["Byte-identical:", "First differing position:", "Lengths:"]);
  await expect(rows.locator("code")).toHaveText(['" "', '":"', '"Research notes"', '"Research: notes"'], {useInnerText: false});
  expect(await helper.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  expect(await assignment.evaluate(el => el.scrollHeight <= el.clientHeight)).toBe(true);
  await page.keyboard.press("Space");
  await expect(helper.getByRole("list")).toHaveCount(0);
});
