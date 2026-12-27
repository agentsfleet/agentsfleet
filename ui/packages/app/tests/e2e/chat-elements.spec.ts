import { expect } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { test } from "./fixtures/chat-probe";
import researchChat from "../../../../../tests/fixtures/fleets/research-chat.json";

test("keeps a large tool group collapsed and previews the changed-file list before opening it", async ({page, chatProbe}, info) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(`${chatProbe}?alignment=1&scaleWork=1`);
  const group = page.getByRole("button", {name: /^Tool activity:/});
  const rows = page.locator('li[data-tool="apply_patch"]');
  await expect(rows).toHaveCount(0);
  const toolGroupMs = await group.evaluate(async button => {
    if (!(button instanceof HTMLButtonElement)) throw new Error("Expected a tool group button");
    const start = performance.now();
    button.click();
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    return performance.now() - start;
  });
  await expect(rows).toHaveCount(100);
  await expect(page.locator("[data-diff]")).toHaveCount(0);
  await rows.first().getByRole("button").click();
  await expect(page.locator('[data-diff="added"]')).toHaveCount(1);
  const preview = page.getByRole("region", {name: "Changes"}).getByRole("listitem");
  await expect(preview).toHaveCount(3);
  const count = page.getByRole("button", {name: "View all 240 files"});
  await count.focus();
  const changesMs = await count.evaluate(async button => {
    if (!(button instanceof HTMLButtonElement)) throw new Error("Expected a changed files button");
    const start = performance.now();
    button.click();
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    return performance.now() - start;
  });
  const files = page.getByRole("region", {name: "Changed file paths"});
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(files.getByRole("listitem")).toHaveCount(240);
  await expect(files.getByRole("button")).toHaveCount(0);
  expect(await files.evaluate(node => node.clientHeight < node.scrollHeight && node.scrollWidth === node.clientWidth)).toBe(true);
  await files.focus();
  await page.keyboard.press("End");
  await expect.poll(() => files.evaluate(node => node.scrollTop)).toBeGreaterThan(0);
  await expect(files.getByText("src/receipt-239.ts")).toBeVisible();
  const collapse = page.getByRole("button", {name: "Show fewer files"});
  await collapse.press("Enter");
  await expect(count).toBeFocused();
  await expect(preview).toHaveCount(3);
  await info.attach("scale-interactions", {body: JSON.stringify({toolGroupMs, changesMs}), contentType: "application/json"});
});

