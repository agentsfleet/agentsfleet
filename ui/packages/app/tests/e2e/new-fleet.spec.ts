import { readFileSync } from "node:fs";
import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { NEW_FLEET } from "./fixtures/new-fleet-data";
import { FLEET_DETAIL, FLEET_ID, MODEL, WORKSPACE } from "@/tests/helpers/fleet-fixtures";

// The probe mounts New fleet and the fleet page under a router that moves the
// address bar; its server stands in for `POST W/fleets` and the new fleet's thread read.
const CREATE_PATH = `/live/v1/workspaces/${WORKSPACE}/fleets`;
const MODELS_PATH = `/live/v1/workspaces/${WORKSPACE}/models`;
const MESSAGE = "Triage the newest support tickets and draft replies for the duplicates.";

test("a first message opens the fleet's chat", async ({page, chatProbe, isMobile}) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  const creates: unknown[] = [];
  page.on("request", request => {
    if (request.method() === "POST" && new URL(request.url()).pathname === CREATE_PATH) creates.push(request.postDataJSON());
  });
  const forbidden: string[] = [];
  page.on("request", request => {if (/\/(?:drafts|setup-context|revisions)\b/.test(request.url())) forbidden.push(request.url());});
  await page.goto(`${chatProbe}?newFleet=1`);
  const composer = page.getByRole("form", {name: "New fleet composer"});
  await expect(composer.getByRole("combobox", {name: "Fleet model"})).toHaveText("Default model");
  const input = composer.getByRole("textbox", {name: "What would you like your fleet to do?"});
  await input.fill(MESSAGE);
  await expect(composer).toHaveCSS("box-shadow", /0px 0px 0px 4px/);
  await input.press("Enter");

  await expect(page).toHaveURL(new RegExp(`/w/${WORKSPACE}/fleets/${NEW_FLEET.id}\\?newFleet=1$`));
  expect(creates).toHaveLength(1);
  expect(creates[0]).toEqual({message: MESSAGE, operation_id: expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-/)});
  const chat = page.getByRole("log", {name: "Chat"});
  await expect(chat.getByText(MESSAGE, {exact: true})).toBeVisible();
  await expect(chat.getByText(NEW_FLEET.answer, {exact: true})).toBeVisible();
  await expect(page.getByRole("heading", {name: NEW_FLEET.name, exact: true})).toBeVisible();
  const draft = page.getByRole("form", {name: "Chat composer", exact: true}).getByRole("textbox");
  await expect(draft).toHaveCSS("min-height", isMobile ? "48px" : "44px");
  await expect(page.locator('[data-conversation-footer] [data-composer-part="hint"]')).toBeVisible({visible: !isMobile});

  if (isMobile) {
    await page.setViewportSize({width: 320, height: 840});
    const model = page.getByRole("combobox", {name: "Fleet model"});
    await expect(model).toHaveText("Runtime model");
    expect(await model.getByText("Runtime model", {exact: true}).evaluate(label => label.scrollWidth <= label.clientWidth)).toBe(true);
    await model.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("option", {name: "Runtime model"})).toBeVisible();
    await page.keyboard.press("Escape");
  }
  if (isMobile) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: isMobile ? "Expanded navigation" : "Primary"});
  await expect(nav.getByRole("link", {name: NEW_FLEET.name, exact: true})).toHaveAttribute("href", `/w/${WORKSPACE}/fleets/${NEW_FLEET.id}`);
  expect(creates).toHaveLength(1);
  expect(forbidden).toEqual([]);
  expect(errors).toEqual([]);
});

