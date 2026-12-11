import { expect } from "@playwright/test";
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
  await expect(preview).toHaveCount(5);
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
  await expect(preview).toHaveCount(5);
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

test("native attachment preparation accepts a preview and shows its text receipt", async ({page, chatProbe}) => {
  const requests: string[] = [];
  await page.route("**/live/v1/workspaces/*/fleets/*/uploads", async route => {
    requests.push(route.request().method());
    expect(route.request().postDataBuffer()?.toString()).toContain('filename="notes.txt"');
    await route.fulfill({status: 200, contentType: "application/json", body: JSON.stringify({
      preview: true, stored: false,
      reply: "Upload preview accepted. The file was not read, stored, or analyzed.",
    })});
  });
  await page.goto(`${chatProbe}?visual=1`);
  await page.getByRole("button", {name: "Completed", exact: true}).click();
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", {name: "Attach an image or preview file"}).click();
  await (await chooser).setFiles({name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("demo")});
  await expect(page.getByText("notes.txt", {exact: true})).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(requests).toEqual([]);
  await page.getByRole("button", {name: "Send", exact: true}).click();
  await expect(page.getByText(/Upload preview · Not saved to fleet history/)).toBeVisible();
  await expect(page.getByText(/The file was not read, stored, or analyzed/)).toBeVisible();
  expect(requests).toEqual(["POST"]);
});

test("the fleet composer sends a picture with its message and rejects an oversized file", async ({page, chatProbe}) => {
  const sent: unknown[] = [];
  await page.route("**/live/v1/workspaces/*/fleets/*/messages", async route => {
    if (route.request().method() !== "POST") return route.fallback();
    sent.push(route.request().postDataJSON());
    if (sent.length === 1) {
      return route.fulfill({status: 409, json: {
        error_code: "UZ-AGT-027", detail: "Model Text-only cannot receive images",
      }});
    }
    await route.fulfill({status: 202, json: {
      status: "accepted", turn_id: "01924f4e-0000-7000-8000-00000000fee7", replayed: false, disposition: "started",
    }});
  });
  await page.goto(`${chatProbe}?research=1`);
  const form = page.getByRole("form", {name: "Chat composer"});
  const attach = async (name: string, buffer: Buffer) => {
    const chooser = page.waitForEvent("filechooser");
    await form.getByRole("button", {name: "Attach an image or preview file"}).click();
    await (await chooser).setFiles({name, mimeType: "image/png", buffer});
  };
  await attach("too-large.png", Buffer.alloc(6 * 1024 * 1024));
  await expect(form.getByRole("alert")).toContainText("5 MiB");
  expect(sent).toHaveLength(0);

  await attach("picture.png", Buffer.from(researchChat.image_png, "base64"));
  await form.getByRole("textbox").fill(researchChat.follow_ups[2]!);
  await form.getByRole("button", {name: "Send", exact: true}).click();
  await expect(form.getByText("Model Text-only cannot receive images")).toBeVisible();
  await expect(form.getByRole("textbox")).toHaveValue("");
  await form.getByRole("button", {name: "Try again", exact: true}).click();
  await expect.poll(() => sent).toHaveLength(2);
  expect(sent[0]).toEqual({
    message: researchChat.follow_ups[2],
    operation_id: expect.any(String),
    images: [{media_type: "image/png", data: researchChat.image_png}],
  });
  expect(sent[1]).toEqual(sent[0]);
});

test("a native upload submission stays visible and a refusal returns its draft", async ({page, chatProbe}, info) => {
  const received = Promise.withResolvers<void>();
  const respond = Promise.withResolvers<void>();
  await page.route("**/live/v1/workspaces/*/fleets/*/uploads", async route => {
    received.resolve(); await respond.promise;
    await route.fulfill({status: 503, contentType: "application/json", body: JSON.stringify({error: "Upload unavailable"})});
  });
  await page.goto(`${chatProbe}?visual=1`);
  await page.getByRole("button", {name: "Completed", exact: true}).click();
  const replies = await page.locator('[data-role="assistant"]').count();
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", {name: "Attach an image or preview file"}).click();
  await (await chooser).setFiles({name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("demo")});
  const composer = page.getByRole("textbox", {name: "Message your fleet…"});
  await composer.fill("Review this preview");
  await page.getByRole("button", {name: "Send", exact: true}).click();
  try {
    await received.promise;
    await expect(page.getByText("Uploading…", {exact: true})).toBeVisible();
    await expect(page.getByRole("log", {name: "Chat"}).getByText("notes.txt", {exact: true})).toBeVisible();
    await expect(page.locator('[data-role="assistant"]')).toHaveCount(replies);
    await expect(page.getByRole("button", {name: "Remove attachment"})).toHaveCount(0);
    const screenshot = info.outputPath("upload-pending.png");
    await page.screenshot({path: screenshot, scale: "css", animations: "disabled"});
    await info.attach("upload-pending", {path: screenshot, contentType: "image/png"});
  } finally {respond.resolve();}
  await expect(page.getByText(/The file preview was not accepted/)).toBeVisible();
  await expect(composer).toHaveValue("Review this preview");
  const filename = page.getByRole("form", {name: "Chat composer"}).getByText("notes.txt", {exact: true});
  const filenameBox = await filename.boundingBox();
  expect(filenameBox).not.toBeNull();
  expect(filenameBox!.height).toBeLessThanOrEqual(24);
  expect(filenameBox!.width).toBeGreaterThanOrEqual(48);
  await expect(page.getByText(/Upload preview · Not saved to fleet history/)).toHaveCount(0);
  if (info.project.name === "chromium") {
    const heading = await page.getByRole("complementary", {name: "Summary"}).getByRole("heading").first().boundingBox();
    const viewport = await page.getByTestId("fleet-thread-root").locator('[role="presentation"]').boundingBox();
    expect(heading).not.toBeNull(); expect(viewport).not.toBeNull();
    expect(heading!.y).toBeGreaterThanOrEqual(viewport!.y);
    expect(heading!.y + heading!.height).toBeLessThanOrEqual(viewport!.y + viewport!.height);
  }
  const screenshot = info.outputPath("upload-refused.png");
  await page.screenshot({path: screenshot, scale: "css", animations: "disabled"});
  await info.attach("upload-refused", {path: screenshot, contentType: "image/png"});
  await page.getByRole("button", {name: "Remove attachment"}).click();
  await expect(page.getByText("notes.txt", {exact: true})).toHaveCount(0);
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