test("tool disclosures remain reachable inside the conversation at 320px", async ({page, chatProbe}, info) => {
  await page.setViewportSize({width: 320, height: 844});
  await page.goto(`${chatProbe}?visual=1`);
  const column = page.getByRole("log", {name: "Chat"});
  const group = page.getByRole("button", {name: /^Tool activity:/});
  await group.scrollIntoViewIfNeeded();
  const columnBox = (await column.boundingBox())!;
  const groupBox = (await group.boundingBox())!;
  const arrow = (await group.locator("svg").last().boundingBox())!;
  expect(groupBox.x).toBeGreaterThanOrEqual(columnBox.x - 1);
  expect(groupBox.x + groupBox.width).toBeLessThanOrEqual(columnBox.x + columnBox.width + 1);
  expect(arrow.x + arrow.width).toBeLessThanOrEqual(columnBox.x + columnBox.width + 1);
  await group.click();
  for (const cell of await page.getByRole("list", {name: "Tool activity", exact: true}).locator("li[data-tool]").all()) {
    const control = cell.getByRole("button", {expanded: false}).first();
    await control.scrollIntoViewIfNeeded();
    const box = (await control.boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(columnBox.x + columnBox.width + 1);
    await control.click();
    if (await cell.getAttribute("data-tool") === "run_command") {
      await expect(cell.getByLabel("Command result")).toBeVisible();
      await expect(cell.getByLabel("Command result").locator("code")).toContainText("trivy image --severity CRITICAL release:latest");
      await expect(cell.getByRole("button", {name: "Copy input", exact: true})).toBeHidden();
    } else {
      await expect(cell.getByRole("button", {name: "Recorded input", expanded: false, exact: true})).toBeVisible();
    }
  }
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.screenshot({path: info.outputPath("narrow-tool-details.png"), scale: "css", animations: "disabled"});
});

test("typed chat outcomes remain readable in dark and light appearance", async ({page, chatProbe}, info) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(`${chatProbe}?visual=1&code=1`);
  await page.getByRole("button", {name: "Completed", exact: true}).click();
  await page.getByRole("button", {name: /^Tool activity:/}).click();
  await expect(page.getByRole("button", {name: "Recorded input", exact: true})).toHaveCount(0);
  const edit = page.locator('[data-tool="file_edit"]');
  // Recorded changes show the file list and header counts; the requested diff is for an edit with none recorded.
  await expect(edit.getByText("release.yaml · Changes", {exact: true})).toHaveCount(0);
  const counts = edit.getByLabel("1 addition, 1 deletion");
  await expect(counts).toBeVisible();
  const countsBox = (await counts.boundingBox())!, rowBox = (await edit.boundingBox())!;
  expect(rowBox.x + rowBox.width - countsBox.x - countsBox.width).toBeLessThan(56);
  const commandRow = page.locator('[data-tool="run_command"]');
  const command = commandRow.getByLabel("Command result");
  await expect(command).toBeHidden();
  await commandRow.getByRole("button", {expanded: false}).click();
  await expect(command).toBeVisible();
  await expect(command.locator("code")).toHaveText("trivy image --severity CRITICAL release:latest");
  await edit.getByRole("button", {expanded: false}).click();
  await expect(page.locator('[data-tool="file_edit"] [data-changed-file]')).toHaveText("release.yaml");
  await expect(page.locator('[data-tool="file_edit"]')).toContainText("release.yaml +1 −1");
  await expect(command.locator('[data-slot="terminal-block"]')).toContainText("Recorded example result");
  await expect(command).not.toContainText("exit 0");
  const report = page.getByRole("link", {name: "the build report"});
  await expect(report).toHaveAttribute("href", "https://example.test/release");
  await expect(report).toHaveAttribute("rel", /noopener/);
  await expect(page.locator('pre code').filter({hasText: "ready: true"})).toBeAttached();
  for (const theme of ["dark", "light"]) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await command.evaluate(element => element.scrollIntoView({block: "start", behavior: "instant"}));
    await expect(command).toBeInViewport({ratio: 0.95});
    const viewport = page.getByRole("log", {name: "Chat"});
    expect(await viewport.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    const screenshot = info.outputPath(`typed-chat-${theme}.png`);
    await page.screenshot({path: screenshot, scale: "css", animations: "disabled"});
    await info.attach(`typed-chat-${theme}`, {path: screenshot, contentType: "image/png"});
  }
  const generic = page.locator('[data-tool="custom_release_report"]');
  await generic.getByRole("button", {expanded: false}).click();
  await expect(generic).toContainText("Recorded example result");
  expect(errors).toEqual([]);
});

test("a refused multipart send keeps its draft and resends the same file", async ({page, chatProbe}) => {
  const sent: {message: unknown; bytes: Buffer; filename: string}[] = [];
  const posts: string[] = [];
  page.on("request", request => {if (request.method() === "POST") posts.push(new URL(request.url()).pathname);});
  await page.route("**/v1/workspaces/*/fleets/*/messages", async route => {
    const request = route.request();
    if (request.method() !== "POST") return route.fallback();
    const rawBody = request.postDataBuffer();
    if (!rawBody) throw new Error("Expected multipart POST body");
    const form = await new Response(Uint8Array.from(rawBody), {headers: request.headers()}).formData();
    const blob = form.get("request") as Blob;
    const file = form.get("file") as File;
    sent.push({message: JSON.parse(await blob.text()), bytes: Buffer.from(await file.arrayBuffer()), filename: file.name});
    // Both the initial send and the single automatic transient 503 retry fail; manual Try again succeeds.
    if (sent.length <= 2) {
      return route.fulfill({
        status: 503,
        headers: {"Retry-After": "0"},
        json: {error_code: "UZ-AGT-028", user_message: "Upload storage is unavailable"},
      });
    }
    await route.fulfill({status: 202, json: {
      status: "accepted", turn_id: "01924f4e-0000-7000-8000-00000000fee7", replayed: false, disposition: "started",
    }});
  });
  await page.goto(`${chatProbe}?research=1&directFiles=1`);
  const form = page.getByRole("form", {name: "Chat composer"});
  const bytes = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aC1sAAAAASUVORK5CYII=", "base64");
  const chooser = page.waitForEvent("filechooser");
  await form.getByRole("button", {name: "Attach files"}).click();
  await (await chooser).setFiles([{name: "picture.png", mimeType: "image/png", buffer: bytes}]);
  await expect(form.getByTitle("picture.png")).toBeVisible();
  expect(posts).toEqual([]);
  const message = researchChat.follow_ups[2];
  if (!message) throw new Error("Expected third research follow-up");
  await form.getByRole("textbox").fill(message);
  await form.getByRole("button", {name: "Send", exact: true}).click();
  await expect(form).toContainText("Couldn’t upload picture.png.");
  await expect(form.getByText("Your draft is saved in this tab.")).toBeVisible();
  await expect(form).not.toContainText("Upload storage is unavailable");
  await expect(form.getByRole("textbox")).toHaveValue(message);
  await expect(form.getByTitle("picture.png")).toBeVisible();
  await expect(form.getByRole("button", {name: "Try again"})).toHaveAccessibleDescription(/picture\.png/);
  await form.getByRole("button", {name: "Try again", exact: true}).click();
  await expect.poll(() => sent.length).toBe(3);
  expect(sent[0]).toEqual({message: {message, operation_id: expect.any(String)}, bytes, filename: "picture.png"});
  expect(sent[1]).toEqual(sent[0]);
  expect(sent[2]).toEqual(sent[0]);
  expect(posts).toHaveLength(3);
  expect(posts.every(path => path.startsWith("/v1/"))).toBe(true);
  await expect(form.getByText("picture.png")).toHaveCount(0);
});