test("the first send shows a loader until the fleet conversation opens", async ({page, chatProbe}) => {
  const allowCreate = Promise.withResolvers<void>();
  await page.route(`**${CREATE_PATH}`, async route => {
    if (route.request().method() === "POST") await allowCreate.promise;
    await route.continue();
  });
  await page.goto(`${chatProbe}?newFleet=1&hold-fleet-navigation=1`);
  const composer = page.getByRole("form", {name: "New fleet composer"});
  await composer.getByRole("textbox").fill(MESSAGE);
  const loader = page.getByRole("status", {name: "Starting your fleet…"});
  try {
    await composer.getByRole("button", {name: "Send", exact: true}).click();
    await expect(loader).toBeVisible();
    await expect(composer).toBeHidden();
  } finally {
    allowCreate.resolve();
  }
  // The POST completed and the router has been told to replace the page.
  await expect(page.locator("html")).toHaveAttribute("data-pending-fleet-navigation", "true");
  await expect(loader).toBeVisible();
  await expect(composer).toBeHidden();

  await page.evaluate(() => window.dispatchEvent(new Event("commit-fleet-navigation")));
  await expect(page.getByRole("log", {name: "Chat"}).getByText(MESSAGE, {exact: true})).toBeVisible();
  await expect(loader).toBeHidden();
  await expect(composer).toBeHidden();
});

test("New fleet loads the default and picker options before the picker opens", async ({page, chatProbe}) => {
  const modelReads: string[] = [];
  const reply = Promise.withResolvers<void>();
  const other = {...MODEL, ref: "model:alternate", label: "Alternate runtime model"};
  await page.route(`**${MODELS_PATH}`, async route => {
    await reply.promise;
    await route.fulfill({json: {items: [{...MODEL, is_default: true}, other], next_cursor: null}});
  });
  page.on("request", request => {
    if (new URL(request.url()).pathname === MODELS_PATH) modelReads.push(request.method());
  });
  await page.goto(`${chatProbe}?newFleet=1`);
  const picker = page.getByRole("form", {name: "New fleet composer"}).getByRole("combobox", {name: "Fleet model"});
  try {
    await expect(picker).toHaveText("Default model");
    await expect.poll(() => modelReads).toEqual(["GET"]);
    await expect(page.getByRole("textbox", {name: "What would you like your fleet to do?"})).toBeEditable();
  } finally {
    reply.resolve();
  }
  await picker.click();
  const workspaceDefault = page.getByRole("option", {name: `Default model · ${MODEL.label}`, exact: true});
  await expect(workspaceDefault).toHaveAttribute("aria-selected", "true");
  await page.getByRole("option", {name: other.label}).click();
  await expect(picker).toHaveText(other.label);
  await picker.click();
  await workspaceDefault.click();
  await expect(picker).toHaveText("Default model");
  expect(modelReads).toEqual(["GET"]);
});

