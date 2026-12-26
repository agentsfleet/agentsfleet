import {expect, test} from "@playwright/test";

const review = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

test("Release watch aligns the webhook with its source rows", async ({page}) => {
  await page.goto(review("conversation"));
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  await page.getByText("Environment", {exact: true}).click();
  await expect(summary.getByRole("heading", {level: 2})).toHaveText([
    /^Needs a response\s*1$/u, "Current work", "Results", "Sources", "Wakes on", "Can access", "Remembers", "Network",
  ]);
  const source = summary.getByRole("region", {name: "Sources"}).locator(".repo-row .overflow-label").first();
  const webhook = summary.getByRole("region", {name: "Wakes on"}).locator(".summary-resource");
  const row = webhook.locator("summary");
  const label = row.locator(".overflow-label");
  const url = webhook.getByText("https://example.test/webhooks/runner-alerts", {exact: true});
  const remove = webhook.getByRole("button", {name: "Delete trigger: Webhook for runner alerts"});
  await expect(label).toHaveText("Webhook for runner alerts");
  await expect(webhook.locator(":scope > i svg")).toBeVisible();
  await expect(url).toBeHidden();
  await expect(remove).toBeVisible();
  expect((await label.boundingBox())!.x).toBe((await source.boundingBox())!.x);
  await row.click();
  await expect(url).toBeVisible();
  await expect(remove).toBeVisible();
  expect((await url.boundingBox())!.x).toBe((await label.boundingBox())!.x);
});

test("Release watch keeps its task title on one line on hover and expansion", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 1180, height: 800});
  await page.goto(review("conversation"));
  const title = "Verify the runner image and publish its build and scan results";
  const row = page.getByRole("region", {name: "Durable tasks"}).locator(".summary-task > summary");
  const label = row.locator("#task-title > span");
  await expect(row).toHaveAccessibleName(title + " Blocked");
  await page.mouse.move(0, 0);
  await page.emulateMedia({reducedMotion: "no-preference"});
  await expect(label).toHaveCSS("text-overflow", "ellipsis");
  await expect.poll(() => label.evaluate(el => el.scrollWidth - el.clientWidth)).toBeGreaterThan(0);
  if (!isMobile) {
    await row.hover();
    await expect.poll(() => label.evaluate(el => new DOMMatrixReadOnly(getComputedStyle(el).transform).m41)).toBeLessThan(0);
  }
  await row.click();
  await expect(label).toHaveCSS("white-space", "nowrap");
});

test("long summary labels stay still at rest and support reduced-motion and touch reading", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 768, height: 900});
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("conversation"));
  await page.getByText("Environment", {exact: true}).click();
  const memories = page.getByRole("region", {name: "Remembers"});
  const row = memories.locator("summary");
  const viewport = row.locator(".overflow-label");
  const label = viewport.locator("span");
  await expect(label).toHaveCSS("white-space", "nowrap");
  await expect(label).toHaveCSS("transform", "none");
  await expect.poll(() => viewport.evaluate(el => el.scrollWidth - el.clientWidth)).toBeGreaterThan(0);
  await row.focus();
  await row.press("ArrowRight");
  await expect.poll(() => viewport.evaluate(el => el.scrollLeft)).toBeGreaterThan(0);
  await row.press("ArrowLeft");
  await expect.poll(() => viewport.evaluate(el => el.scrollLeft)).toBe(0);
  if (isMobile) {
    await expect(viewport).toHaveCSS("overflow-x", "auto");
    await row.tap();
    await expect(label).toHaveCSS("white-space", "normal");
    await expect(label).toHaveText("Link the scan results in each release update.");
  } else {
    await row.blur();
    await page.emulateMedia({reducedMotion: "no-preference"});
    const remove = memories.getByRole("button", {name: "Remove pinned memory: memory"});
    const original = await remove.boundingBox();
    await page.mouse.move(0, 0);
    await expect(label).toHaveCSS("transform", "none");
    await row.hover();
    await expect.poll(() => label.evaluate(el => Math.round(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right)), {timeout: 8000}).toBe(0);
    expect((await remove.boundingBox())!.x).toBe(original!.x);
  }
});

