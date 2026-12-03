import { expect, type Locator } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { SCHEDULE_TURN } from "@/tests/helpers/schedule-activity";

test("fleet_schedule_activity_rows_show_confirmed_facts", async ({page, chatProbe}, info) => {
  const errors: string[] = []; page.on("pageerror", error => errors.push(error.message));
  const reads: string[] = []; page.on("request", request => {if (request.url().includes("/turn-details?")) reads.push(request.url());});
  await page.goto(`${chatProbe}?schedules=1`);
  await expect(page.getByText("Scheduled wake-up", {exact: true})).toBeVisible();
  await expect(page.getByText("Review support failures — 東京 🦉 · At 9:00 AM (Asia/Kolkata)", {exact: true})).toBeVisible();
  for (const fact of ["registered with the scheduler:", "pause requested:", "removal requested:", "removed:"])
    await expect(page.getByText(`Schedule At 9:00 AM (Asia/Kolkata) ${fact}`, {exact: false})).toBeVisible();
  await expect(page.getByText(/could not sync:.*Scheduler refused. Will retry on the next sync./)).toBeVisible();
  await expect(page.getByText("Scheduled wake-up: Review support failures — 東京 🦉")).toHaveCount(3);
  await expect(page.getByText("Scheduled wake-up: Review support failures — 東京 🦉").first()).toHaveCSS("font-size", "13px");
  await expect(page.getByText("Support queue reviewed.", {exact: true})).toBeVisible();
  await expect(page.getByText(/Ran out of memory/)).toBeVisible();
  await expect(page.getByRole("button", {name: "Run details"})).toHaveCount(2);
  await expect(page.locator("pre")).toHaveCount(0);
  expect(reads).toEqual([]);
  const details = page.getByRole("button", {name: "Run details"}).first();
  await expect(details).toHaveCSS("font-size", info.project.name === "mobile-chromium" ? "16px" : "13px");
  await details.focus(); await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", {name: "Turn details"});
  await expect(dialog.getByText("Native recorded support review.", {exact: true})).toBeVisible();
  const address = new URL(reads[0]!);
  expect(Object.fromEntries(address.searchParams)).toEqual({workspace: SCHEDULE_TURN.workspace_id, fleet: SCHEDULE_TURN.fleet_id, turn: SCHEDULE_TURN.turn_id});
  await page.keyboard.press("Escape"); await expect(dialog).not.toBeVisible();
  expect(errors).toEqual([]);
  await info.attach("schedule-activity", {body: await page.screenshot({fullPage: true}), contentType: "image/png"});
});

test("saved_schedule_summaries_and_activity_survive_reload", async ({page, chatProbe}, info) => {
  await page.goto(`${chatProbe}?schedules=1`);
  const summary = page.getByRole("region", {name: "Schedules"});
  await expect(summary.getByText("At 9:00 AM (Asia/Kolkata) · Registration failed", {exact: true})).toBeVisible();
  await expect(summary.getByText("Review support failures — 東京 🦉", {exact: true})).toHaveCSS("font-size", info.project.name === "mobile-chromium" ? "16px" : "13px");
  await expect(page.getByText(/Save the fleet to activate it/)).toHaveCount(0);
  await page.getByRole("button", {name: "Retry registration"}).click();
  await expect(summary.getByText("At 9:00 AM (Asia/Kolkata) · Active", {exact: true})).toBeVisible();
  await expect(summary.getByRole("button", {name: "Retry registration"})).toHaveCount(0);
  await expect(page.getByText(/could not sync:.*Will retry on the next sync/)).toBeVisible();
  await page.getByRole("button", {name: "Deliver queued fire"}).click();
  await expect(page.getByText("Queued support review completed.", {exact: true})).toBeVisible();
  await expect(page.getByRole("button", {name: "Run details"})).toHaveCount(3);
  await page.reload();
  await expect(page.getByText("Scheduled wake-up: Review support failures — 東京 🦉")).toHaveCount(3);
  await expect(page.getByText(/registered with the scheduler:/)).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await info.attach("saved-schedule-reload", {body: await page.screenshot({fullPage: true}), contentType: "image/png"});
});


