import {expect, test} from "@playwright/test";
import keenHawk from "../../../../../tests/fixtures/fleets/keen-hawk.json";

const review = (view: string) => new URL(`../../../../../docs/ux.html#${view}`, import.meta.url).href;

test("the populated navigation lists fleet chats and keeps credits in the footer", async ({page, isMobile}) => {
  test.skip(isMobile, "The mobile sidebar uses an off-canvas fleet list");
  await page.setViewportSize({width: 1120, height: 660});
  await page.goto(review("chief"));
  const nav = page.getByRole("navigation", {name: "Main navigation"});
  await expect(nav.getByRole("button", {name: "Chief of Staff", exact: true})).toBeVisible();
  await expect(nav.getByRole("button", {name: /Edit Chief of Staff/})).toHaveCount(0);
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
  expect(geometry.edges.length).toBeGreaterThan(4);
  expect(new Set(geometry.edges).size).toBe(1);
  expect(geometry.edges[0]).toBeLessThan(geometry.right);
  expect(geometry.footerBottom).toBeLessThan(geometry.bottom);
});

test("the Conversation tab covers every sample fleet chat", async ({page}) => {
  await page.goto(review("empty"));
  const tabs = page.locator(".review-links");
  const conversation = tabs.getByRole("button", {name: "Conversation", exact: true});
  await conversation.click();
  await expect(page).toHaveURL(review("conversation"));
  await expect(tabs.getByRole("button", {name: /^(Fleet handoff|Activity|Error|Wake-up|Web search)$/})).toHaveCount(0);

  const nav = page.getByRole("navigation", {name: "Main navigation"});
  const fleets = nav.getByRole("button", {name: "Your Fleets", exact: true});
  for (const [view, fleet] of [
    ["chief", "Chief of Staff"],
    ["bob", "Bob"],
    ["activity", "Launch review"],
    ["failure", "Deploy monitor"],
    ["scheduled", "Merge watch"],
    ["curious-otter", "curious-otter"],
    ["nosy-magpie", "nosy-magpie"],
    ["conversation", "Release watch"],
  ] as const) {
    if (await fleets.getAttribute("aria-expanded") === "false") await fleets.click();
    await nav.getByRole("button", {name: fleet, exact: true}).click();
    await expect(page).toHaveURL(review(view));
    await expect(page.locator("#page-title")).toHaveText(fleet);
    await expect(conversation).toHaveAttribute("aria-current", "page");
  }
});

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

test("the public search conversation keeps the page read and the other search result in Sources", async ({page}) => {
  await page.goto(review("empty"));
  const conversation = page.getByRole("button", {name: "Conversation", exact: true});
  await conversation.click();
  const fleets = page.getByRole("button", {name: "Your Fleets", exact: true});
  if (await fleets.getAttribute("aria-expanded") === "false") await fleets.click();
  await page.getByRole("navigation", {name: "Main navigation"}).getByRole("button", {name: "curious-otter", exact: true}).click();
  await expect(conversation).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("button", {name: "Web search", exact: true})).toHaveCount(0);
  await expect(page).toHaveURL(/#curious-otter$/);
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  await expect(chat.getByText(/Find IANA’s official documentation/)).toBeVisible();
  const firstPage = "https://www.iana.org/help/example-domains";
  await expect(chat.getByRole("link", {name: "Example Domains", exact: true})).toHaveAttribute("href", firstPage);
  await chat.getByText("Searched the web and read a page", {exact: true}).click();
  const steps = chat.getByRole("list", {name: "Tool activity"}).getByRole("listitem");
  await expect(steps.nth(0).locator("summary")).toHaveText("Searched the web IANA example domains documentation");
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
  await expect(steps.nth(1).locator(".trace-detail")).toContainText(firstPage);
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
  const thumbnail = chat.getByRole("button", {name: `Open screenshot of ${destination}`});
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  const destinationUrl = "https://www.iana.org/domains/reserved";
  const caption = thumbnail.getByText("Viewed a screenshot", {exact: true});
  const preview = thumbnail.locator("img");
  await expect(caption).toBeVisible();
  await expect(preview).toHaveJSProperty("naturalWidth", 960);
  expect((await thumbnail.boundingBox())!.width).toBeLessThan(200);
  const previewBounds = (await preview.boundingBox())!;
  const captionBounds = (await caption.boundingBox())!;
  expect(previewBounds.y).toBeGreaterThanOrEqual(captionBounds.y + captionBounds.height);
  await chat.getByText("Searched the web IANA example domains", {exact: true}).click();
  const results = chat.getByRole("list", {name: "Search results"});
  await expect(results.getByRole("link", {name: "Example Domains"})).toHaveAttribute("href", "https://www.iana.org/help/example-domains");
  await expect(results.getByRole("link", {name: destination})).toHaveAttribute("href", destinationUrl);
  await thumbnail.click();
  const viewer = page.getByRole("dialog", {name: destination});
  const image = viewer.getByRole("img", {name: "Captured browser page"});
  await expect(image).toBeVisible();
  await expect(image).toHaveAttribute("src", (await preview.getAttribute("src"))!);
  expect((await image.boundingBox())!.width).toBeGreaterThan(previewBounds.width);
  await page.keyboard.press("Escape");
  await expect(viewer).toBeHidden();
  await expect(thumbnail).toBeFocused();
  await page.reload();
  await expect(thumbnail).toBeVisible();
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
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("button", {name: "Attach an image", exact: true}).click(),
  ]);
  await chooser.setFiles({name: "picture.png", mimeType: "image/png", buffer: Buffer.from(keenHawk.image_png, "base64")});
  await expect(page.getByRole("button", {name: "Remove picture.png"})).toBeVisible();
  await page.locator("#message").fill("Describe the attached picture.");
  await page.getByRole("button", {name: "Send message", exact: true}).click();
  await expect(page).toHaveURL(/#fleet-1$/);
  const chat = page.getByRole("region", {name: "Fleet conversation"});
  await expect(chat.getByText("picture.png", {exact: true})).toBeVisible();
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
  await page.goto(review("bob"));
  const input = page.locator("#message");
  await input.fill("@release-watch Hello");
  await input.press("Enter");
  const reply = page.locator("[data-preview-reply]");
  await expect(page).toHaveURL(/#conversation$/);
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
  await expect(signoff.getByText("Awaiting sign-off from Indy")).toBeVisible();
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
  const square = await mark.boundingBox();
  expect(square?.width).toBe(square?.height);
  expect(await mark.evaluate(node => getComputedStyle(node, "::before").content)).toMatch(/^"[⣉⢕⠶⠔⠒⠢⠤⡪]"$/u);
  await expect(results).toBeHidden();
  await page.emulateMedia({reducedMotion: "reduce"});
  await expect(mark).toBeHidden();
  await expect(progress).toBeVisible();
  await page.clock.fastForward(2_160);
  await expect(progress).toBeHidden();
  await expect(replay).toBeEnabled();
  await expect(results).toBeVisible();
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
