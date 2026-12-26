import {readFile} from "node:fs/promises";
import {fileURLToPath} from "node:url";
import {withHumanAppDownloads} from "../../../../../tests/fixtures/human-app-downloads";
import {expect, test} from "@playwright/test";
import { catalogToolCases } from "../../../../../tests/fixtures/fleet-tool-cases";
const review = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;
test("the Linkwarden approval, composer and Summary share their left edges", async ({page, isMobile}) => {
  await page.goto(review("linkwarden-restore"));
  await page.getByText("Environment", {exact: true}).click();
  const approval = page.getByRole("region", {name: "Restore GitHub access", exact: true});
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
        page.locator(".wake-strip").boundingBox(), summary.getByRole("heading", {name: "Current work", exact: true}).boundingBox(),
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
  await page.getByText("Environment", {exact: true}).click();
  const wake = summary.getByRole("region", {name: "Wakes on"});
  await expect(wake).toContainText("12:30 PM");
  await wake.locator("summary").click();
  await wake.getByRole("button", {name: "Edit scheduled wake-up"}).click();
  await expect(page.getByRole("dialog").getByLabel("Repeat")).toHaveValue("Every 30 minutes");
  await page.keyboard.press("Escape");
  await expect(summary.getByRole("region", {name: "Output"}).getByRole("link")).toHaveAttribute("href", "./human_web.html");
  await summary.getByText("Files and links", {exact: true}).click();
  await expect(summary.getByRole("region", {name: "Sources"}).getByRole("link", {name: "Example Domains"})).toBeVisible();
  const access = summary.getByRole("region", {name: "Can access"});
  await expect(access.getByText("Restore requested", {exact: true})).toBeVisible();
  await access.getByRole("button", {name: "Review access restore request"}).click();
  const approval = page.getByRole("region", {name: "Restore GitHub access", exact: true});
  await approval.getByRole("button", {name: "Approve", exact: true}).click();
  await expect(access.getByRole("button", {name: "Restrict access: GitHub"})).toBeVisible();
  await expect(access.getByText("REGISTRY_TOKEN", {exact: true})).toBeVisible();
  await expect(access.getByText("incident-key")).toHaveCount(0);
  await access.getByRole("button", {name: "Restrict access: GitHub"}).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(access.getByRole("button", {name: "Allow access: GitHub"})).toBeVisible();
  const repositories = summary.getByRole("region", {name: "Sources"});
  for (const repo of ["agentsfleet/linkwarden", "agentsfleet/platform-images"]) await repositories.locator("summary").filter({hasText: repo}).click();
  await expect(repositories.getByRole("link", {name: /agentsfleet\/linkwarden/})).toHaveAttribute("href", "https://github.com/agentsfleet/linkwarden");
  await expect(repositories.getByRole("link", {name: /agentsfleet\/platform-images/})).toHaveAttribute("href", "https://github.com/agentsfleet/platform-images");
  await page.getByText("Searched and browsed the web", {exact: true}).click();
  await page.locator("#watch-capture > summary").click();
  const capture = page.getByRole("region", {name: "Browser screenshot"});
  await expect(capture.getByRole("img", {name: /Captured browser page/})).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
test("the restore drill and separate tool reference share one receipt presentation", async ({page}) => {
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
  await expect(files.locator("li :is(button, details, pre, [data-icon*=caret])")).toHaveCount(0);

  await expect(chat.locator("#tool-reference")).toHaveCount(0);
  const design = await page.context().newPage();
  await design.goto(review("linkwarden-tools"));
  const reference = design.locator("#tool-reference");
  const examples = reference.locator('details[id^="tool-case-"]');
  await expect(examples).toHaveCount(catalogToolCases.length);
  expect(await examples.evaluateAll(rows => rows.map(row => row.getAttribute("data-tool")))).toEqual(catalogToolCases.map(tool => tool.name));
  await expect(examples.locator("summary .tool-action > span:first-child")).toHaveText(catalogToolCases.map(tool => tool.label));
  await expect(reference.locator('[data-tool^="memory_"]')).toHaveCount(0);
  await expect(reference.locator(".tool-coverage")).toContainText("memory_recall");
  await expect(chat.locator("#restore-schedule-call > summary .tool-action")).toHaveText("Listed schedules");
  const drill = chat.locator("#restore-trigger-call");
  const sample = reference.locator("#tool-case-trigger_list");
  for (const call of [drill, sample]) {
    await call.locator("xpath=ancestor::details[1]/summary").click();
    await expect(call.locator(".trace-detail > *")).toHaveCount(0);
    await call.locator(":scope > summary").click();
    await expect(call.locator(".tool-input")).toHaveCount(0);
  }
  await expect(drill.locator("footer")).toHaveText("1 trigger");
  await expect(sample.locator(".compact-tool-output p")).toHaveText(["Pull request events · agentsfleet/linkwarden"]);
  await expect(sample.getByRole("button", {name: "Copy output"})).toBeVisible();
  await expect(sample.locator(":scope > summary .tool-action")).toHaveText(await drill.locator(":scope > summary .tool-action").innerText(), {useInnerText: true});
  for (const surface of [page, design]) await surface.mouse.move(0, 0);
  for (const theme of ["light", "dark"]) {
    for (const surface of [page, design]) await surface.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    expect(await sample.locator("summary").evaluate(el => getComputedStyle(el).color))
      .toBe(await drill.locator("summary").evaluate(el => getComputedStyle(el).color));
  }
  await design.close();
  await chat.getByText("Worked for 3s · 1 tool").click();
  await chat.locator("#live-request-access > summary").click();
  const access = chat.locator("#live-request-access");
  await expect(access.locator(".log-meta")).toHaveText("Duration 264ms");
  await expect(access.locator("summary .tool-action")).toHaveText("Confirmed access github");
  await expect(access.locator("footer")).toHaveText("Access already available");
  await expect(page).toHaveURL(review("linkwarden-restore"));
});

test("questions and approvals say who needs to act before expansion", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width: 320, height: 844});
  await page.goto(review("linkwarden-tools"));
  const saved = page.locator("#tool-case-ask_user");
  await saved.locator("xpath=ancestor::details[1]/summary").click();
  for (const call of [saved, page.locator("#tool-case-request_access")]) {
    await call.locator(":scope > summary").click();
    await expect(call.locator(".log-meta")).toHaveText("Duration 264ms");
    await expect(call).not.toContainText("Waiting for");
  }
  const question = page.locator("#pending-question");
  await question.locator("xpath=ancestor::details[1]/summary").click();
  await expect(question.locator("summary .row-state")).toHaveText("Waiting for an answer");
  const access = page.locator("#pending-access");
  await expect(access.locator("summary .row-state")).toHaveText("Waiting for approval");
  await expect(access.locator("summary .tool-target")).toContainText("github");
  await expect(question.locator(".trace-detail > *")).toHaveCount(0);
  if (isMobile) {
    const clipped = await question.locator("summary .tool-target").evaluate(el => el.scrollWidth > el.clientWidth);
    expect(clipped).toBe(false);
  }
  await question.locator(":scope > summary").focus();
  await page.keyboard.press("Enter");
  await expect(question.locator("footer")).toContainText("Waiting for an answer");
  await access.locator(":scope > summary").click();
  await expect(access.locator("footer")).toContainText("Waiting for approval");
  await expect(access.locator("summary .tool-target")).toBeVisible();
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
  await page.goto(review("linkwarden-retry"));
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
  await expect(timeout).toHaveCount(0);
  await expect(chat.getByRole("status").filter({hasText: "Previous attempt stopped — retried and succeeded below"})).toBeVisible();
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
  for (const [theme, heading, caption] of [["light", "rgb(65, 77, 92)", "rgb(102, 112, 123)"], ["dark", "rgb(209, 214, 223)", "rgb(133, 139, 149)"]] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(chat.getByText("Searched the web and read a page", {exact: true})).toHaveCSS("color", heading);
    await expect(steps.nth(1).locator("summary")).toHaveCSS("font-weight", "400");
    await expect(steps.nth(1).getByText(firstPage, {exact: true})).toHaveCSS("color", caption);
    await expect(chat.getByRole("link", {name: "Example Domains", exact: true})).not.toHaveCSS("color", caption);
  }
  await steps.nth(1).locator("summary").click();
  await expect(steps.nth(1).getByRole("link", {name: "Example Domains"})).toHaveAttribute("href", firstPage);
  await chat.getByRole("button", {name: "Quote response"}).click();
  await expect(page.getByRole("textbox", {name: "Message Restore and verify"})).toHaveValue(/IANA reserves example\.com[\s\S]+iana\.org\/help\/example-domains/);
  await page.reload();
  await page.getByText("Files and links", {exact: true}).click();
  await page.getByText("Environment", {exact: true}).click();
  const links = page.getByRole("region", {name: "Sources", exact: true}).locator(".web-sources a");
  await expect(links).toHaveText(["Example Domains", "IANA-managed Reserved Domains"]);
  await expect(links.nth(0)).toHaveAttribute("href", firstPage);
  await expect(links.nth(1)).toHaveAttribute("href", "https://www.iana.org/domains/reserved");
  await expect(page.getByRole("switch", {name: "Allow all public internet access"})).toBeChecked();
});