test("handoff receipts stay in their conversations and failed connections keep their status visible", async ({page}) => {
  for (const [view, reply] of [["chief", "Bob confirmed receipt of the morning handoff."], ["bob", "I sent the receipt to @chief-of-staff."]] as const) {
    await page.goto(review(view));
    const card = page.getByRole("complementary", {name: "Fleet summary"});
    await page.getByText("Environment", {exact: true}).click();
    await expect(card.getByRole("heading", {level: 2})).toHaveText(["Sources", "Wakes on", "Can access", "Remembers", "Network"]);
    await card.getByRole("region", {name: "Sources"}).locator("summary").first().click();
    await expect(card.getByRole("region", {name: "Sources"}).getByRole("link").first()).toBeVisible();
    await expect(page.getByRole("region", {name: "Fleet conversation"}).getByText(reply, {exact: true})).toBeVisible();
  }
  await page.goto(review("failure"));
  const attention = page.getByRole("region", {name: "Needs attention"});
  await expect(attention.locator("summary")).toHaveText("Deploy connection expired");
  const recovery = attention.getByText("Reconnect in the conversation to continue.");
  await expect(recovery).toBeHidden();
  await attention.locator("summary").click();
  await expect(recovery).toBeVisible();
});

test("the reference shows access restore details and lets the user restrict access", async ({page}) => {
  await page.goto(review("conversation"));
  const request = page.getByRole("region", {name: "Needs a response"});
  const approval = page.getByRole("region", {name: "Restore GitHub access", exact: true});
  await expect(request.getByText("Pending", {exact: true})).toBeVisible();
  await expect(request.getByRole("button")).toHaveCount(0);
  await request.getByRole("link", {name: "Review in chat"}).click();
  await expect(approval).toBeFocused();
  await expect(approval.getByText("Restore GitHub access?", {exact: false})).toBeVisible();
  await expect(approval.getByRole("button", {name: "Deny"})).toBeVisible();
  await approval.getByRole("button", {name: "Approve", exact: true}).click();
  const outcome = page.getByRole("region", {name: "Approval decision"});
  await expect(outcome.getByText("Request approved.", {exact: true})).toBeVisible();
  await expect(page.getByRole("region", {name: "Output"}).getByRole("link", {name: "Pull request #58 · Changes published"}))
    .toHaveAttribute("href", "https://github.com/agentsfleet/platform-images/pull/58");
  await expect(page.getByRole("region", {name: "Durable tasks"}).locator(".summary-task > summary")).toContainText("Done");
  await outcome.getByRole("button", {name: "Check remaining requests"}).click();
  await expect(outcome).toHaveCount(0);
  await page.getByText("Environment", {exact: true}).click();
  const access = page.getByRole("region", {name: "Can access"});
  await access.locator("summary").filter({hasText: "GitHub"}).click();
  await expect(access.getByText("Organization app · Connected in Apps & tools")).toBeVisible();
  await access.getByRole("button", {name: "Restrict access: GitHub"}).click();
  await expect(access).toContainText("Restricted");
  await access.getByRole("button", {name: "Allow access: GitHub"}).click();
  await expect(access.getByRole("button", {name: "Restrict access: GitHub"})).toBeVisible();
});

for (const [action, state] of [["Deny", "Blocked"], ["Approve", "Canceled"]] as const) {
  test(`Release watch keeps output empty for a ${state.toLowerCase()} task after ${action}`, async ({page}) => {
    await page.goto(review("conversation"));
    const tasks = page.getByRole("region", {name: "Durable tasks"});
    if (state === "Canceled") {
      await tasks.locator(".summary-task > summary").click();
      await tasks.getByRole("button", {name: "Cancel", exact: true}).click();
    }
    const request = page.getByRole("region", {name: "Needs a response"});
    await request.getByRole("link", {name: "Review in chat"}).click();
    await page.getByRole("region", {name: "Restore GitHub access", exact: true}).getByRole("button", {name: action, exact: true}).click();
    await expect(tasks.locator("#task-status")).toHaveText(state);
    await expect(page.getByRole("region", {name: "Approval decision"})).toBeVisible();
    await expect(page.getByRole("region", {name: "Output"})).toHaveCount(0);
  });
}