test("a file alone creates a fleet and appears in the saved first turn", async ({page, chatProbe, isMobile}) => {
  const bytes = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aC1sAAAAASUVORK5CYII=", "base64");
  await page.goto(`${chatProbe}?newFleet=1`);
  const form = page.getByRole("form", {name: "New fleet composer"});
  const chooser = page.waitForEvent("filechooser");
  await form.getByRole("button", {name: "Attach files", exact: true}).click();
  const name = "linkwarden-restore-verification-workspace-title-regression-2026-12-08.png";
  await (await chooser).setFiles({name, mimeType: "image/png", buffer: bytes});
  const draft = form.getByTitle(name);
  await expect(draft).toHaveText(name);
  await expect(draft.locator("bdi")).toBeInViewport();
  await expect(form.getByRole("button", {name: "Remove attachment"})).toBeInViewport();
  expect(await draft.evaluate(node => node.scrollWidth > node.clientWidth)).toBe(true);
  // Interception exposes Chromium's multipart payload, including the file bytes.
  const direct = CREATE_PATH.slice(5);
  let payload: FormData | undefined;
  await page.route(`**${direct}`, async route => {
    const request = route.request();
    // The sidebar reads the fleet list from the same path.
    if (request.method() !== "POST") return route.fallback();
    const raw = request.postDataBuffer();
    if (!raw) throw new Error("Expected multipart request body");
    payload = await new Response(Uint8Array.from(raw), {headers: request.headers()}).formData();
    await route.continue();
  });
  const [response] = await Promise.all([
    page.waitForResponse(reply => reply.request().method() === "POST" && new URL(reply.url()).pathname === direct),
    form.getByRole("button", {name: "Send", exact: true}).click(),
  ]);
  expect(response.status()).toBe(201);
  if (!payload) throw new Error("Expected captured multipart payload");
  const file = payload.get("file");
  if (!(file instanceof File)) throw new Error("Expected captured file part");
  expect(file.name).toBe(name);
  expect(Buffer.from(await file.arrayBuffer())).toEqual(bytes);
  const requestPart = payload.get("request");
  if (!(requestPart instanceof Blob)) throw new Error("Expected captured request part");
  expect(JSON.parse(await requestPart.text())).toEqual({message: "", operation_id: expect.any(String)});
  const chat = page.getByRole("log", {name: "Chat"});
  await expect(chat.getByText(file.name, {exact: true})).toBeVisible();
  const link = chat.getByRole("link", {name: `Save as… ${name}`});
  const hint = link.locator(".file-save");
  await expect(link).toBeVisible();
  if (!isMobile) {
    await page.mouse.move(0, 0);
    await expect(hint).toHaveCSS("opacity", "0");
    await link.hover();
    await expect(hint).toHaveCSS("opacity", "1");
    await page.mouse.move(0, 0);
    await link.focus();
  }
  await expect(hint).toHaveCSS("opacity", "1");
  const [saved] = await Promise.all([page.waitForEvent("download"), isMobile ? link.tap() : link.press("Enter")]);
  expect(saved.suggestedFilename()).toBe(name);
  expect(readFileSync(await saved.path())).toEqual(bytes);
});

