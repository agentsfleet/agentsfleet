import {expect, test} from "@playwright/test";

const review = (view: string) => new URL(`../../../../../docs/ux.html#${view}`, import.meta.url).href;

test("Release watch aligns the webhook with its source rows", async ({page}) => {
  await page.goto(review("conversation"));
  const summary = page.getByRole("complementary", {name: "Fleet summary"});
  await expect(summary.getByRole("heading", {level: 3})).toHaveText([
    /^Needs your approval\s*1$/u, "Background Tasks", "Changes", "Sources", "Wakes on", "Can access", "Remembers", "Network",
  ]);
  const source = summary.getByRole("region", {name: "Sources"}).locator("summary .overflow-label");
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

test("Release watch reveals its long task title under the pointer and restores it on leave", async ({page, isMobile}) => {
  test.skip(isMobile, "This interaction needs a hover-capable pointer");
  await page.setViewportSize({width: 1180, height: 800});
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(review("chief"));
  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const fleets = nav.getByRole("button", {name: "Your Fleets"});
  if (await fleets.getAttribute("aria-expanded") !== "true") await fleets.click();
  await nav.getByRole("button", {name: "Release watch", exact: true}).click();
  const title = "Verify the runner image and publish its build and scan results";
  const row = page.getByRole("region", {name: "Background Tasks"}).locator("summary");
  const viewport = row.locator(".overflow-label");
  const text = viewport.locator("span");
  await expect(row).toHaveAccessibleName(title + " Blocked");
  const offset = () => text.evaluate(el => Math.round(el.getBoundingClientRect().left - el.parentElement!.getBoundingClientRect().left));
  const spill = await viewport.evaluate(el => el.scrollWidth - el.clientWidth);
  expect(spill).toBeGreaterThan(50);
  const anchors = () => row.locator("#task-status, :scope > i:last-child").evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect().left));
  const fixed = await anchors();
  await expect.poll(offset).toBe(0);
  await row.hover();
  await expect.poll(offset).toBeCloseTo(-spill, 0);
  expect(await anchors()).toEqual(fixed);
  await page.mouse.move(0, 0);
  await expect.poll(offset).toBe(0);
  expect(await anchors()).toEqual(fixed);
});

test("long summary labels stay still at rest and support reduced-motion and touch reading", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 768, height: 900});
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("conversation"));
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
    await expect.poll(() => label.evaluate(el => Math.round(el.getBoundingClientRect().right - el.parentElement!.getBoundingClientRect().right))).toBe(0);
    expect((await remove.boundingBox())!.x).toBe(original!.x);
  }
});