test("the browser conversation saves a screenshot and keeps the search links", async ({page}) => {
  await withHumanAppDownloads(fileURLToPath(review("")), async origin => {
    await page.goto(origin + "/docs/human_app.html#nosy-magpie");
    await expect(page.getByRole("button", {name: "Conversation", exact: true})).toHaveAttribute("aria-current", "page");
    const chat = page.getByRole("region", {name: "Fleet conversation"});
    const destination = "IANA-managed Reserved Domains";
    const screenshotRow = chat.locator("#domain-browser-capture");
    await screenshotRow.locator(":scope > summary").click();
    const thumbnail = screenshotRow.getByRole("link", {name: "Save screenshot as reserved-domains.png"});
    await page.getByText("Files and links", {exact: true}).click();
    const sources = page.getByRole("region", {name: "Sources", exact: true}).locator(".web-sources");
    const destinationUrl = "https://www.iana.org/domains/reserved";
    const preview = thumbnail.locator("img");
    await expect(preview).toHaveJSProperty("naturalWidth", 960);
    await chat.getByText("Searched the web IANA example domains", {exact: true}).click();
    const results = chat.getByRole("list", {name: "Search results"});
    await expect(results.getByRole("link", {name: "Example Domains"})).toHaveAttribute("href", "https://www.iana.org/help/example-domains");
    await expect(results.getByRole("link", {name: destination})).toHaveAttribute("href", destinationUrl);
    await expect(thumbnail).toHaveAttribute("download", "reserved-domains.png");
    await expect(thumbnail).toHaveAttribute("href", (await preview.getAttribute("src"))!);
    const [download] = await Promise.all([page.waitForEvent("download"), thumbnail.click()]);
    expect(download.suggestedFilename()).toBe("reserved-domains.png");
    expect(await download.failure()).toBeNull();
    const image = await page.request.get(await preview.evaluate(node => (node as HTMLImageElement).currentSrc));
    expect(image.ok()).toBe(true);
    expect(await readFile(await download.path())).toEqual(await image.body());
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.reload();
    await page.getByText("Files and links", {exact: true}).click();
    await expect(screenshotRow.locator(":scope > summary")).toBeVisible();
    await expect(sources.getByRole("link", {name: destination})).toHaveAttribute("href", destinationUrl);
  });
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
  await page.getByText("Environment", {exact: true}).click();
  await expect(page.getByRole("region", {name: "Wakes on"})).toContainText("Messages only");
  await expect(page.getByRole("region", {name: "Sources"})).toContainText("agentsfleet/linkwarden");
  await expect(page.getByRole("region", {name: "Sources"})).toContainText("agentsfleet/platform-images");
  await expect(page.getByRole("region", {name: "Can access"})).toContainText("GitHub");
  await expect(page.getByRole("region", {name: "Can access"})).toContainText("REGISTRY_TOKEN");
  await expect(page.getByRole("region", {name: "Remembers"})).toContainText("No pinned memories");
  await expect(page.getByRole("switch", {name: "Allow all public internet access"})).not.toBeChecked();
  await expect(page.getByRole("switch", {name: "Packages"})).not.toBeChecked();
});

test("the reference keeps an attached image beside the first message", async ({page}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(review("empty"));
  await expect(page.locator("#file-input")).toHaveAttribute("accept", "*/*");
  const filename = `${"release-check-screenshot-".repeat(8)}picture.png`;
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("button", {name: "Attach files", exact: true}).click(),
  ]);
  await chooser.setFiles({name: filename, mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aC1sAAAAASUVORK5CYII=", "base64")});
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
  await expect(page.getByRole("button", {name: "Attach files"})).toBeVisible();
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