test("native scheduled composer preserves chat through edit, pause, resume and deletion", async ({page, chatProbe}, info) => {
  await page.setViewportSize(info.project.name === "chromium" ? {width: 1480, height: 1000} : {width: 390, height: 844});
  const {SCHEDULE} = await import("@/tests/helpers/fleet-fixtures");
  // A schedule the fleet added is its own row: a change carries only the fields it changes.
  let current = {...SCHEDULE, fleet_id: "linkwarden", source: "fleet", etag: '"wake-1"', description: "Every 30 minutes",
    next_run_at: new Date(Date.now() + 30 * 60_000).toISOString()};
  const writes: {method: string; body: unknown}[] = [];
  await page.route(`**/live/v1/workspaces/workspace/fleets/linkwarden/schedules/${SCHEDULE.schedule_id}`, async route => {
    const request = route.request();
    if (request.method() === "GET") {await route.fulfill({json: current});return;}
    if (request.method() === "DELETE") {
      writes.push({method: "DELETE", body: null});await route.fulfill({status: 204});return;
    }
    expect(request.headers()["if-match"]).toBe(current.etag);
    const body = request.postDataJSON();writes.push({method: request.method(), body});
    current = {...current, ...body, etag: `"wake-${writes.length + 1}"`,
      run_state: (body.status ?? current.status) === "paused" ? "paused" : "scheduled"};
    await route.fulfill({json: current});
  });
  await page.goto(`${chatProbe}?durable_tasks=1&wakeups=1`);
  const footer = page.getByTestId("fleet-chat-footer");
  const input = page.getByRole("textbox", {name: /^Message your fleet/});
  await input.fill("Keep my unsent instruction");
  await expect(footer.getByRole("button", {name: "Edit wake-up"})).toBeVisible();
  await expect(page.getByRole("complementary", {name: "Summary"}).getByRole("heading", {name: "Next wake-up"})).toHaveCount(0);
  await page.screenshot({path: info.outputPath("native-scheduled-composer.png"), scale: "css", animations: "disabled"});
  await footer.getByRole("button", {name: "Edit wake-up"}).click();
  let editor = page.getByRole("dialog", {name: "Edit wake-up"});
  await editor.getByLabel("What should the fleet do?").fill("Discard this local edit");
  await editor.getByRole("button", {name: "Cancel", exact: true}).click();
  expect(writes).toHaveLength(0);
  await footer.getByRole("button", {name: "Pause wake-up"}).click();
  await expectPausedWakeupGeometry(footer);
  await page.screenshot({path: info.outputPath("paused-wakeup.png"), scale: "css", animations: "disabled"});
  await footer.getByRole("button", {name: "Resume wake-up"}).click();
  await expect(footer.getByRole("button", {name: "Pause wake-up"})).toBeEnabled();
  await footer.getByRole("button", {name: "Edit wake-up"}).click();
  editor = page.getByRole("dialog", {name: "Edit wake-up"});
  await editor.getByLabel("Schedule", {exact: true}).fill("*/15 * * * *");
  await editor.getByLabel("What should the fleet do?").fill("Check the pull request and report failures");
  await editor.getByRole("button", {name: "Save", exact: true}).click();
  await expect(editor).toBeHidden();
  expect(writes.slice(0, 2).map(write => write.body)).toEqual([{status: "paused"}, {status: "active"}]);
  expect(writes[2]?.body).toEqual({cron: "*/15 * * * *", message: "Check the pull request and report failures"});
  await footer.getByRole("button", {name: "Delete wake-up"}).click();
  let confirm = page.getByRole("alertdialog", {name: "Delete wake-up?"});
  await confirm.getByRole("button", {name: "Cancel", exact: true}).click();
  expect(writes).toHaveLength(3);
  await footer.getByRole("button", {name: "Delete wake-up"}).click();
  confirm = page.getByRole("alertdialog", {name: "Delete wake-up?"});
  await confirm.getByRole("button", {name: "Delete wake-up", exact: true}).click();
  await expect(footer.getByRole("button", {name: "Edit wake-up"})).toHaveCount(0);
  expect(writes.map(write => write.method)).toEqual(["PATCH", "PATCH", "PATCH", "DELETE"]);
  await expect(input).toHaveValue("Keep my unsent instruction");
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
});

async function expectPausedWakeupGeometry(footer: Locator) {
  const paused = footer.getByText("Paused", {exact: true});
  await expect(paused).toBeVisible();
  const label = await footer.getByText("Wake-up ·", {exact: true}).boundingBox();
  const status = await paused.boundingBox();
  const strip = await footer.getByRole("group", {name: "Every 30 minutes"}).locator("..").boundingBox();
  const composer = await footer.getByRole("form", {name: "Chat composer"}).boundingBox();
  if (!label || !status || !strip || !composer) throw new Error("The paused wake-up or composer is missing");
  expect(status.y + status.height / 2).toBeCloseTo(label.y + label.height / 2);
  expect(composer.y - strip.y - strip.height).toBe(8);
}

