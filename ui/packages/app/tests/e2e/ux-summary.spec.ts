import {expect, test} from "@playwright/test";

const review = (view: string) => new URL(`../../../../../docs/ux.html#${view}`, import.meta.url).href;

test("Release watch aligns the webhook with its source rows", async ({page}) => {
  await page.goto(review("conversation"));
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  const source = summary.getByRole("region", {name: "Sources"}).locator("summary .summary-action-label");
  const webhook = summary.getByRole("region", {name: "Wakes on"}).locator(".summary-resource");
  const row = webhook.locator("summary");
  const label = row.locator(".summary-action-label");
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

test("long summary labels stay still at rest and support reduced-motion and touch reading", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 768, height: 900});
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("conversation"));
  const memories = page.getByRole("region", {name: "Remembers"});
  const row = memories.locator("summary");
  const viewport = row.locator(".summary-action-label");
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
    await expect.poll(() => label.evaluate(el => Math.round(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right))).toBe(0);
    expect((await remove.boundingBox())!.x).toBe(original!.x);
  }
});

test("a handoff keeps its receipt details in the row and a failed connection keeps its status visible", async ({page}) => {
  for (const view of ["chief", "bob"]) {
    await page.goto(review(view));
    const outcome = page.getByRole("region", {name: "Outcome"});
    await expect(outcome.locator("summary")).toHaveText("Receipt confirmed");
    const note = outcome.getByText("Bob acknowledged the morning handoff.");
    await expect(note).toBeHidden();
    await outcome.locator("summary").click();
    await expect(note).toBeVisible();
    await expect(page.getByRole("region", {name: "Related conversation"}).getByRole("button")).toHaveText(view === "chief" ? "Bob" : "Chief of Staff");
  }
  await page.goto(review("failure"));
  const attention = page.getByRole("region", {name: "Needs attention"});
  await expect(attention.locator("summary")).toHaveText("Deploy connection expired");
  const recovery = attention.getByText("Reconnect in the conversation to continue.");
  await expect(recovery).toBeHidden();
  await attention.locator("summary").click();
  await expect(recovery).toBeVisible();
});

test("the reference shows requested scope and lets the user revoke approved access", async ({page}) => {
  await page.goto(review("conversation"));
  const request = page.getByRole("region", {name: "Needs your approval"});
  await expect(request.getByText("Pending", {exact: true})).toBeVisible();
  await expect(request.getByRole("button", {name: "Approve", exact: true})).toBeHidden();
  await request.locator("summary").click();
  await expect(request.getByText("agentsfleet/platform-images", {exact: true})).toBeVisible();
  await expect(request.getByText("Read and write", {exact: true})).toBeVisible();
  await expect(request.getByRole("button", {name: "Deny"})).toBeVisible();
  await request.getByRole("button", {name: "Approve", exact: true}).click();
  const access = page.getByRole("region", {name: "Can access"});
  await access.locator("summary").click();
  await expect(access.getByText("agentsfleet/platform-images · Read and write")).toBeVisible();
  await access.getByRole("button", {name: "Revoke access: GitHub"}).click();
  await page.getByRole("dialog", {name: "Revoke this access?"}).getByRole("button", {name: "Revoke access"}).click();
  await expect(access).toContainText("No approved access");
});

test("the reference reloads task details and keeps completion editing in the fleet summary", async ({page}) => {
  const url = new URL(review("conversation"));
  url.searchParams.set("task-details", "unavailable");
  await page.goto(url.href);
  const tasks = page.getByRole("region", {name: "Tasks"});
  const row = tasks.locator("summary");
  await expect(row).toContainText("Blocked");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeHidden();
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeVisible();
  const edit = tasks.getByRole("button", {name: "Edit statements"});
  await expect(edit).toBeHidden();
  await tasks.getByRole("button", {name: "Reload details"}).click();
  await expect(edit).toBeFocused();
  await edit.click();
  const form = page.getByRole("form", {name: "Edit completion statements"});
  await expect(form.getByRole("textbox", {name: "Statement 1"})).toBeFocused();
  await form.getByRole("textbox").fill("The image builds on Linux.");
  await form.getByRole("button", {name: "Save statements"}).click();
  await expect(form).toBeHidden();
  await expect(edit).toBeFocused();
  await expect(page.getByText("The image builds on Linux.", {exact: true})).toBeVisible();
});

test("Merge watch shows one task row and opens its goal, checks and controls together", async ({page}) => {
  await page.goto(review("scheduled"));
  const tasks = page.getByRole("region", {name: "Tasks"});
  await expect(tasks.getByText("Watch PR #58", {exact: true})).toBeVisible();
  await expect(tasks.getByText("Waiting", {exact: true})).toBeVisible();
  const row = tasks.locator("summary");
  const goal = tasks.getByText("After the merge, check the image build and report in Slack.", {exact: true});
  const checks = tasks.getByRole("heading", {name: "Completion checks"});
  await expect(row).toHaveAccessibleName("Watch PR #58 Waiting");
  const titleY = (await tasks.locator("#task-title").boundingBox())!;
  const stateY = (await tasks.locator("#task-status").boundingBox())!;
  expect(Math.abs(titleY.y + titleY.height / 2 - stateY.y - stateY.height / 2)).toBeLessThanOrEqual(1);
  await expect(goal).toBeHidden();
  await expect(checks).toBeHidden();
  await row.click();
  await expect(goal).toBeVisible();
  await expect(checks).toBeVisible();
  await expect(tasks.getByText("2 of 12", {exact: true})).toBeVisible();
  await expect(tasks.getByText("None saved", {exact: true})).toBeVisible();
  await page.getByRole("button", {name: "Pause scheduled wake-up"}).click();
  await expect(page.getByRole("button", {name: "Resume scheduled wake-up"})).toBeVisible();
  await expect(tasks.getByText("Waiting", {exact: true})).toBeVisible();
  await expect(goal).toBeVisible();
  const controls = tasks.getByRole("group", {name: "Work controls"});
  await controls.getByRole("button", {name: "Pause", exact: true}).click();
  await expect(tasks.locator("#task-status")).toHaveText("Paused");
  await expect(controls.getByRole("button", {name: "Resume"})).toBeFocused();
  await controls.getByRole("button", {name: "Resume"}).press("Enter");
  await expect(tasks.locator("#task-status")).toHaveText("Queued");
  await expect(goal).toBeVisible();
  await expect(page.getByRole("button", {name: "Resume scheduled wake-up"})).toBeVisible();
  await controls.getByRole("button", {name: "Cancel work"}).click();
  await expect(tasks.locator("#task-status")).toHaveText("Canceled");
  await expect(controls).toHaveCount(0);
  await expect(tasks.getByRole("button", {name: "Edit statements"})).toHaveCount(0);
  await expect(tasks.locator(".summary-task > summary")).toBeFocused();
});