test("a rename refreshes the fleet label and sidebar, and saved memories preserve an unsent message", async ({page, chatProbe, isMobile}) => {
  const resource = `${CREATE_PATH}/${NEW_FLEET.id}`;
  const renamed = "support-review";
  let name: string = NEW_FLEET.name;
  const mutations: unknown[] = [];
  await page.route(`**${resource}`, async route => {
    const request = route.request();
    if (request.method() === "GET") {
      await route.fulfill({json: {...FLEET_DETAIL, id: NEW_FLEET.id, name, etag: name === renamed ? '"renamed"' : FLEET_DETAIL.etag}});
      return;
    }
    mutations.push({method: request.method(), tag: request.headers()["if-match"], body: request.postDataJSON()});
    name = renamed;
    await route.fulfill({json: {...FLEET_DETAIL, id: NEW_FLEET.id, name, etag: '"renamed"'}});
  });
  await page.route(url => url.pathname === CREATE_PATH, route => route.request().method() !== "GET" ? route.fallback() :
    route.fulfill({json: {items: [{...FLEET_DETAIL, id: NEW_FLEET.id, name}], total: null, next_cursor: null}}));
  const changes: unknown[] = [];
  let reading = true;
  await page.route(`**${resource}/memory-access`, async route => {
    const request = route.request();
    const change = request.postDataJSON();
    changes.push({method: request.method(), change});
    reading = change.read;
    await route.fulfill({json: change});
  });
  const requested = Promise.withResolvers<void>();
  const cursors: (string | null)[] = [];
  await page.route(url => url.pathname === `${resource}/memories` && !url.searchParams.has("category"), async route => {
    const cursor = new URL(route.request().url()).searchParams.get("starting_after");
    cursors.push(cursor);
    await requested.promise;
    const memory = {category: "core", updated_at: FLEET_DETAIL.updated_at};
    await route.fulfill({json: {next_cursor: cursor || !reading ? null : "first:page", items: [cursor ?
      {...memory, key: "release-notes", content: "Check the release notes.", visibility: "workspace", writer_fleet_id: FLEET_ID} :
      {...memory, key: "support-queue", content: "Use the support queue.", visibility: "fleet", writer_fleet_id: NEW_FLEET.id},
    ]}});
  });

  await page.goto(`${chatProbe}?newFleet=1`);
  const firstMessage = page.getByRole("textbox", {name: "What would you like your fleet to do?"});
  await firstMessage.fill(MESSAGE);
  await firstMessage.press("Enter");
  await expect(page.getByRole("heading", {name: NEW_FLEET.name, exact: true})).toBeVisible();
  if (isMobile) await page.setViewportSize({width: 320, height: 840});
  const composer = page.getByRole("textbox");
  await composer.fill("Keep this draft.");
  const actions = page.getByRole("button", {name: "Fleet actions", exact: true});
  await actions.click();
  await page.getByRole("menuitem", {name: "Rename fleet"}).click();
  const editor = page.getByRole("textbox", {name: "Fleet name", exact: true});
  await expect(editor).toBeFocused();
  await editor.fill("Support Review");
  await editor.press("Enter");
  await expect(page.getByRole("heading", {name: renamed, exact: true})).toBeVisible();
  await expect(page.getByRole("log", {name: "Chat"}).getByText(renamed, {exact: true})).toBeVisible();
  expect(mutations).toEqual([{method: "PATCH", tag: FLEET_DETAIL.etag, body: {name: renamed}}]);

  await actions.click();
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitemcheckbox")).toHaveCount(0);
  expect(cursors).toEqual([]);
  await menu.getByRole("menuitem", {name: "Saved memories"}).click();
  const memories = page.getByRole("dialog", {name: "Saved memories"});
  await expect(memories.getByText("Loading saved memories")).toBeVisible();
  await expect(memories.getByRole("switch")).toHaveCount(1);
  const sharing = memories.getByRole("switch", {name: "Share memories"});
  await expect(sharing).toBeChecked();
  expect(changes).toEqual([]);
  const before = await memories.boundingBox();
  requested.resolve();
  await expect(memories.getByRole("region", {name: "Saved by this fleet"}).getByText("Use the support queue.")).toBeVisible();
  expect(cursors).toEqual([null]);
  expect(await memories.boundingBox()).toEqual(before);
  await memories.getByRole("button", {name: "Show more memories"}).click();
  const shared = memories.getByRole("region", {name: "Shared by other fleets"});
  await expect(shared.getByText("Check the release notes.")).toBeVisible();
  await expect(shared.getByRole("button")).toHaveCount(0);
  expect(cursors).toEqual([null, "first:page"]);
  const more = memories.getByRole("button", {name: "Show more memories"});
  await expect(more).toHaveCount(0);
  await sharing.click();
  await expect(sharing).not.toBeChecked();
  await expect(shared).toHaveCount(0);
  await expect(memories.getByText("Use the support queue.")).toBeVisible();
  await expect(more).toHaveCount(0);
  await sharing.press("Space");
  await expect(sharing).toBeChecked();
  await expect(more).toBeVisible();
  expect(changes).toEqual([
    {method: "PATCH", change: {read: false, publish: false}},
    {method: "PATCH", change: {read: true, publish: true}},
  ]);
  await page.keyboard.press("Escape");
  await expect(actions).toBeFocused();
  await expect(composer).toHaveValue("Keep this draft.");
  if (isMobile) await page.getByRole("button", {name: "Open navigation", exact: true}).click();
  const nav = page.getByRole("navigation", {name: isMobile ? "Expanded navigation" : "Primary"});
  await expect(nav.getByRole("link", {name: renamed, exact: true})).toHaveAttribute("href", `/w/${WORKSPACE}/fleets/${NEW_FLEET.id}`);
});