test("empty and invalid wake-up edits retain the saved schedule and unsent chat", async ({page, chatProbe}) => {
  const {SCHEDULE} = await import("@/tests/helpers/fleet-fixtures");
  const saved = {...SCHEDULE, fleet_id: "linkwarden", source: "fleet", etag: '"unchanged"'};
  const writes: unknown[] = [];
  await page.route(`**/live/v1/workspaces/workspace/fleets/linkwarden/schedules/${SCHEDULE.schedule_id}`, route => {
    if (route.request().method() === "GET") return route.fulfill({json: saved});
    writes.push(route.request().postDataJSON());
    return route.fulfill({status: 400, json: {user_message: "Choose a valid cron schedule."}});
  });
  await page.goto(`${chatProbe}?durable_tasks=1&wakeups=1`);
  const chat = page.getByRole("textbox", {name: /^Message your fleet/});
  await chat.fill("Keep this instruction while I correct the schedule");
  await page.getByRole("button", {name: "Edit wake-up"}).click();
  const editor = page.getByRole("dialog", {name: "Edit wake-up"});
  for (const label of ["Schedule", "Timezone", "What should the fleet do?"]) {
    const field = editor.getByLabel(label, {exact: true});
    const original = await field.inputValue();
    await field.fill("");
    await editor.getByRole("button", {name: "Save", exact: true}).click();
    await expect(editor).toBeVisible();
    await expect(field).not.toHaveJSProperty("validationMessage", "");
    expect(writes).toHaveLength(0);
    await field.fill(original);
  }
  await editor.getByLabel("Schedule", {exact: true}).fill("not-a-cron");
  await editor.getByRole("button", {name: "Save", exact: true}).click();
  await expect(editor.getByRole("alert")).toContainText("Choose a valid cron schedule.");
  await expect(editor.getByLabel("Schedule", {exact: true})).toHaveValue("not-a-cron");
  await expect(editor.getByRole("button", {name: "Save", exact: true})).toBeEnabled();
  expect(writes).toEqual([{cron: "not-a-cron"}]);
  await editor.getByRole("button", {name: "Cancel", exact: true}).click();
  await expect(chat).toHaveValue("Keep this instruction while I correct the schedule");
});

test("tablet navigation preserves a draft and the full next wake-up at either rail width", async ({page, chatProbe, hasTouch}) => {
  await page.setViewportSize({width: 1024, height: 900});
  await page.clock.setFixedTime(new Date("2026-11-15T12:00:00Z"));
  await page.goto(`${chatProbe}?visual=1&state=wake-up`);
  const nav = page.getByRole("navigation", {name: "Primary"});
  const composer = page.getByRole("form", {name: "Chat composer"});
  const draft = composer.getByRole("textbox");
  const rail = nav.getByRole("button", {name: /^(Expand|Collapse) navigation$/});
  const wake = page.getByRole("group", {name: "Every 30 minutes"});
  await expect(nav).toHaveCSS("width", "220px");
  await page.setViewportSize({width: 768, height: 900});
  await expect(nav).toHaveCSS("width", "72px");
  expect((await draft.boundingBox())!.width).toBeGreaterThan(300);
  await expect(page.getByRole("complementary", {name: "Summary"})).toBeInViewport();
  const attach = composer.getByRole("button", {name: "Attach an image or preview file"});
  await expect(attach).toHaveCSS("width", hasTouch ? "44px" : "36px");
  await expect(attach).toHaveCSS("height", hasTouch ? "44px" : "36px");
  await expect(attach.locator("svg")).toHaveCSS("width", "18px");
  await draft.fill("Keep this draft when I open the navigation.");
  await rail.press("Enter");
  await expect(rail).toBeFocused();
  for (const width of [768, 801]) {
    await page.setViewportSize({width, height: 900});
    await expect(nav).toHaveCSS("width", "220px");
    const time = wake.locator("time");
    await expect(time).toHaveText(/\d:\d{2}/);
    expect(await time.evaluate(node => {
      const label = node.parentElement!.getBoundingClientRect();
      return [...node.getClientRects()].every(line => line.left >= label.left - 1 && line.right <= label.right + 1);
    })).toBe(true);
    await expect(wake.getByRole("button", {name: "Edit wake-up"})).toBeInViewport();
    await expect(wake.getByRole("button", {name: "Delete wake-up"})).toBeInViewport();
    for (const control of [attach, composer.getByRole("combobox"), composer.getByRole("button", {name: "Send", exact: true})]) {
      expect(await control.evaluate(node => {
        const {x, y, width, height} = node.getBoundingClientRect();
        return node.contains(document.elementFromPoint(x + width / 2, y + height / 2));
      })).toBe(true);
    }
    await expect(draft).toHaveValue("Keep this draft when I open the navigation.");
  }
  await rail.press("Space");
  await page.setViewportSize({width: 1024, height: 900});
  await expect(nav).toHaveCSS("width", "72px");
  await expect(rail).toHaveAttribute("aria-expanded", "false");
});