test("handoff receipts stay in their conversations and failed connections keep their status visible", async ({page}) => {
  for (const [view, reply] of [["chief", "Bob confirmed receipt of the morning handoff."], ["bob", "I sent the receipt to @chief-of-staff."]] as const) {
    await page.goto(review(view));
    const card = page.getByRole("complementary", {name: "Fleet summary"});
    await expect(card.getByRole("heading", {level: 3})).toHaveText(["Sources", "Wakes on", "Can access", "Remembers", "Network"]);
    await expect(card.getByText("No sources configured.")).toBeVisible();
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
  const outcome = page.getByRole("region", {name: "Approval decision"});
  await expect(outcome.locator("summary")).toHaveText(/Approved$/);
  await expect(outcome.getByText("Request approved.", {exact: true})).toBeVisible();
  await expect(page.getByRole("region", {name: "Output"}).getByRole("link", {name: "Pull request #58 · Changes published"}))
    .toHaveAttribute("href", "https://github.com/agentsfleet/platform-images/pull/58");
  await expect(page.getByRole("region", {name: "Background Tasks"}).locator("summary")).toContainText("Done");
  await outcome.getByRole("button", {name: "Check remaining requests"}).click();
  await expect(outcome).toHaveCount(0);
  const access = page.getByRole("region", {name: "Can access"});
  await access.locator("summary").click();
  await expect(access.getByText("agentsfleet/platform-images · Read and write")).toBeVisible();
  await access.getByRole("button", {name: "Revoke access: GitHub"}).click();
  await page.getByRole("dialog", {name: "Revoke this access?"}).getByRole("button", {name: "Revoke access"}).click();
  await expect(access).toContainText("No approved access");
});

for (const [action, state] of [["Deny", "Blocked"], ["Approve", "Canceled"]] as const) {
  test(`Release watch keeps output empty for a ${state.toLowerCase()} task after ${action}`, async ({page}) => {
    await page.goto(review("conversation"));
    const tasks = page.getByRole("region", {name: "Background Tasks"});
    if (state === "Canceled") {
      await tasks.locator("summary").click();
      await tasks.getByRole("button", {name: "Cancel", exact: true}).click();
    }
    const request = page.getByRole("region", {name: "Needs your approval"});
    await request.locator("summary").click();
    await request.getByRole("button", {name: action, exact: true}).click();
    await expect(tasks.locator("#task-status")).toHaveText(state);
    await expect(page.getByRole("region", {name: "Approval decision"})).toBeVisible();
    await expect(page.getByRole("region", {name: "Output"})).toHaveCount(0);
  });
}

test("the reference reloads task details and keeps completion editing in the fleet summary", async ({page}) => {
  const url = new URL(review("conversation"));
  url.searchParams.set("task-details", "unavailable");
  await page.goto(url.href);
  const tasks = page.getByRole("region", {name: "Background Tasks"});
  const row = tasks.locator("summary");
  await expect(row).toContainText("Blocked");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeHidden();
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(tasks.getByText("Approve GitHub access to open the pull request.")).toBeVisible();
  const edit = tasks.getByRole("button", {name: "Edit completion checks"});
  await expect(edit).toBeHidden();
  await tasks.getByRole("button", {name: "Reload details"}).click();
  await expect(edit).toBeFocused();
  await edit.click();
  const form = page.getByRole("form", {name: "Edit completion checks"});
  await expect(form.getByRole("textbox", {name: "Check 1"})).toBeFocused();
  await expect(form.getByText("The fleet marks this task complete when every check passes.")).toBeVisible();
  await expect(form.getByRole("button", {name: "Discard edits"})).toBeVisible();
  await form.getByRole("textbox").fill("The image builds on Linux.");
  await form.getByRole("button", {name: "Save checks"}).click();
  await expect(form).toBeHidden();
  await expect(edit).toBeFocused();
  await expect(page.getByText("The image builds on Linux.", {exact: true})).toBeVisible();
});

test("Merge watch shows one task row and opens its goal, checks and controls together", async ({page}) => {
  await page.goto(review("scheduled"));
  const card = page.getByRole("complementary", {name: "Fleet summary"});
  await expect(card.getByRole("heading", {level: 3})).toHaveText(["Background Tasks", "Sources", "Wakes on", "Can access", "Remembers", "Network"]);
  const sources = card.getByRole("region", {name: "Sources"});
  await sources.locator("summary").click();
  const repository = sources.getByRole("link", {name: "Open agentsfleet/platform-images on GitHub"});
  await expect(repository).toHaveText("Open on GitHub");
  await expect(repository).toHaveAttribute("href", "https://github.com/agentsfleet/platform-images");
  await expect(sources.getByText("Set up to update existing pull requests.")).toBeVisible();
  await sources.locator("summary").click();
  const tasks = page.getByRole("region", {name: "Background Tasks"});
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
  await controls.getByRole("button", {name: "Cancel"}).click();
  await expect(tasks.locator("#task-status")).toHaveText("Canceled");
  await expect(controls).toHaveCount(0);
  await expect(tasks.getByRole("button", {name: "Edit completion checks"})).toHaveCount(0);
  await expect(tasks.locator(".summary-task > summary")).toBeFocused();
});