test("an answer saves only the verified generated file from its recorded turn", async ({page, chatProbe, isMobile}) => {
  await page.goto(`${chatProbe}?newFleet=1`);
  const input = page.getByRole("textbox", {name: "What would you like your fleet to do?"});
  let previewRequests = 0;
  page.on("request", request => {
    if (request.resourceType() === "image" && request.url().includes("/artifacts/")) previewRequests++;
  });
  await input.fill("Prepare the domains report.");
  await input.press("Enter");
  const chat = page.getByRole("log", {name: "Chat"});
  await expect(chat.getByRole("link", {name: /^Save as… output-/})).toHaveCount(10);
  const link = chat.getByRole("link", {name: "Save as… domains.csv"});
  await expect(link).toBeVisible();
  await expect(chat.getByText("Private", {exact: true})).toBeVisible();
  await expect(chat.getByRole("link", {name: "Private"})).toHaveCount(0);
  if (!isMobile) {
    await link.hover();
    await expect(link.locator(".file-save")).toHaveCSS("opacity", "1");
    await page.mouse.move(0, 0);
    await link.focus();
  } else {
    await page.setViewportSize({width: 320, height: 844});
  }
  await expect(link.locator(".file-save")).toHaveCSS("opacity", "1");
  const [saved] = await Promise.all([page.waitForEvent("download"), isMobile ? link.tap() : link.press("Enter")]);
  expect(saved.suggestedFilename()).toBe("domains.csv");
  await expect(chat.locator('img[src*="workspace/"]')).toHaveCount(0);
  const screenshot = chat.getByRole("link", {name: "Save as… screenshot.png"});
  const preview = chat.getByRole("button", {name: "Preview screenshot.png"});
  await expect(preview).toBeVisible();
  expect(previewRequests).toBe(0);
  await preview.press("Enter");
  const picture = chat.getByRole("img", {name: "screenshot.png"});
  await expect(picture).toBeVisible();
  await expect.poll(() => picture.evaluate(node => node instanceof HTMLImageElement && node.naturalWidth)).toBe(1);
  expect(previewRequests).toBe(1);
  const downloadUrl = await screenshot.evaluate(link => link instanceof HTMLAnchorElement && link.href);
  expect(downloadUrl).toBeTruthy();
  expect(await picture.evaluate(image => image instanceof HTMLImageElement && image.src)).toBe(downloadUrl);
  const close = chat.getByRole("button", {name: "Hide preview of screenshot.png"});
  await close.click();
  await expect(picture).toHaveCount(0);
  const route = "**/artifacts/*/download";
  await page.route(route, request => request.fulfill({status: 403, body: ""}));
  await preview.click();
  await expect(chat.getByText("Preview unavailable. Try downloading the file.")).toBeVisible();
  await expect(picture).toHaveCount(0);
  await close.click();
  await page.unroute(route);
  const [image] = await Promise.all([page.waitForEvent("download"), screenshot.click()]);
  expect(image.suggestedFilename()).toBe("screenshot.png");
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aC1sAAAAASUVORK5CYII=", "base64");
  expect(readFileSync(await image.path())).toEqual(png);
  expect(readFileSync(await saved.path(), "utf8")).toBe("Domain,Reserved\nexample.com,true\n");
});