test("a file the daemon refuses comes back with the daemon's own sentence", async ({page, chatProbe}) => {
  await page.route("**/v1/workspaces/*/fleets/*/messages", async route => {
    if (route.request().method() !== "POST") return route.fallback();
    await route.fulfill({status: 413, contentType: "application/problem+json", json: {
      title: "Payload too large", detail: "Uploaded file exceeds the 20 MiB limit", error_code: "UZ-REQ-002",
    }});
  });
  await page.goto(`${chatProbe}?research=1&directFiles=1`);
  const form = page.getByRole("form", {name: "Chat composer"});
  const chooser = page.waitForEvent("filechooser");
  await form.getByRole("button", {name: "Attach files"}).click();
  await (await chooser).setFiles([{name: "too-large.png", mimeType: "image/png", buffer: Buffer.alloc(21 * 1024 * 1024)}]);
  await expect(form.getByTitle("too-large.png")).toBeVisible();
  await form.getByRole("textbox").fill("Review this picture");
  await form.getByRole("button", {name: "Send", exact: true}).click();
  await expect(form.getByText("Uploaded file exceeds the 20 MiB limit")).toBeVisible();
  await expect(form.getByRole("textbox")).toHaveValue("Review this picture");
  await expect(form.getByTitle("too-large.png")).toBeVisible();
});

test("keyboard users can inspect both long failed messages before retrying", async ({page, chatProbe}) => {
  await page.route("**/v1/workspaces/*/fleets/*/messages", route => route.request().method() === "POST"
    ? route.fulfill({status: 400, json: {user_message: "Cannot send"}}) : route.fallback());
  await page.goto(`${chatProbe}?research=1&directFiles=1`);
  const form = page.getByRole("form", {name: "Chat composer"});
  const list = form.getByRole("list", {name: "Unsent messages"});
  const retries = list.getByRole("button", {name: "Try again"});
  const input = form.getByRole("textbox");
  const prefix = "build-release-".repeat(30);
  const messages = [prefix + "staging", prefix + "production"];
  for (const [index, message] of messages.entries()) {
    await input.fill(message);
    await input.press("Enter");
    await expect(retries).toHaveCount(index + 1);
  }
  await input.fill("Separate draft");
  for (const reducedMotion of ["no-preference", "reduce"] as const) {
    await page.emulateMedia({reducedMotion});
    await list.focus();
    await expect(list).toBeFocused();
    expect(await list.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true);
    for (const [index, text] of messages.entries()) {
      const preview = list.getByText(text, {exact: true});
      expect(await preview.evaluate(element => element.clientHeight > parseFloat(getComputedStyle(element).lineHeight))).toBe(true);
      await page.keyboard.press("Tab");
      await expect(retries.nth(index)).toBeFocused();
      await expect(retries.nth(index)).toHaveAccessibleDescription(text);
      await page.keyboard.press("Tab");
      await expect(list.getByRole("button", {name: "Dismiss"}).nth(index)).toBeFocused();
    }
  }
  const scan = await new AxeBuilder({page}).include('[aria-label="Unsent messages"]').withRules(["scrollable-region-focusable"]).analyze();
  expect(scan.violations).toEqual([]);
  await list.getByRole("button", {name: "Dismiss"}).first().press("Enter");
  await expect(input).toBeFocused();
  await expect(retries).toHaveCount(1);
  await retries.press("Enter");
  await expect(input).toBeFocused();
  await expect(input).toHaveValue("Separate draft");
});

