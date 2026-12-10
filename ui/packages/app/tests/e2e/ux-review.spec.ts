import {expect, test} from "@playwright/test";
import keenHawk from "../../../../../tests/fixtures/fleets/keen-hawk.json";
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
  const restore = nav.getByRole("button", {name: "Restore and verify", exact: true});
  await expect(restore).toBeVisible();
  await expect(restore.locator(".overflow-label > span")).toHaveText("Restore and verify");
  await expect(nav.getByRole("button", {name: /Edit Restore and verify/})).toHaveCount(0);
  await expect(nav.getByRole("button", {name: /Credits.*\$5\.00/})).toHaveCSS("border-top-width", "0px");
  await expect(page.getByRole("link", {name: /tightening review/i})).toHaveCount(0);
  await expect(page.getByRole("button", {name: "Model proposal"})).toHaveCount(0);
  expect(await page.locator(".review-links button[data-view]").evaluateAll(buttons =>
    buttons.slice(0, 3).map(button => button.textContent))).toEqual(["App loading", "New fleet", "Conversation"]);
  const geometry = await nav.evaluate(rail => {
    const {right, bottom} = rail.getBoundingClientRect();
    const footer = rail.querySelector(".rail-bottom")!.getBoundingClientRect();
    const edges = Array.from(rail.querySelectorAll(".fleet-row"), row => row.getBoundingClientRect().right);
    return {right, bottom, footerBottom: footer.bottom, edges};
  });
  expect(geometry.edges).toHaveLength(1);
  expect(geometry.edges[0]).toBeLessThan(geometry.right);
  expect(geometry.footerBottom).toBeLessThan(geometry.bottom);
});

test("Conversation opens the single Linkwarden review fleet", async ({page}) => {
  await page.goto(review("empty"));
  const tabs = page.locator(".review-links");
  const conversation = tabs.getByRole("button", {name: "Conversation", exact: true});
  await conversation.click();
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await expect(tabs.getByRole("button", {name: /^(Fleet chat review|Fleet handoff|Activity|Error|Wake-up|Web search|MCP scout)$/i})).toHaveCount(0);

  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const fleets = nav.getByRole("button", {name: "Your Fleets", exact: true});
  if (await fleets.getAttribute("aria-expanded") === "false") await fleets.click();
  await expect(nav.getByRole("region", {name: "Fleet conversations"}).getByRole("button")).toHaveText(["Restore and verify"]);
  await nav.getByRole("button", {name: "Restore and verify", exact: true}).click();
  await expect(page).toHaveURL(review("linkwarden-restore"));
  await expect(page.locator("#page-title")).toHaveText("Restore and verify");
  await expect(conversation).toHaveAttribute("aria-current", "page");
});

test("the Linkwarden destinations stay in the fleet navigation and survive history navigation", async ({page}) => {
  await page.goto(review("review"));
  await expect(page.getByRole("main").locator('a[href^="#linkwarden"], a[href^="#guffbolt"], a[href="#mcp-scout"]')).toHaveCount(0);
  await page.locator('.review-links [data-view="conversation"]').click();
  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const links = nav.getByRole("group", {name: "Restore and verify views", includeHidden: true});
  const follow = async (label: string) => {
    const target = links.getByRole("link", {name: label, exact: true});
    if (!await target.isVisible()) await nav.getByRole("button", {name: "Your Fleets"}).click();
    await target.press("Enter");
  };
  await expect(links.locator("a")).toHaveText([
    "With a restore check", "With review evidence", "With tool examples", "With a model retry", "With MCP tools",
  ]);
  await follow("With review evidence");
  await expect(page).toHaveURL(review("guffbolt-review"));
  await expect(page.locator(".recorded-task-status")).toHaveText(["Blocked", "Blocked"]);
  await follow("With tool examples");
  await expect(page).toHaveURL(review("linkwarden-tools"));
  await page.reload();
  await expect(page.locator("#tool-reference > summary")).toBeFocused();
  await expect(page.locator('#tool-reference details[id^="tool-case-"]')).toHaveCount(catalogToolCases.length);
  await follow("With a model retry");
  await expect(page.locator("#restore-model-error .retry-action")).toBeFocused();
  await page.goBack();
  await expect(page).toHaveURL(review("linkwarden-tools"));
  await expect(links.locator("a[aria-current=page]")).toHaveText("With tool examples");
  await page.goForward();
  await expect(page).toHaveURL(review("linkwarden-retry"));
  await follow("With a restore check");
  await expect(page.locator("#restore-task-details > summary")).toBeFocused();
  await follow("With MCP tools");
  await expect(page).toHaveURL(review("mcp-scout"));
  await expect(page.locator("#page-title")).toHaveText("Restore and verify");
  await expect(page.getByText("With MCP tools · Sample conversation")).toBeVisible();
  await expect(links.locator("a[aria-current=page]")).toHaveText("With MCP tools");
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
    const topDivider = node.closest("details")!.getBoundingClientRect().top;
    const bottomDivider = node.closest(".task-journey")!.getBoundingClientRect().bottom;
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
  await page.clock.fastForward(6501);
  await expect(task).toContainText("Waiting for you");
  await expect(task).toBeFocused();
});