test("chooses repositories, configures branches, isolates cross-workspace drafts, and blocks disconnected GitHub sends", async ({page, chatProbe, isMobile}) => {
  const creates: unknown[] = [];
  let githubConnected = true;
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", route =>
    route.fulfill({
      json: githubConnected
        ? {
            connected: true,
            items: [
              {full_name: "agentsfleet/linkwarden", default_branch: "main", private: false},
              {full_name: "agentsfleet/platform-images", default_branch: "main", private: true},
              {full_name: "agentsfleet/very-long-service-name-with-branches", default_branch: "main", private: true},
            ],
            next_cursor: null,
          }
        : {connected: false, items: [], next_cursor: null},
    }),
  );
  await page.route("**/live/v1/tenants/me/apps/github/repositories/*/*/branches?*", route =>
    route.fulfill({
      json: {
        default_branch: "main",
        items: [
          {name: "main"},
          {name: "release/2026-q4-production-hardening-branch"},
        ],
        next_cursor: null,
      },
    }),
  );
  page.on("request", request => {
    if (request.method() === "POST" && new URL(request.url()).pathname === CREATE_PATH) {
      creates.push(request.postDataJSON());
    }
  });

  await page.goto(`${chatProbe}?newFleet=1&multiWorkspace=1`);
  const repoTrigger = page.getByRole("button", {name: /^Choose repositories/});
  await expect(repoTrigger).toBeVisible();
  await expect(page.getByRole("button", {name: "Configure branches"})).toHaveCount(0);

  // Open picker, filter without losing checked items, keyboard navigate, and commit.
  await repoTrigger.click();
  const picker = page.getByRole("dialog", {name: "Choose repositories"});
  const search = picker.getByRole("searchbox", {name: "Search GitHub repositories"});
  await expect(picker.getByLabel("agentsfleet/linkwarden")).toBeVisible();
  await search.press("ArrowDown");
  await expect(picker.getByLabel("agentsfleet/linkwarden")).toBeFocused();
  await page.keyboard.press("Space");
  await search.fill("platform");
  await picker.getByLabel("agentsfleet/platform-images").check();
  await search.fill("");
  await expect(picker.getByLabel("agentsfleet/linkwarden")).toBeChecked();
  await expect(picker.getByLabel("agentsfleet/platform-images")).toBeChecked();
  await picker.getByRole("button", {name: "Done"}).click();
  await expect(picker).toBeHidden();
  await expect(repoTrigger).toContainText("agentsfleet/linkwarden");
  await expect(repoTrigger).toContainText("+1");

  const branchBtn = page.getByRole("button", {name: "Configure branches"});
  await expect(branchBtn).toBeVisible();
  await expect(branchBtn).toContainText(isMobile ? "Branches" : "Configure branches");
  await branchBtn.click();
  const branchDialog = page.getByRole("dialog", {name: "Configure branches"});
  await branchDialog.getByRole("combobox", {name: "Base branch for agentsfleet/linkwarden"}).click();
  await page.getByRole("option", {name: "release/2026-q4-production-hardening-branch"}).click();
  await branchDialog.getByRole("button", {name: "Done"}).click();
  await expect(branchDialog).toBeHidden();

  // Type a draft message, switch to Engineering workspace (isolated empty draft), switch back.
  const input = page.getByRole("textbox", {name: "What would you like your fleet to do?"});
  await input.fill("Check Linkwarden build");
  await page.getByTestId("workspace-switcher").click();
  await page.getByRole("menuitem", {name: /Switch workspace/}).click();
  await page.getByRole("menuitem", {name: "Engineering workspace", exact: true}).click();
  await expect(input).toHaveValue("");
  await expect(page.getByRole("button", {name: "Configure branches"})).toHaveCount(0);

  await page.getByTestId("workspace-switcher").click();
  await page.getByRole("menuitem", {name: /Switch workspace/}).click();
  await page.getByRole("menuitem", {name: "Release workspace", exact: true}).click();
  await expect(input).toHaveValue("Check Linkwarden build");
  await expect(page.getByRole("button", {name: "Configure branches"})).toBeVisible();

  // Disconnected GitHub blocks creating a fleet with selected repositories.
  githubConnected = false;
  await repoTrigger.click();
  await expect(page.getByText("Connect GitHub to choose repositories.")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", {name: "Send", exact: true}).click();
  await expect(page.getByText("Reconnect GitHub to start a fleet with these repositories.")).toBeVisible();
  expect(creates).toHaveLength(0);

  // Reconnect GitHub and send -> carries exact repo and base choices into POST /fleets.
  githubConnected = true;
  await repoTrigger.click();
  await expect(picker.getByLabel("agentsfleet/very-long-service-name-with-branches")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", {name: "Send", exact: true}).click();
  await expect(page).toHaveURL(new RegExp(`/w/${WORKSPACE}/fleets/${NEW_FLEET.id}`));
  expect(creates).toHaveLength(1);
  expect(creates[0]).toMatchObject({
    message: "Check Linkwarden build",
    repositories: [
      {provider: "github", repository: "agentsfleet/linkwarden", base_branch: "release/2026-q4-production-hardening-branch"},
      {provider: "github", repository: "agentsfleet/platform-images"},
    ],
  });
});
