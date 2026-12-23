import {expect, test} from "@playwright/test";
import { catalogToolCases } from "../../../../../tests/fixtures/fleet-tool-cases";

const review = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

test("a received invite is accepted in the Pending invitations list on Team", async ({page}) => {
  const time = new Date("2026-12-07T11:08:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  const link = review("team?invite=linkwarden-review");
  await page.goto(link);
  await expect(page).toHaveURL(link);
  const team = page.getByRole("main");
  await expect(team.getByRole("heading", {name: "Team", exact: true})).toBeVisible();
  const pending = team.getByRole("region", {name: "Pending invitations", exact: true});
  await expect(pending.getByRole("heading")).toBeFocused();
  await expect(pending).toContainText("Indy’s account");
  await expect(pending).toContainText("kishore@example.com");
  await expect(pending).toContainText("leon.park@example.com");
  await pending.getByRole("button", {name: "Accept", exact: true}).press("Enter");
  await expect(pending.getByRole("button", {name: "Accepting…", exact: true})).toBeDisabled();
  await page.clock.fastForward(750);
  await expect(pending.getByRole("status")).toContainText("Its workspaces are available in the workspace switcher.");
  await expect(pending.getByRole("button", {name: "Accept", exact: true})).toHaveCount(0);
  await expect(pending).toContainText("leon.park@example.com");
  await expect(team.getByText("Open workspace", {exact: true})).toHaveCount(0);
  expect(await pending.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  await expect(page).toHaveURL(review("team"));
});

test("the prototype answers a question with the conversation composer", async ({page}) => {
  await page.goto(review("linkwarden-question"));
  const question = page.getByRole("region", {name: "Question for you", exact: true});
  const task = page.getByRole("complementary", {name: "Fleet summary"}).getByRole("button", {name: /Fix the title check/});
  await expect(task).toContainText("Waiting for you");
  await expect(question.getByText("Reply in chat.")).toBeVisible();
  const input = page.getByPlaceholder("Reply to the fleet’s question…");
  await input.fill("Keep punctuation.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page.locator("#restore-journey .user-bubble").last()).toHaveText("Keep punctuation.");
  await expect(task).toContainText("Working");
  await expect(question).toHaveCount(0);
  await expect(page.getByPlaceholder("Message your fleet…")).toHaveValue("");
});

test("the populated navigation lists fleet chats and keeps credits in the footer", async ({page, isMobile}) => {
  test.skip(isMobile, "The mobile sidebar uses an off-canvas fleet list");
  await page.setViewportSize({width: 1120, height: 660});
  await page.goto(review("linkwarden-restore"));
  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const restore = nav.getByRole("link", {name: "Restore and verify", exact: true});
  await expect(restore).toBeVisible();
  await expect(restore.locator(".overflow-label > span")).toHaveText("Restore and verify");
  await expect(nav.getByRole("button", {name: /Edit Restore and verify/})).toHaveCount(0);
  const usage = nav.getByRole("button", {name: /Usage.*Credits.*\$5\.00/});
  await expect(usage).toBeVisible();
  expect((await usage.boundingBox())?.y).toBe((await page.locator("#account-toggle").boundingBox())?.y);
  await expect(page.getByRole("link", {name: /tightening review/i})).toHaveCount(0);
  await expect(page.getByRole("button", {name: "Model proposal"})).toHaveCount(0);
  const firstTabs = ["App loading", "Sign in", "Sign up", "New fleet", "Conversation"];
  const tabs = await page.locator(".review-links button[data-view]").allTextContents();
  expect(tabs.slice(0, firstTabs.length)).toEqual(firstTabs);
  const geometry = await nav.evaluate(rail => {
    const {right, bottom} = rail.getBoundingClientRect();
    const footer = rail.querySelector(".rail-bottom")!.getBoundingClientRect();
    const edges = Array.from(rail.querySelectorAll(".fleet-row"), row => row.getBoundingClientRect().right);
    return {right, bottom, footerBottom: footer.bottom, edges};
  });
  expect(geometry.edges.length).toBeGreaterThan(1);
  expect(Math.max(...geometry.edges)).toBeLessThan(geometry.right);
  expect(geometry.footerBottom).toBeLessThan(geometry.bottom);
  await usage.click();
  await expect(page.locator("#page-title")).toHaveText("Usage");
});

test("Conversation opens the restore fleet in the workspace list", async ({page}) => {
  await page.goto(review("empty"));
  const tabs = page.locator(".review-links");
  const conversation = tabs.getByRole("button", {name: "Conversation", exact: true});
  await conversation.click();
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await expect(tabs.getByRole("button", {name: /^(Fleet chat review|Fleet handoff|Activity|Error|Wake-up|Web search|MCP scout)$/i})).toHaveCount(0);

  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const fleets = nav.getByRole("button", {name: "Your Fleets", exact: true});
  if (await fleets.getAttribute("aria-expanded") === "false") await fleets.click();
  await expect(nav.getByRole("region", {name: "Fleet conversations"}).getByRole("link").first()).toHaveText("Restore and verify");
  await nav.getByRole("link", {name: "Restore and verify", exact: true}).click();
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await expect(page.locator("#page-title")).toHaveText("Restore and verify");
  await expect(conversation).toHaveAttribute("aria-current", "page");
});

test("the Linkwarden scenarios share a fleet and survive history navigation", async ({page}) => {
  await page.goto(review("review"));
  await expect(page.getByRole("main").locator('a[href^="#linkwarden"], a[href^="#guffbolt"], a[href="#mcp-scout"]')).toHaveCount(0);
  await page.locator('.review-links [data-view="conversation"]').click();
  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const links = nav.getByRole("region", {name: "Fleet conversations", includeHidden: true});
  const openFleet = async (label: string) => {
    const target = links.getByRole("link", {name: label, exact: true});
    if (!await target.isVisible()) await nav.getByRole("button", {name: "Your Fleets"}).click();
    await target.press("Enter");
  };
  await expect(links.locator("a").first()).toHaveText("Restore and verify");
  const recovery = page.locator(".fleet-example-group > summary").filter({hasText: "Workspace recovery"});
  await recovery.press("Enter");
  await expect(page.locator('[data-embedded-case="guffbolt-review"]')).toContainText("Original task stopped at the goal check");
  await expect(page.locator('[data-embedded-case="linkwarden-retry"]')).toContainText("The model timed out.");
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await page.goto(review("guffbolt-review"));
  await expect(page).toHaveURL(review("guffbolt-review"));
  await expect(page.locator(".recorded-task-status")).toHaveText(["Blocked", "Blocked"]);
  await page.goto(review("linkwarden-retry"));
  await expect(page).toHaveURL(review("linkwarden-retry"));
  await page.goBack();
  await expect(page).toHaveURL(review("guffbolt-review"));
  await expect(links.locator("a[aria-current=page]")).toHaveText("Restore and verify");
  await page.goForward();
  await expect(page).toHaveURL(review("linkwarden-retry"));
  await page.reload();
  await expect(page.locator("#restore-model-error .retry-action")).toBeFocused();
  await openFleet("Tool walkthrough");
  await expect(page).toHaveURL(review("tool-audit"));
  await page.goto(review("linkwarden-tools"));
  await expect(links.locator("a[aria-current=page]")).toHaveText("Tool walkthrough");
  await page.reload();
  await expect(page.locator("#tool-reference > summary")).toBeFocused();
  await expect(page.locator('#tool-reference details[id^="tool-case-"]')).toHaveCount(catalogToolCases.length);
  await openFleet("Restore and verify");
  await expect(page.locator("#restore-task-details > summary")).toBeFocused();
  await page.goto(review("mcp-scout"));
  await expect(page.locator("#page-title")).toHaveText("Restore and verify");
  await expect(page.getByText("With MCP tools · Sample conversation")).toBeVisible();
  await expect(links.locator("a[aria-current=page]")).toHaveText("Restore and verify");
  await expect(page.getByRole("navigation", {name: "Review views"}).getByRole("button", {name: "Conversation"})).toHaveAttribute("aria-current", "page");
});

test("the Goal and checks header is centered between its dividers", async ({ page }) => {
  await page.goto(review("linkwarden-restore"));
  const disclosure = page.locator("#restore-goal");
  const summary = disclosure.locator(":scope > summary");
  const label = summary.getByText("Goal and checks", {exact: true});
  await expect(label).toBeVisible();
  expect(await label.evaluate(node => {
    const text = node.getBoundingClientRect();
    const details = node.closest("details");
    const recovery = node.closest(".task-journey")?.querySelector("#restore-recovery");
    if (!details || !recovery) throw new Error("Missing restore dividers");
    const topDivider = details.getBoundingClientRect().top;
    const bottomDivider = recovery.getBoundingClientRect().top;
    return Math.abs((text.top - topDivider) - (bottomDivider - text.bottom));
  })).toBeLessThanOrEqual(1);
  await summary.press("Enter");
  await expect(disclosure.getByRole("heading", {name: "Completion checks"})).toBeVisible();
  expect(await label.evaluate(node => {
    const text = node.getBoundingClientRect();
    const row = node.closest("summary")!.getBoundingClientRect();
    return Math.abs((text.top - row.top) - (row.bottom - text.bottom));
  })).toBeLessThanOrEqual(1);
});

test("five files preview an inline list with a stable toggle", async ({page}) => {
  await page.goto(review("linkwarden-tools"));
  await page.getByRole("group", {name: "Files and patches", exact: true}).locator(":scope > summary").click();
  const example = page.getByRole("region", {name: "Changed files", exact: true});
  await expect(example.locator(".file-path:visible")).toHaveCount(5);
  const all = example.getByRole("button", {name: "View all 32 files"});
  await all.press("Enter");
  const list = example.getByRole("region", {name: "Changed file paths"});
  await expect(list.locator(".file-path")).toHaveCount(32);
  await expect(list.locator(".changed-file > i[aria-hidden=true] > svg")).toHaveCount(32);
  await expect(list.getByText("ui/packages/app/tests/task-read-transport.test.ts", {exact: true})).toHaveCount(1);
  expect(await list.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(list).toHaveAttribute("tabindex", "0");
  await page.keyboard.press("Shift+Tab");
  await expect(list).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(example.getByRole("button", {name: "Show fewer files"})).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(list).not.toHaveAttribute("tabindex");
  await expect(all).toBeFocused();
  await expect(example.locator(".file-path:visible")).toHaveCount(5);
});

test("the task disclosure keeps keyboard focus when the fleet needs a decision", async ({page}) => {
  const time = new Date("2026-12-08T12:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1000));
  await page.goto(review("linkwarden-restore"));
  const task = page.locator("#restore-task-details > summary");
  await expect(task).toBeFocused();
  await expect(task).toContainText("Waiting for CI");
  await page.emulateMedia({reducedMotion: "no-preference"});
  const wait = task.getByText("Waiting for CI", {exact: true});
  await expect(wait).toHaveCSS("animation-name", "chat-status-sweep");
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(wait).toHaveCSS("animation-name", "none");
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.clock.fastForward(6501);
  await expect(task).toContainText("Blocked");
  await expect(page.locator("#restore-task-details .blocked-hint")).toContainText("Check the conversation");
  await expect(task.locator('[data-chat-loading="true"]')).toHaveCount(0);
  await expect(task).toBeFocused();
});

test("the reference distinguishes turn outcomes and preserves interrupted command details", async ({page}) => {
  await page.goto(review("linkwarden-tools"));
  const turns = page.getByRole("group", {name: "Turn outcome examples"});
  await turns.locator(":scope > summary").click();
  await expect(turns.locator('[data-status="waiting"]')).toContainText("Waiting for reply.");
  await expect(turns.locator('[data-status="sleeping"]')).toContainText("Timer Sleeping until scheduled wake.");
  await expect(turns.locator('[data-status="recorded"]')).toContainText("Subagent Recorded.");
  await expect(turns.locator('[data-status="fleet_error"]')).toContainText("The run expired");
  await page.getByRole("group", {name: "Command outcome examples"}).locator(":scope > summary").click();
  await page.locator("#tool-interrupted > summary").click();
  await expect(page.locator("#tool-interrupted footer")).toHaveText("Interrupted");
  await expect(page.getByText("Only partial output was saved.")).toBeVisible();
});

test("Pushover explains how to receive alerts before and after connecting", async ({page}) => {
  await page.goto(review("connections"));
  const app = page.getByRole("group", {name: "Pushover"});
  const hint = "To get alerts on your phone, install Pushover for iOS or Android and sign in with the same Pushover account.";
  await expect(app.getByText(hint)).toBeVisible();
  await app.getByRole("button", {name: "Connect Pushover"}).click();
  await expect(app.getByRole("button", {name: "Disconnect Pushover"})).toBeVisible();
  await expect(app.getByText(hint)).toBeVisible();
});

test("the Linkwarden conversation keeps each grouped command and the full recovery log inline", async ({page}) => {
  await page.goto(review("linkwarden-restore"));
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const commands = chat.getByRole("group", {name: "Worked · 3 steps"});
  await expect(commands.locator(':scope > summary [data-icon="warning"]')).toHaveCount(0);
  await commands.locator(":scope > summary").click();
  await expect(commands.getByRole("listitem")).toHaveCount(3);

  const checkout = commands.locator("#checkout-call");
  const recovered = commands.locator("#test-call");
  const retry = commands.locator("#retry-call");
  await expect(recovered.locator("summary")).toContainText("Ran command");
  await expect(recovered.locator("summary .row-state")).toHaveText("Exit 1 (recovered)");
  await expect(recovered).toHaveAttribute("data-state", "Recovered");
  for (const call of [checkout, recovered, retry]) {
    await expect(call.locator(".inline-chat-detail .tool-output")).toBeHidden();
    await call.locator(":scope > summary").click();
  }
  await expect(recovered.locator("footer")).toHaveText("Exit 1");
  await expect(recovered.getByText("1 test failed")).toBeVisible();
  await expect(retry.locator("footer")).toHaveText("Exit 0");
  await expect(retry.getByText("1 test passed")).toBeVisible();

  for (const [detail, name, revealed, result] of [
    [checkout.getByRole("region", {name: "Command output", exact: true}), "Command output", "(push)", "Exit 0"],
    [chat.getByRole("region", {name: "Task activity", exact: true}).filter({has: page.locator("#restore-activity-lines")}), "Task activity", "128 of 128 objects verified", "Recovery point saved"],
  ] as const) {
    const panel = detail.locator(".tool-output");
    const content = panel.getByText(revealed);
    await expect(content).toBeHidden();
    await expect(panel.locator("header")).toHaveText(name);
    await expect(panel.locator("footer")).toHaveText(result);
    await detail.getByRole("button", {name: "Show all"}).click();
    await expect(content).toBeVisible();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await detail.getByRole("button", {name: "Show less"}).click();
    await expect(content).toBeHidden();
  }
  await expect(chat.locator(".user-bubble ol li")).toHaveCount(2);
});

test("the Linkwarden conversation displays recorded tool results and arguments in separate inline panels", async ({page}) => {
  await page.goto(review("linkwarden-restore"));
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const progress = chat.getByRole("group", {name: "Plan", exact: true});
  await expect(progress).toHaveCount(1);
  await expect(progress.getByText("2/3 complete")).toBeVisible();
  await progress.locator(":scope > summary").press("Enter");
  await expect(progress.getByRole("listitem")).toHaveCount(3);
  const verifier = chat.getByRole("region", {name: "Subagent 1", exact: true});
  await expect(verifier.locator(".helper-heading strong")).toHaveText("Subagent 1");
  const handBack = verifier.locator("summary").filter({hasText: "Read hand-back"});
  const report = verifier.locator(".subagent-report");
  await expect(verifier.getByText("Done", {exact: true})).toBeVisible();
  await expect(report).toBeHidden();
  await handBack.press("Enter");
  await expect(report).toBeVisible();
  await expect(report).toHaveCSS("white-space", "pre-wrap");
  expect(await report.textContent()).toBe("The 128 restored entries match the saved digests.\nThe untracked digest file was restored.");
  const steer = chat.locator(".user-bubble").filter({hasText: "For the title regression task"});
  await expect(steer).toBeVisible();
  await expect(steer).not.toContainText("task_input");

  const evidence = chat.getByRole("group", {name: "Reviewed files and checks"});
  await evidence.locator(":scope > summary").click();
  await evidence.locator("#restore-plan-call > summary").click();
  const plan = evidence.locator(".tool-plan");
  await expect(plan.locator("small")).toHaveText(["Done", "In progress", "Pending"]);

  await evidence.locator("#restore-file-change > summary").click();
  const changes = evidence.locator("#restore-file-change");
  await expect(changes.locator(".chat-log code")).toHaveText("CAUSE.md  +2");

  const request = evidence.locator("#restore-http-call");
  await request.locator(":scope > summary").click();
  await expect(request.getByRole("region", {name: "Response"}).getByText("HTTP 200")).toBeVisible();
  const input = request.locator(".tool-input pre");
  await expect(input).toBeHidden();
  await request.getByText("Recorded input", {exact: true}).click();
  await expect(input).toBeVisible();
  await expect(input).toContainText("https://api.github.com/repos/agentsfleet/linkwarden/pulls/11");

  const start = chat.locator("#restore-helper-start");
  await start.locator("xpath=ancestor::details[1]/summary").click();
  await start.locator(":scope > summary").click();
  await expect(start.getByText("Subagent 1 started", {exact: true})).toBeVisible();

  const session = chat.getByRole("group", {name: "Ran command · 1 session"});
  await session.locator(":scope > summary").click();
  await session.locator("#verify-call > summary").click();
  await session.locator("#verify-poll > summary").click();
  await expect(session.locator("footer")).toHaveText(["Process running when recorded · session 67", "Exit 0"]);
  await session.getByText("Command options", {exact: true}).click();
  const options = session.locator("#verify-call-input");
  await expect(options).toContainText('"wait_ms_before_async": 1000');
  await expect(options).not.toContainText('"command_line"');
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("Linkwarden shows its sections immediately and opens task details in the conversation", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 1280, height: 520});
  const url = new URL(review("linkwarden-restore"));
  url.searchParams.set("task-details", "unavailable");
  await page.goto(url.href);
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  expect(await summary.locator(":scope > section").evaluateAll(sections => sections.map(section => section.getAttribute("aria-label"))))
    .toEqual(["Durable tasks", "Changes", "Pull requests", "Subagents", "Background processes", "Wakes on", "Can access", "Repositories", "Output", "Sources"]);
  await expect(summary.getByText("Fleet details", {exact: true})).toHaveCount(0);
  await expect(summary.getByRole("region", {name: "Subagents"}).locator("summary")).toHaveText("Subagent 1Done");
  await expect(summary.getByRole("region", {name: "Pull requests"}).getByRole("link")).toBeVisible();
  await summary.getByRole("button", {name: /Fix the title check on PR #11/}).click();
  const task = chat.getByRole("region", {name: "Task details", exact: true});
  await task.getByRole("button", {name: "Reload details"}).click();
  await expect(task.locator("#restore-goal > summary")).toBeFocused();
  await expect(task.getByRole("link", {name: "agentsfleet/linkwarden #11"})).toBeVisible();
  expect(await summary.evaluate(panel => panel.scrollWidth <= panel.clientWidth)).toBe(true);
});