test("the Linkwarden conversation keeps each grouped command and the full recovery log inline", async ({page}) => {
  await page.goto(review("linkwarden-restore"));
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const commands = chat.getByRole("group", {name: "Work failed · 3 commands"});
  await commands.locator(":scope > summary").click();
  await expect(commands.getByRole("listitem")).toHaveCount(3);

  const checkout = commands.locator("#checkout-call");
  const failed = commands.locator("#test-call");
  const interrupted = commands.locator("#diff-call");
  for (const call of [checkout, failed, interrupted]) {
    await expect(call.locator(".inline-chat-detail .tool-output")).toBeHidden();
    await call.locator(":scope > summary").click();
  }
  await expect(failed.locator("footer")).toHaveText("Exit 1");
  await expect(failed.getByText("1 test failed")).toBeVisible();
  await expect(interrupted.locator("footer")).toHaveText("Interrupted");
  await expect(interrupted.getByText("Full output wasn’t kept for this call.")).toBeVisible();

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
  const verifier = chat.getByRole("region", {name: "Workspace verifier", exact: true});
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
  await expect(changes.locator(".chat-log pre")).toHaveText("CAUSE.md  +2");

  const request = evidence.locator("#restore-http-call");
  await request.locator(":scope > summary").click();
  await expect(request.getByRole("region", {name: "Response"}).getByText("HTTP 200")).toBeVisible();
  const input = request.locator(".tool-input pre");
  await expect(input).toBeHidden();
  await request.getByText("Recorded input", {exact: true}).click();
  await expect(input).toBeVisible();
  await expect(input).toContainText("https://api.github.com/repos/agentsfleet/linkwarden/pulls/11");

  const session = chat.getByRole("group", {name: "Ran command · 1 session"});
  await session.locator(":scope > summary").click();
  await session.locator("#verify-call > summary").click();
  await session.locator("#verify-poll > summary").click();
  await expect(session.locator("footer")).toHaveText(["Process running when recorded · session 67", "Exit 0"]);
  await session.getByText("Command options", {exact: true}).click();
  const options = session.locator("#verify-call-input");
  await expect(options).toContainText('"yield_time_ms": 1000');
  await expect(options).not.toContainText('"cmd"');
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
    .toEqual(["Durable tasks", "Changes", "Pull requests", "Subagents", "Background processes", "Wakes on", "Reports to", "Can access", "Output", "Sources"]);
  await expect(summary.getByText("Fleet details", {exact: true})).toHaveCount(0);
  await expect(summary.getByRole("region", {name: "Pull requests"}).getByRole("link")).toBeVisible();
  await summary.getByRole("button", {name: /Fix the title check on PR #11/}).click();
  const task = chat.getByRole("region", {name: "Task details", exact: true});
  await task.getByRole("button", {name: "Reload details"}).click();
  await expect(task.getByRole("link", {name: "Linkwarden pull request #11"})).toBeVisible();
  expect(await summary.evaluate(panel => panel.scrollWidth <= panel.clientWidth)).toBe(true);
});

test("the Linkwarden approval, composer and Summary share their left edges", async ({page, isMobile}) => {
  await page.goto(review("linkwarden-restore"));
  const approval = page.getByRole("region", {name: "GitHub write access", exact: true});
  const approve = approval.getByRole("button", {name: "Approve"});
  const deny = approval.getByRole("button", {name: "Deny"});
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  for (const width of isMobile ? [390, 320] : [1440]) {
    await page.setViewportSize({width, height: isMobile ? 844 : 850});
    for (const theme of ["dark", "light"]) {
      await page.evaluate(theme => {document.documentElement.dataset.theme = theme;}, theme);
      const [titleIcon, prose, primary, secondary, composer, wake, heading, access, output] = await Promise.all([
        approval.locator(".inline-chat-label svg").boundingBox(), approval.locator(":scope > p").last().boundingBox(),
        approve.boundingBox(), deny.boundingBox(), page.locator(".composer").boundingBox(),
        page.locator(".wake-strip").boundingBox(), summary.getByRole("heading", {name: "Durable tasks", exact: true}).boundingBox(),
        summary.getByRole("region", {name: "Can access"}).boundingBox(), summary.getByRole("region", {name: "Output"}).boundingBox(),
      ]);
      if (!titleIcon || !prose || !primary || !secondary || !composer || !wake || !heading || !access || !output) throw new Error("Missing preview layout bounds.");
      expect(Math.abs(prose.x - titleIcon.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(prose.x - primary.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(primary.y - secondary.y)).toBeLessThanOrEqual(1);
      expect(secondary.x - primary.x - primary.width).toBeGreaterThanOrEqual(6);
      expect(Math.abs(prose.x - composer.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(heading.x - wake.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(heading.x - access.x)).toBeLessThanOrEqual(1);
      expect(Math.abs(heading.x - output.x)).toBeLessThanOrEqual(1);
    }
  }
});

test("Linkwarden exposes scheduled work, both access modes, sources and the captured page", async ({page}) => {
  await page.goto(review("linkwarden-restore"));
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  const wake = summary.getByRole("region", {name: "Wakes on"});
  await expect(wake).toContainText("12:30 PM");
  await wake.getByRole("button", {name: "Edit scheduled wake-up"}).click();
  await expect(page.getByRole("dialog").getByLabel("Repeat")).toHaveValue("Every 30 minutes");
  await page.keyboard.press("Escape");
  await expect(summary.getByRole("region", {name: "Output"}).getByRole("link")).toHaveAttribute("href", "./human_web.html");
  await expect(summary.getByRole("region", {name: "Sources"}).getByRole("link")).toHaveText(["Example Domains"]);
  const access = summary.getByRole("region", {name: "Can access"});
  await expect(access.getByText("agentsfleet/linkwarden · Read only", {exact: true})).toBeVisible();
  await access.getByRole("button", {name: "Review write access request"}).click();
  const approval = page.getByRole("region", {name: "GitHub write access", exact: true});
  await approval.getByRole("button", {name: "Approve", exact: true}).click();
  const scope = access.getByText("agentsfleet/linkwarden · Read and write", {exact: true});
  await expect(scope).toBeVisible();
  await expect(scope).toHaveAttribute("title", "agentsfleet/linkwarden · Read and write");
  await page.getByText("Searched and browsed the web", {exact: true}).click();
  await page.locator("#watch-capture > summary").click();
  const capture = page.getByRole("region", {name: "Browser screenshot"});
  await expect(capture.getByRole("img", {name: /Captured browser page/})).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("captured work, drill and reference share one chat and one tool presentation", async ({page}) => {
  await page.goto(review("linkwarden-restore"));
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  await expect(chat.getByText("Linkwarden PR #11 · Captured activity")).toBeVisible();
  await expect(chat.getByText("Restore drill · Sample follow-up")).toBeVisible();
  await expect(chat.getByRole("link", {name: "Open the dev fleet"})).toHaveAttribute("href", /app-dev\.agentsfleet\.net/);
  const flap = chat.locator(".changed-files");
  await expect(flap).toHaveText("1 file changed");
  await expect(flap.locator("button, details, [data-icon*=caret]")).toHaveCount(0);
  const files = page.getByRole("region", {name: "Changes", exact: true});
  await expect(files.locator("li")).toHaveText("CAUSE.md+2");
  await expect(files.locator("button, details, pre, [data-icon*=caret]")).toHaveCount(0);

  const reference = chat.locator("#tool-reference");
  await expect(reference.locator("[data-tool]")).toHaveCount(0);
  await reference.locator(":scope > summary").click();
  const examples = reference.locator('details[id^="tool-case-"]');
  await expect(examples).toHaveCount(catalogToolCases.length);
  expect(await examples.evaluateAll(rows => rows.map(row => row.getAttribute("data-tool")))).toEqual(catalogToolCases.map(tool => tool.name));
  await expect(examples.locator("summary .tool-action > span:first-child")).toHaveText(catalogToolCases.map(tool => tool.label));
  await expect(chat.locator('[data-tool^="memory_"]')).toHaveCount(0);
  await expect(reference.locator(".tool-coverage")).toContainText("memory_recall");
  const drill = chat.locator("#restore-schedule-call");
  const sample = reference.locator("#tool-case-cron_list");
  for (const call of [drill, sample]) {
    await call.locator("xpath=ancestor::details[1]/summary").click();
    await expect(call.locator(".trace-detail > *")).toHaveCount(0);
    await call.locator(":scope > summary").click();
    await expect(call.locator("footer")).toHaveText("1 schedule");
    await expect(call.locator(".tool-input")).toHaveCount(0);
  }
  await expect(sample.locator(":scope > summary")).toHaveText(await drill.locator(":scope > summary").innerText(), {useInnerText: true});
  await page.mouse.move(0, 0);
  for (const theme of ["light", "dark"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    expect(await sample.locator("summary").evaluate(el => getComputedStyle(el).color))
      .toBe(await drill.locator("summary").evaluate(el => getComputedStyle(el).color));
  }
  await chat.getByText("Worked for 3s · 1 tool").click();
  await chat.locator("#live-request-access > summary").click();
  const access = chat.locator("#live-request-access");
  await expect(access.locator(".log-meta")).toHaveText("Duration 264ms");
  await expect(access.locator("footer")).toHaveText("Already approved");
  await expect(page).toHaveURL(review("linkwarden-restore"));
});

test("questions and approvals say who needs to act before expansion", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width: 320, height: 844});
  await page.goto(review("linkwarden-tools"));
  const question = page.locator("#tool-case-ask_user");
  await question.locator("xpath=ancestor::details[1]/summary").click();
  await expect(question.locator("summary .row-state")).toHaveText("Waiting for an answer");
  const access = page.locator("#tool-case-request_access");
  await expect(access.locator("summary .row-state")).toHaveText("Waiting for approval");
  await expect(access.locator("summary .tool-target")).toContainText("agentsfleet/linkwarden");
  await expect(question.locator(".trace-detail > *")).toHaveCount(0);
  if (isMobile) {
    const clipped = await question.locator("summary .tool-target").evaluate(el => el.scrollWidth > el.clientWidth);
    expect(clipped).toBe(false);
  }
  await question.locator(":scope > summary").focus();
  await page.keyboard.press("Enter");
  await question.locator(".tool-input > summary").click();
  await expect(question.locator(".tool-input pre")).toContainText("Leave it for now");
  await expect(question.locator(".tool-input pre")).not.toContainText('"question"');
  const plan = page.locator("#tool-case-update_plan");
  await plan.locator(":scope > summary").click();
  await expect(plan.locator(".tool-plan li")).toHaveCount(3);
  const recorded = plan.locator(".tool-input pre");
  await expect(recorded).toBeHidden();
  await plan.getByText("Recorded input", {exact: true}).click();
  await expect(recorded).toContainText('"status": "in_progress"');
});

test("the model timeout can retry the original text and preserves the draft", async ({page}) => {
  await page.clock.install();
  await page.goto(review("linkwarden-restore"));
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const timeout = chat.getByRole("alert").filter({hasText: "The model timed out."});
  const input = page.locator("#message");
  const request = chat.getByText("Read the failing check on Linkwarden PR #11 and tell me what broke.", {exact: true});
  await input.fill("Keep this draft");
  await expect(request).toHaveCount(1);
  await timeout.getByRole("button", {name: "Try again"}).click();
  await expect(request).toHaveCount(2);
  await expect(timeout.getByRole("button", {name: "Try again"})).toBeDisabled();
  await page.clock.runFor(2_000);
  await expect(chat.getByText(/The title regression reproduces on PR #11/)).toBeVisible();
  await expect(timeout.getByRole("button", {name: "Try again"})).toBeEnabled();
  await expect(input).toHaveValue("Keep this draft");
});

test("the public search conversation keeps the page read and the other search result in Sources", async ({page}) => {
  await page.goto(review("curious-otter"));
  const conversation = page.getByRole("button", {name: "Conversation", exact: true});
  await expect(conversation).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("button", {name: "Web search", exact: true})).toHaveCount(0);
  await expect(page).toHaveURL(/#curious-otter$/);
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  await expect(chat.getByText(/Find IANA’s official documentation/)).toBeVisible();
  const firstPage = "https://www.iana.org/help/example-domains";
  await expect(chat.getByRole("link", {name: "Example Domains", exact: true})).toHaveAttribute("href", firstPage);
  await chat.getByText("Searched the web and read a page", {exact: true}).click();
  const steps = chat.getByRole("list", {name: "Tool activity"}).getByRole("listitem");
  await expect(steps.nth(0).locator("summary")).toContainText("Searched the web IANA example domains documentation");
  await expect(steps.nth(1).locator("summary")).toHaveText(`Read page ${firstPage}`);
  await page.mouse.move(0, 0);
  for (const [theme, caption] of [["light", "rgb(102, 112, 123)"], ["dark", "rgb(133, 139, 149)"]] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(chat.getByText("Searched the web and read a page", {exact: true})).toHaveCSS("color", caption);
    await expect(steps.nth(1).locator("summary")).toHaveCSS("font-weight", "400");
    await expect(steps.nth(1).getByText(firstPage, {exact: true})).toHaveCSS("color", caption);
    await expect(chat.getByRole("link", {name: "Example Domains", exact: true})).not.toHaveCSS("color", caption);
  }
  await steps.nth(1).locator("summary").click();
  await expect(steps.nth(1).getByRole("link", {name: "Example Domains"})).toHaveAttribute("href", firstPage);
  await chat.getByRole("button", {name: "Quote response"}).click();
  await expect(page.getByRole("textbox", {name: "Message curious-otter"})).toHaveValue(/IANA reserves example\.com[\s\S]+iana\.org\/help\/example-domains/);
  await page.reload();
  const links = page.getByRole("region", {name: "Sources", exact: true}).getByRole("link");
  await expect(links).toHaveText(["Example Domains", "IANA-managed Reserved Domains"]);
  await expect(links.nth(0)).toHaveAttribute("href", firstPage);
  await expect(links.nth(1)).toHaveAttribute("href", "https://www.iana.org/domains/reserved");
  await expect(page.getByRole("switch", {name: "Allow all public internet access"})).toBeChecked();
});

test("the browser conversation opens a screenshot and keeps the search links", async ({page}) => {
  await page.goto(review("nosy-magpie"));
  await expect(page.getByRole("button", {name: "Conversation", exact: true})).toHaveAttribute("aria-current", "page");
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  const destination = "IANA-managed Reserved Domains";
  const screenshotRow = chat.locator("#domain-browser-capture");
  await screenshotRow.locator(":scope > summary").click();
  const thumbnail = screenshotRow.getByRole("button", {name: "Open full-size screenshot"});
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  const destinationUrl = "https://www.iana.org/domains/reserved";
  const preview = thumbnail.locator("img");
  await expect(preview).toHaveJSProperty("naturalWidth", 960);
  await chat.getByText("Searched the web IANA example domains", {exact: true}).click();
  const results = chat.getByRole("list", {name: "Search results"});
  await expect(results.getByRole("link", {name: "Example Domains"})).toHaveAttribute("href", "https://www.iana.org/help/example-domains");
  await expect(results.getByRole("link", {name: destination})).toHaveAttribute("href", destinationUrl);
  await thumbnail.click();
  const viewer = page.getByRole("dialog", {name: destination});
  const image = viewer.getByRole("img", {name: "Captured browser page"});
  await expect(image).toBeVisible();
  await expect(image).toHaveAttribute("src", (await preview.getAttribute("src"))!);
  await expect(image).toHaveJSProperty("naturalWidth", 960);
  await page.keyboard.press("Escape");
  await expect(viewer).toBeHidden();
  await expect(thumbnail).toBeFocused();
  await page.reload();
  await expect(screenshotRow.locator(":scope > summary")).toBeVisible();
  await expect(sources.getByRole("link", {name: destination})).toHaveAttribute("href", destinationUrl);
});

test("the reference opens a fleet chat from its first message", async ({page}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("empty"));
  await expect(page.locator(".empty-heading h2")).toHaveText("New fleet");
  await page.locator("#message").fill("Check the latest deploy.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page).toHaveURL(/#fleet-1$/);
  await expect(page.locator("#page-title")).toHaveText("Fleet 1");
  await expect(page.getByRole("region", {name: "Fleet conversation"}).getByText("Check the latest deploy.", {exact: true})).toBeInViewport();
  await expect(page.getByRole("region", {name: "Wakes on"})).toContainText("Messages only");
  await expect(page.getByRole("region", {name: "Can access"})).toContainText("No approved access");
  await expect(page.getByRole("region", {name: "Remembers"})).toContainText("No pinned memories");
  await expect(page.getByRole("switch", {name: "Allow all public internet access"})).not.toBeChecked();
  await expect(page.getByRole("switch", {name: "Packages"})).not.toBeChecked();
});

test("the reference keeps an attached image beside the first message", async ({page}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("empty"));
  await expect(page.locator("#file-input")).toHaveAttribute("accept", "image/png,image/jpeg,image/gif,image/webp");
  const filename = `${"release-check-screenshot-".repeat(8)}picture.png`;
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("button", {name: "Attach an image", exact: true}).click(),
  ]);
  await chooser.setFiles({name: filename, mimeType: "image/png", buffer: Buffer.from(keenHawk.image_png, "base64")});
  const draftLabel = page.locator(".attached-files .overflow-label");
  await expect(draftLabel).toHaveText(filename);
  await expect(draftLabel).toHaveCSS("overflow-x", "auto");
  expect(await draftLabel.evaluate(label => {
    label.scrollLeft = label.scrollWidth;
    return label.scrollLeft;
  })).toBeGreaterThan(0);
  await expect(page.getByRole("button", {name: `Remove ${filename}`})).toBeInViewport();
  await page.locator("#message").fill("Describe the attached picture.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page).toHaveURL(/#fleet-1$/);
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  await expect(chat.getByText(filename, {exact: true})).toBeVisible();
  await expect(chat.getByText("Describe the attached picture.", {exact: true})).toBeVisible();
  await expect(page.getByRole("button", {name: "Attach an image or preview file"})).toBeVisible();
});

test("the reference keeps a refused first message and its model for Resend", async ({page}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  const url = new URL(review("empty"));
  url.searchParams.set("refuse-first", "");
  await page.goto(url.href);
  const model = page.getByRole("combobox", {name: "Fleet model"});
  await expect(model).toHaveValue("");
  await model.selectOption("GPT-4.1");
  await expect(model).toHaveCSS("align-items", "center");
  const message = "Check the pending pull requests.";
  await page.locator("#message").fill(message);
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page.getByRole("alert")).toContainText("Couldn’t start your fleet");
  await expect(page.locator("#message")).toHaveValue(message);
  await page.getByRole("button", {name: "Resend", exact: true}).click();
  await expect(page.getByRole("region", {name: "Fleet conversation"}).getByText(message, {exact: true})).toBeVisible();
  await expect(model).toHaveValue("GPT-4.1");
});

test("clicking the title edits it in place and blur saves it", async ({page}) => {
  await page.goto(review("conversation"));
  const title = page.locator("#page-title");
  const input = page.getByRole("textbox", {name: "Chat name"});
  const titleBox = await title.boundingBox();
  await title.click();
  await expect(input).toBeFocused();
  await expect(input).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await expect(input).toHaveCSS("border-top-width", "0px");
  const editBox = await input.boundingBox();
  expect(editBox!.width).toBeLessThan(titleBox!.width + 8);
  expect(editBox!.height).toBeCloseTo(titleBox!.height, 0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await input.fill("Release checklist");
  await page.locator(".user-bubble").first().click();
  await expect(title).toHaveText("Release checklist");
  await expect(input).toBeHidden();
  await expect(title).toHaveAttribute("data-name-saved", "");

  await title.press("Enter");
  await input.fill("Discard this name");
  await input.press("Escape");
  await expect(title).toHaveText("Release checklist");
  await expect(title).toBeFocused();
});

test("model creation keeps the provider and model usable while saved keys load", async ({page}) => {
  await page.goto(review("model-loading"));
  const dialog = page.getByRole("dialog", {name: "Create model"});
  await expect(dialog.getByText("Checking saved keys…")).toBeVisible();
  await expect(dialog.getByRole("combobox", {name: "Provider"})).toBeEnabled();
  await expect(dialog.getByRole("combobox", {name: "Model", exact: true})).toBeEnabled();
  await expect(dialog.getByRole("button", {name: "Create model"})).toBeDisabled();
  await dialog.getByRole("radio", {name: "Add new key"}).check();
  await expect(dialog.getByText("Checking saved keys…")).toBeHidden();
  await expect(dialog.locator("#model-api-key")).toBeEditable();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", {name: "Add another model"})).toHaveCount(0);
});

test("Create model opens catalogue details within the model form", async ({page}) => {
  await page.goto(review("models"));
  await page.getByRole("button", {name: "Create model", exact: true}).click();
  const dialog = page.getByRole("dialog", {name: "Create model"});
  await dialog.getByRole("combobox", {name: "Provider"}).selectOption("anthropic");
  await dialog.getByRole("combobox", {name: "Model", exact: true}).selectOption("Fable 5.1");
  await dialog.getByRole("button", {name: "Model details"}).click();
  await expect(dialog.getByText("Price schedule (1)", {exact: true})).toBeVisible();
});

test("the conversation has one retry action and reports when the check succeeds", async ({page}) => {
  const time = new Date("2026-11-23T00:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.goto(review("failure"));
  await expect(page.locator(".error-card")).toHaveCount(0);
  await page.getByRole("button", {name: "Reconnect & retry"}).click();
  await expect(page.getByRole("button", {name: "Retrying…"})).toBeDisabled();
  await page.clock.fastForward(700);
  await expect(page.getByText("Reconnected. Release v2.8.1 is healthy.", {exact: true}).first()).toBeVisible();
  await expect(page.getByRole("button", {name: "Reconnect & retry"})).toHaveCount(0);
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
  await expect(reply.getByRole("status", {name: "Working"})).toBeVisible();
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
    if (waiting) await expect(reply.getByRole("status", {name: "Working"})).toBeVisible();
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

test("Sign-off opens the approved Signal tiles loader and keeps the comparison views available", async ({page}) => {
  await page.goto(review("review"));
  for (const approval of ["Conversation approved", "App loading spinner approved", "CLI progress spinner and Orbit approved"]) {
    await expect(page.getByText(approval, {exact: true})).toBeVisible();
  }
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.getByRole("link", {name: "Signal tiles"}).click();
  const loader = page.getByRole("status", {name: "Loading page"});
  const tiles = loader.locator(".app-loading-tile");
  await expect(tiles).toHaveCount(15);
  await expect(tiles.first()).toHaveCSS("animation-name", "app-loading-scan");
  await expect(tiles.last()).toHaveCSS("animation-delay", "0.57s");
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(tiles.first()).toHaveCSS("animation-name", "none");
  await expect(loader.getByText("Loading…")).toBeVisible();
  const picker = page.getByLabel("App loading preview");
  await picker.selectOption("app-loading-braille");
  const braille = loader.locator(".app-loading-braille");
  await expect(braille).toBeVisible();
  const brailleAnimation = () => braille.evaluate(node => getComputedStyle(node, "::before").animationName);
  await expect.poll(brailleAnimation).toBe("none");
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect.poll(brailleAnimation).toBe("terminal-dots");
  await picker.selectOption("app-loading-full");
  await expect(tiles).toHaveCount(15);
  await picker.selectOption("app-loading-brand");
  await expect(loader.locator(".app-loading-stroke")).toHaveCount(8);
});

test("the CLI tabs show sign-in progress and a delayed runner request", async ({page}) => {
  const time = new Date("2026-11-23T00:00:00Z");
  await page.clock.install({time});
  await page.clock.pauseAt(new Date(time.valueOf() + 1_000));
  await page.goto(review("cli-sign-in"));
  await page.getByRole("button", {name: "Authorize", exact: true}).click();
  await expect(page.locator("[data-action=authorize-cli]")).toBeDisabled();
  await expect(page.getByRole("status").filter({hasText: "Authorizing"})).toBeVisible();
  await page.clock.fastForward(900);
  await expect(page.getByRole("heading", {name: "Authorization granted"})).toBeVisible();
  await page.goto(review("terminal"));
  await expect(page.getByRole("button", {name: /^Replay/})).toHaveCount(1);
  const replay = page.getByRole("button", {name: "Replay slow request", exact: true});
  const results = page.locator("#runner-list-output");
  const records = results.locator(":is(.terminal-runners, .terminal-compact-runners):visible");
  await expect(records).toHaveCount(1);
  await expect(records.getByText("example-runner-west", {exact: true})).toBeVisible();
  expect(await records.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  const color = (state: string) => results.locator(`.${state}:visible`).first().evaluate(node => getComputedStyle(node).color);
  expect(new Set(await Promise.all(["attention", "online", "offline"].map(color))).size).toBe(3);
  const inspect = results.locator(".terminal-inspect");
  await expect(inspect.getByText("Inspect the offline runner")).toBeVisible();
  await expect(inspect).toContainText("agentsfleet platform runners show");
  const signoff = page.getByRole("region", {name: "CLI changes for sign-off"});
  await expect(signoff.getByText("The command arguments are still up for review.", {exact: false})).toBeVisible();
  await expect(signoff.getByRole("row", {name: /^Progress/})).toContainText("Approved");
  await expect(signoff.getByRole("row", {name: /^Theme/})).toContainText("Approved");
  await expect(signoff.getByText("fleet logs <fleet_id>")).toBeVisible();

  await page.emulateMedia({reducedMotion: "no-preference"});
  await replay.click();
  await expect(replay).toBeDisabled();
  await page.clock.fastForward(400);
  const progress = page.getByRole("status").filter({hasText: "Fetching runners"});
  await expect(progress).toBeVisible();
  const mark = progress.locator(".terminal-braille");
  await expect(mark).toBeVisible();
  const frames = await mark.evaluate(node => {
    const animation = node.getAnimations({subtree: true})[0];
    if (!animation) throw new Error("Expected the terminal spinner animation");
    animation.pause();
    const label = node.nextElementSibling!;
    return Array.from({length: 8}, (_, index) => {
      animation.currentTime = 110 * index + 1;
      return {glyph: getComputedStyle(node, "::before").content, left: label.getBoundingClientRect().left};
    });
  });
  expect(frames.map(frame => JSON.parse(frame.glyph)).join("")).toBe("⠃⠉⠘⠰⢠⣀⡄⠆");
  expect(new Set(frames.map(frame => frame.left)).size).toBe(1);
  await expect(results).toBeHidden();
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(mark).toBeHidden();
  await expect(progress).toBeVisible();
  await page.clock.fastForward(2_160);
  await expect(progress).toBeHidden();
  await expect(replay).toBeEnabled();
  await expect(results).toBeVisible();

  await page.getByLabel("Command", {exact: true}).selectOption("steer");
  await expect(page.locator("#terminal-command-text")).toContainText("fleet steer @linkwarden-restore");
  await expect(page.locator("#terminal-command-text")).not.toContainText("task_input");
  await replay.click();
  await page.clock.fastForward(400);
  await expect(results).toContainText("Plan · 1/3 complete");
  await expect(results).not.toContainText("Plan · 2/3 complete");
  await expect(results.locator(".terminal-running")).not.toHaveCount(0);
  await page.clock.fastForward(2_160);
  await expect(results).toContainText("Plan · 2/3 complete");
  await expect(results).toContainText("Subagent 1 · Done");
  const text = await results.locator("pre").textContent();
  expect(text).toContain("The 128 restored entries match the saved digests.\n  The untracked digest file was restored.");
  expect(text).not.toContain('"agent_id"');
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