test("archive and deletion confirmations lead to distinct readable sample states", async ({page, chatProbe}, info) => {
  const viewport = page.viewportSize();
  if (!viewport) throw new Error("The archive render check requires a fixed viewport");
  const headerStatusVisible = viewport.width >= 680;
  await page.goto(`${chatProbe}?visual=1`);
  await page.getByRole("button", {name: "Completed", exact: true}).click();
  for (const [action, title, filename] of [["Archive", "Archive fleet?", "archive"], ["Permanently delete", "Permanently delete fleet?", "delete"]] as const) {
    await page.getByRole("button", {name: "Fleet actions", exact: true}).click();
    await page.getByRole("menuitem", {name: action, exact: true}).click();
    const dialog = page.getByRole("alertdialog", {name: title});
    await expect(dialog).toBeVisible();
    const confirm = await dialog.getByRole("button", {name: action, exact: true}).boundingBox();
    expect(confirm).not.toBeNull();
    expect(confirm!.y + confirm!.height).toBeLessThanOrEqual(page.viewportSize()!.height);
    await page.screenshot({path: info.outputPath(`${filename}-confirmation.png`), scale: "css", animations: "disabled"});
    await dialog.getByRole("button", {name: "Cancel", exact: true}).click();
  }
  for (const [outcome, message] of [["archived", "Fleet archived"], ["deleted", "Fleet permanently deleted"]] as const) {
    await page.goto(`${chatProbe}?${outcome === "archived" ? "visual=1&state=completed&archived=1" : "resourcePages=1&resource=new&notice=deleted"}`);
    if (outcome === "archived") {
      await expect(page.getByLabel("Fleet status: archived")).toBeVisible({visible: headerStatusVisible});
      const status = page.getByRole("region", {name: "Status", exact: true});
      const archived = status.locator("summary").first();
      const work = page.getByRole("region", {name: "Durable tasks"});
      await expect(work).toBeHidden();
      await archived.press("Enter");
      await expect(work).toBeVisible();
      await archived.press("Space");
      await expect(work).toBeHidden();
      await expect(archived).toBeFocused();
      const footer = page.getByTestId("fleet-chat-footer");
      const receipt = footer.locator("p");
      const actual = await receipt.boundingBox();
      const column = await footer.boundingBox();
      expect(actual!.width).toBe(column!.width - (headerStatusVisible ? 0 : 24));
      await expect(receipt).toHaveCSS("padding", "16px");
      await expect(receipt).toHaveCSS("justify-content", headerStatusVisible ? "center" : /^(flow|flex)-start$/);
      await expect(page.getByRole("textbox")).toHaveCount(0);
      await expect(page.getByRole("heading", {name: "Ready for your review", exact: true})).toBeVisible();
      for (const name of ["Approve", "Deny"]) await expect(page.getByRole("button", {name, exact: true})).toHaveCount(0);
      await expect(page.getByRole("button", {name: "Quote reply", exact: true})).toBeDisabled();
    } else {
      await expect(page.getByRole("heading", {name: "New fleet", exact: true})).toBeVisible();
      await expect(page.getByRole("textbox")).toBeVisible();
      await expect(page.getByTestId("fleet-thread-root")).toHaveCount(0);
    }
    const notice = page.getByTestId("fleet-notice");
    await expect(notice).toContainText(message);
    await expect(notice).toHaveAttribute("aria-hidden", "false");
    expect((await notice.boundingBox())!.width).toBeLessThanOrEqual(page.viewportSize()!.width - 24);
    await page.screenshot({path: info.outputPath(`${outcome}-state.png`), scale: "css", animations: "disabled"});
    await notice.getByRole("button", {name: "Dismiss notification"}).click();
    if (outcome === "archived") {
      await expect(page.getByLabel("Fleet status: archived")).toBeVisible({visible: headerStatusVisible});
      await expect(page.getByText("Archived · Permanently stopped. History is read-only.", {exact: true})).toBeVisible();
    } else await expect(page.getByRole("heading", {name: "New fleet", exact: true})).toBeVisible();
  }
});