test("the reference edits completion checks in place with the fleet title shortcuts", async ({page}) => {
  const url = new URL(review("conversation"));
  url.searchParams.set("task-details", "unavailable");
  url.searchParams.set("task-save", "refused");
  await page.goto(url.href);
  const tasks = page.getByRole("region", {name: "Durable tasks"});
  const row = tasks.locator(".summary-task > summary");
  await expect(row).toContainText("Blocked");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeHidden();
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeVisible();
  const edit = tasks.locator("button#completion-value");
  await expect(edit).toBeHidden();
  await tasks.getByRole("button", {name: "Reload details"}).click();
  const disclosure = tasks.getByText("Goal and checks", {exact: true});
  await expect(disclosure).toBeFocused();
  await expect(edit).toBeHidden();
  await disclosure.press("Enter");
  await edit.click();
  const field = tasks.getByRole("textbox", {name: "Completion check"});
  await expect(field).toBeFocused();
  await expect(tasks.getByRole("button", {name: /Save checks|Discard edits/})).toHaveCount(0);
  await field.fill("The image builds on Linux.");
  await field.press("Enter");
  await expect(tasks.getByRole("alert")).toHaveText("Couldn’t save. Your edits are still here.");
  await expect(field).toHaveValue("The image builds on Linux.");
  await field.press("Enter");
  await expect(field).toBeHidden();
  await expect(edit).toBeFocused();
  await expect(tasks.getByRole("status")).toHaveText("Checks saved.");
  await expect(edit).toHaveText("The image builds on Linux.");
  await edit.press("F2");
  await field.fill("Draft only");
  await field.press("Escape");
  await expect(edit).toBeFocused();
  await expect(edit).toHaveText("The image builds on Linux.");
  await edit.click();
  await field.press("Shift+Enter");
  await field.press("End");
  await field.pressSequentially("And passes scans.");
  await expect(field).toHaveValue("The image builds on Linux.\nAnd passes scans.");
  await disclosure.focus();
  await expect(disclosure).toBeFocused();
  await expect(edit).toHaveText("The image builds on Linux. And passes scans.");
});

test("Merge watch shows compact controls and discloses its goal and full checks on demand", async ({page}) => {
  await page.goto(review("scheduled"));
  const card = page.getByRole("complementary", {name: "Fleet summary"});
  await page.getByText("Environment", {exact: true}).click();
  await expect(card.getByRole("heading", {level: 2})).toHaveText(["Current work", "Sources", "Wakes on", "Can access", "Remembers", "Network"]);
  const sources = card.getByRole("region", {name: "Sources"});
  await sources.locator("summary").filter({hasText: "agentsfleet/platform-images"}).click();
  const repository = sources.getByRole("link", {name: /agentsfleet\/platform-images/});
  await expect(repository).toHaveAttribute("href", "https://github.com/agentsfleet/platform-images");
  await expect(sources.getByText("Write access", {exact: true})).toBeVisible();
  const tasks = page.getByRole("region", {name: "Durable tasks"});
  await expect(tasks.getByText("Watch PR #58", {exact: true})).toBeVisible();
  await expect(tasks.getByText("Waiting", {exact: true})).toBeVisible();
  const row = tasks.locator(".summary-task > summary");
  const goal = tasks.getByText("After the merge, check the image build and report in Slack.", {exact: true});
  const checks = tasks.getByRole("heading", {name: "Completion checks"});
  await expect(row).toHaveAccessibleName("Watch PR #58 Waiting");
  const titleY = (await tasks.locator("#task-title").boundingBox())!;
  const stateY = (await tasks.locator("#task-status").boundingBox())!;
  expect(Math.abs(titleY.y + titleY.height / 2 - stateY.y - stateY.height / 2)).toBeLessThanOrEqual(1);
  await expect(goal).toBeHidden();
  await expect(checks).toBeHidden();
  await row.click();
  await expect(goal).toBeHidden();
  await expect(tasks.getByText("2/12", {exact: true})).toBeVisible();
  await expect(tasks.getByText("None saved", {exact: true})).toBeVisible();
  const controls = tasks.getByRole("group", {name: "Work controls"});
  await expect(controls).toBeVisible();
  await tasks.getByText("Goal and checks", {exact: true}).click();
  await expect(goal).toBeVisible();
  await expect(checks).toBeVisible();
  await expect(tasks.getByText("The channel contains the post-merge build result.")).toBeVisible();
  await page.getByRole("button", {name: "Pause scheduled wake-up"}).click();
  await expect(page.getByRole("button", {name: "Resume scheduled wake-up"})).toBeVisible();
  await expect(tasks.getByText("Waiting", {exact: true})).toBeVisible();
  await expect(goal).toBeVisible();
  await controls.getByRole("button", {name: "Pause", exact: true}).click();
  await expect(tasks.locator("#task-status")).toHaveText("Paused");
  await expect(controls.getByRole("button", {name: "Resume"})).toBeFocused();
  await controls.getByRole("button", {name: "Resume"}).press("Enter");
  await expect(tasks.locator("#task-status")).toHaveText("Queued");
  await expect(goal).toBeVisible();
  await expect(page.getByRole("button", {name: "Resume scheduled wake-up"})).toBeVisible();
  await controls.getByRole("button", {name: "Cancel"}).click();
  await expect(tasks.locator("#task-status")).toHaveText("Canceled");
  await expect(controls).toHaveCount(0);
  await expect(tasks.locator("button#completion-value")).toHaveCount(0);
  await expect(tasks.locator(".summary-task > summary")).toBeFocused();
});
