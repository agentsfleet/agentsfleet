import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { test } from "./fixtures/chat-probe";
import { sampleMcpServer } from "./fixtures/mcp-browser-actions";
import type { McpServer } from "@/lib/api/mcp-servers";

const path = "?resourcePages=1&resource=integrations";
const fixture = `/fixture/mcp/${WORKSPACE}`;

async function shot(page: Page, info: TestInfo, name: string) {
  await page.screenshot({path: info.outputPath(name + ".png"), scale: "css", animations: "disabled"});
}

async function fits(locator: Locator) {
  await expect.poll(() => locator.evaluate(el => {
    const rect = el.getBoundingClientRect();
    return el.scrollWidth <= el.clientWidth + 1 && rect.left >= 0 && rect.right <= innerWidth + 1;
  })).toBe(true);
}

for (const theme of ["dark", "light"] as const) {
  test(`Apps & tools and its MCP editor fit the viewport in ${theme}`, async ({page, chatProbe}, info) => {
    await page.setViewportSize(info.project.name === "chromium" ? {width: 1440, height: 960} : {width: 390, height: 844});
    await page.emulateMedia({reducedMotion: "reduce"});
    await page.goto(chatProbe + path + "&hosted=available");
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await page.evaluate(() => document.fonts.ready);
    const main = page.getByRole("main");
    const section = main.getByRole("region", {name: "MCP servers"});
    const row = section.getByRole("listitem", {name: "Support tools"});
    const nav = page.getByRole("navigation", {name: "Primary", exact: true});
    await expect(nav.getByRole("link", {name: "Apps & tools"})).toHaveCount(0);
    const logo = nav.getByRole("link", {name: "agentsfleet home"}).locator("svg");
    await expect(logo).toHaveCSS("color", theme === "dark" ? "rgb(184, 240, 206)" : "rgb(6, 105, 94)");
    await expect(logo.locator("..")).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    await nav.getByTestId("workspace-switcher").click();
    const current = page.getByRole("menuitem", {name: "Apps & tools", exact: true});
    await expect(nav.getByRole("link", {name: "agentsfleet home"}).locator("svg")).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    await expect(current).toHaveAttribute("aria-current", "page");
    await expect(current).toHaveAttribute("href", `/w/${WORKSPACE}/integrations`);
    await expect(current).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(nav.getByTestId("workspace-switcher")).toBeFocused();
    await expect(main.getByRole("heading", {name: "GitHub"})).toBeVisible();
    for (const provider of ["Notion", "Sentry"]) {
      await expect(section.getByRole("listitem", {name: provider}).getByRole("button", {name: `Sign in to ${provider}`})).toBeEnabled();
    }
    await expect(row.getByRole("switch")).toHaveCount(0);
    await expect(row.getByRole("button", {name: "Test connection"})).toBeEnabled();
    await fits(main);
    await fits(row);
    if (info.project.name === "mobile-chromium") {
      const edit = await row.getByRole("button", {name: "Edit Support tools"}).boundingBox();
      const remove = await row.getByRole("button", {name: "Delete Support tools"}).boundingBox();
      expect(edit?.y).toBe(remove?.y);
      expect(edit?.height).toBeGreaterThanOrEqual(44);
    }
    await section.scrollIntoViewIfNeeded();
    await shot(page, info, `integrations-${theme}`);
    await section.getByRole("button", {name: "Add MCP server"}).press("Enter");
    const dialog = page.getByRole("dialog", {name: "Add MCP server"});
    await expect(dialog.getByLabel("Display name")).toBeFocused();
    await expect(dialog.getByLabel("Slug", {exact: true})).toBeHidden();
    await fits(dialog);
    if (info.project.name === "mobile-chromium") {
      const authentication = dialog.getByLabel("Authentication", {exact: true});
      await expect(authentication).toHaveCSS("font-size", "16px");
      expect((await authentication.boundingBox())?.height).toBeGreaterThanOrEqual(44);
    }
    await shot(page, info, `add-server-${theme}`);
    await page.keyboard.press("Escape");
    await expect(section.getByRole("button", {name: "Add MCP server"})).toBeFocused();
  });
}

test("a workspace member can add, test, edit, toggle and delete an MCP server", async ({page, chatProbe}) => {
  let rows: McpServer[] = [];
  const writes: {method: string; tag?: string; body?: unknown}[] = [];
  let version = 1;
  await page.route("**" + fixture + "**", async route => {
    const req = route.request();
    const method = req.method();
    const pathname = new URL(req.url()).pathname;
    if (method === "GET") return route.fulfill({json: rows});
    const body = req.postDataJSON();
    writes.push({method, tag: req.headers()["if-match"], body});
    if (pathname.endsWith("/probe")) {
      rows = rows.map(row => ({...row, last_probed_at: "2026-12-01T12:00:00Z"}));
      return route.fulfill({json: {ok: true, data: {connected: true}}});
    }
    if (method === "DELETE") {
      rows = [];
      return route.fulfill({json: {ok: true}});
    }
    rows = [{...(rows[0] ?? sampleMcpServer), ...body, etag: `"${version++}"`}];
    return route.fulfill({json: {ok: true, data: rows[0]}});
  });
  await page.goto(chatProbe + path + "&mcp=empty&mcpTransport");
  const section = page.getByRole("region", {name: "MCP servers"});
  const add = section.getByRole("button", {name: "Add MCP server"});
  await add.press("Enter");
  let dialog = page.getByRole("dialog", {name: "Add MCP server"});
  await dialog.getByLabel("Display name").fill("Support tools");
  await dialog.getByLabel("Endpoint URL").fill("https://mcp.example.test/support");
  await dialog.getByLabel("Authentication").selectOption("header_secret");
  await dialog.getByLabel("Header name").fill("X-API-Key");
  await dialog.getByLabel("Workspace secret").selectOption("SUPPORT_API_KEY");
  await dialog.getByRole("button", {name: "Add MCP server", exact: true}).click();
  const row = section.getByRole("listitem");
  const probe = row.getByRole("button", {name: "Test connection"});
  await expect(probe).toBeFocused();
  expect(writes[0]?.body).toEqual({display_name: "Support tools", slug: "support-tools", endpoint_url: "https://mcp.example.test/support",
    auth_kind: "header_secret", auth_header: "X-API-Key", secret_name: "SUPPORT_API_KEY", enabled: true});
  await row.getByRole("button", {name:"Edit Support tools"}).click();
  const settings = page.getByRole("dialog", {name:"Edit MCP server"});
  await settings.getByLabel("Enable for all fleets").uncheck();
  await settings.getByRole("button", {name:"Save changes"}).click();
  await probe.click();
  await expect(row.getByText("Connected", {exact: true})).toBeVisible();
  await expect(row).not.toContainText(/tools discovered|latency|last tested/i);
  await row.getByRole("button", {name: "Edit Support tools"}).click();
  dialog = page.getByRole("dialog", {name: "Edit MCP server"});
  await dialog.getByLabel("Display name").fill("Support archive");
  await dialog.getByRole("button", {name: "Save changes"}).click();
  await expect(row).toHaveAccessibleName("Support archive");
  const remove = row.getByRole("button", {name: "Delete Support archive"});
  await remove.click();
  const confirm = page.getByRole("alertdialog", {name: "Delete MCP server?"});
  await expect(confirm.getByRole("button", {name: "Cancel"})).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(remove).toBeFocused();
  await remove.click();
  await confirm.getByRole("button", {name: "Delete server"}).click();
  await expect(add).toBeFocused();
  await expect(section.getByText("No MCP servers yet.")).toBeVisible();
  await expect(page.getByRole("heading", {name: "GitHub"})).toBeVisible();
  expect(writes.map(write => write.method)).toEqual(["POST", "PATCH", "POST", "PATCH", "DELETE"]);
  expect(writes.filter(write => write.method === "PATCH").map(write => write.tag)).toEqual(['"1"', '"2"']);
});

test("fleet access changes require the current version after a conflicting edit", async ({page, chatProbe}) => {
  let server = sampleMcpServer;
  let releaseFirst!: () => void;
  const firstWrite = new Promise<void>(resolve => {releaseFirst = resolve;});
  const tags: string[] = [];
  await page.route("**" + fixture + "**", async route => {
    const request = route.request();
    if (request.method() === "GET") return route.fulfill({json: [server]});
    tags.push(request.headers()["if-match"] ?? "");
    if (tags.length === 1) {
      await firstWrite;
      server = {...server, display_name: "Support archive", etag: '"4"'};
      return route.fulfill({json: {ok: false, status: 412, error: "Version changed"}});
    }
    server = {...server, enabled: true, etag: '"5"'};
    return route.fulfill({json: {ok: true, data: server}});
  });
  await page.goto(chatProbe + path + "&mcpTransport");
  const row = page.getByRole("region", {name: "MCP servers"}).getByRole("listitem");
  await row.getByRole("button", {name:"Edit Support tools"}).click();
  const dialog = page.getByRole("dialog", {name:"Edit MCP server"});
  const enable = dialog.getByRole("checkbox", {name:"Enable for all fleets"});
  const save = dialog.getByRole("button", {name:"Save changes"});
  await enable.check();
  await save.click();
  await expect(save).toBeDisabled();
  releaseFirst();
  await expect(dialog.getByRole("alert")).toContainText(/changed/);
  await dialog.getByRole("button", {name:"Load current settings"}).click();
  await expect(enable).not.toBeChecked();
  await enable.check();
  await save.click();
  await expect(dialog).toBeHidden();
  expect(tags).toEqual(['"3"', '"4"']);
});

test("a failed probe can be retried while the disabled server stays disabled", async ({page, chatProbe}, info) => {
  let server = sampleMcpServer;
  let probes = 0;
  await page.route("**" + fixture + "**", async route => {
    if (route.request().method() === "GET") return route.fulfill({json: [server]});
    probes++;
    server = {...server, last_probed_at: "2026-12-01T12:00:00Z", last_probe_error: probes === 1 ? "private fixture detail" : null};
    return route.fulfill({json: probes === 1
      ? {ok: false, status: 502, errorCode: "UZ-MCP-005", error: "private fixture detail"}
      : {ok: true, data: {connected: true}}});
  });
  await page.goto(chatProbe + path + "&mcpTransport");
  const row = page.getByRole("listitem", {name: "Support tools"});
  await row.getByRole("button", {name: "Test connection"}).click();
  await expect(row.getByRole("alert")).toContainText("UZ-MCP-005");
  await expect(row).not.toContainText("private fixture detail");
  await expect(row.getByRole("button")).toHaveCount(3);
  await shot(page, info, "mcp-connection-error");
  await row.getByRole("button", {name: "Test connection", exact: true}).click();
  await expect(row.getByText("Connected", {exact: true})).toBeVisible();
  await expect(row.getByRole("alert")).toHaveCount(0);
  await expect(row.getByRole("switch")).toHaveCount(0);
  expect(probes).toBe(2);
});

test("an unavailable server list can recover independently of the built-in connectors", async ({page, chatProbe}) => {
  await page.route("**" + fixture, route => route.fulfill({json: [sampleMcpServer]}));
  await page.goto(chatProbe + path + "&mcp=unavailable&mcpTransport");
  const section = page.getByRole("region", {name: "MCP servers"});
  await expect(section.getByRole("alert")).toContainText("unavailable");
  await expect(page.getByRole("button", {name: "Disconnect GitHub"})).toBeEnabled();
  await section.getByRole("button", {name: "Retry"}).click();
  await expect(section.getByRole("listitem", {name: "Support tools"})).toBeVisible();
});

test("an empty vault keeps the draft accessible at 320px and links to workspace Secrets", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 320, height: 640});
  await page.goto(chatProbe + path + "&mcp=empty&vault=empty");
  await page.getByRole("button", {name: "Add MCP server"}).click();
  const dialog = page.getByRole("dialog", {name: "Add MCP server"});
  await dialog.getByLabel("Authentication").selectOption("bearer_secret");
  await expect(dialog.getByRole("link", {name: /workspace secret/i})).toHaveAttribute("href", `/w/${WORKSPACE}/secrets`);
  await expect(dialog.getByRole("button", {name: "Add MCP server", exact: true})).toBeDisabled();
  await fits(dialog);
  await expect(dialog.getByRole("textbox", {name: "Header name"})).toHaveCount(0);
});

test("a stale edit keeps the draft until the member explicitly loads current settings", async ({page, chatProbe}) => {
  let server = sampleMcpServer;
  const tags: string[] = [];
  await page.route("**" + fixture + "**", async route => {
    const request = route.request();
    if (request.method() === "GET") return route.fulfill({json: [server]});
    tags.push(request.headers()["if-match"] ?? "");
    if (tags.length === 1) {
      server = {...server, display_name: "Support archive", etag: '"4"'};
      return route.fulfill({json: {ok: false, status: 428, error: "Refresh settings"}});
    }
    server = {...server, ...request.postDataJSON(), etag: '"5"'};
    return route.fulfill({json: {ok: true, data: server}});
  });
  await page.goto(chatProbe + path + "&mcpTransport");
  await page.getByRole("button", {name: "Edit Support tools"}).click();
  const dialog = page.getByRole("dialog", {name: "Edit MCP server"});
  const name = dialog.getByLabel("Display name");
  const save = dialog.getByRole("button", {name: "Save changes"});
  await name.fill("My draft");
  await save.click();
  await expect(name).toHaveValue("My draft");
  await expect(save).toBeDisabled();
  await dialog.getByRole("button", {name: "Load current settings"}).click();
  await expect(name).toHaveValue("Support archive");
  await expect(name).toBeFocused();
  expect(tags).toEqual(['"3"']);
  await name.fill("Reviewed archive");
  await save.click();
  await expect(page.getByRole("listitem", {name: "Reviewed archive"})).toBeVisible();
  expect(tags).toEqual(['"3"', '"4"']);
});

test("unsafe URLs stay local and a duplicate slug opens the field without losing the draft", async ({page, chatProbe}) => {
  const writes: string[] = [];
  await page.route("**" + fixture, async route => {
    const request = route.request();
    if (request.method() === "GET") return route.fulfill({json: [sampleMcpServer]});
    writes.push(request.postDataJSON().slug);
    return route.fulfill({json: {ok: false, status: 409, errorCode: "UZ-MCP-002", error: "Duplicate"}});
  });
  await page.goto(chatProbe + path + "&mcpTransport");
  await page.getByRole("button", {name: "Add MCP server"}).click();
  const dialog = page.getByRole("dialog", {name: "Add MCP server"});
  await dialog.getByLabel("Display name").fill("Example");
  const url = dialog.getByLabel("Endpoint URL");
  const submit = dialog.getByRole("button", {name: "Add MCP server", exact: true});
  await url.fill("http://mcp.example.test/support");
  await submit.click();
  await expect(url).toBeFocused();
  await expect(dialog.getByRole("alert")).toContainText("HTTPS");
  expect(writes).toEqual([]);
  await url.fill("https://mcp.example.test/support");
  await submit.click();
  await expect(dialog.getByLabel("Slug", {exact: true})).toBeFocused();
  await expect(dialog.getByRole("alert")).toContainText("UZ-MCP-002");
  await expect(dialog.getByLabel("Display name")).toHaveValue("Example");
  expect(writes).toEqual(["example"]);
});

for (const [label, provider] of [["Notion", "notion-mcp"], ["Sentry", "sentry-mcp"]]) {
  test(`${label} starts the workspace provider flow from its MCP row`, async ({page, chatProbe}) => {
    const consent = new URL("/fixture/consent", chatProbe).href;
    await page.route(consent, route => route.fulfill({contentType: "text/plain", body: "Provider consent fixture"}));
    const startUrl = `/api/connectors/${provider}/start?workspace_id=${WORKSPACE}`;
    await page.route(`**/api/connectors/${provider}/start*`, route =>
      route.fulfill({status: 302, headers: {location: consent}}));
    await page.goto(chatProbe + path + "&hosted=available&hostedTransport");
    const row = page.getByRole("listitem", {name: label, exact: true});
    await expect(row.getByRole("switch")).toHaveCount(0);
    const request = page.waitForRequest(req => req.url().endsWith(startUrl) && req.method() === "GET");
    await row.getByRole("button", {name: `Sign in to ${label}`}).click();
    await request;
    await expect(page).toHaveURL(consent);
  });
}

test("a canonical hosted server appears once and requires an explicit fleet enable", async ({page, chatProbe}, info) => {
  let server: McpServer = {...sampleMcpServer, id: "0199a801-1000-7000-8000-000000000016",
    slug: "notion-mcp", display_name: "Notion", auth_kind: "bearer_secret", secret_name: "notion-mcp"};
  let patch: unknown;
  let probes = 0;
  await page.route("**" + fixture + "**", async route => {
    const request = route.request();
    if (request.method() === "GET") return route.fulfill({json: [sampleMcpServer, server]});
    if (request.url().endsWith("/probe")) {
      probes++;
      return route.fulfill({json: probes === 1 ? {ok: false, status: 502, errorCode: "UZ-MCP-005", error: "fixture detail"}
        : {ok: true, data: {connected: true}}});
    }
    patch = request.postDataJSON();
    server = {...server, enabled: true, etag: '"4"'};
    return route.fulfill({json: {ok: true, data: server}});
  });
  await page.goto(chatProbe + path + "&hosted=connected&mcpTransport");
  const row = page.getByRole("listitem", {name: "Notion", exact: true});
  await expect(row).toHaveCount(1);
  await expect(row.getByText("Connected", {exact: true})).toBeVisible();
  await row.getByRole("button", {name:"Test connection"}).click();
  await expect(row.getByText("Connection failed", {exact:true})).toBeVisible();
  await expect(row.getByRole("button")).toHaveCount(3);
  await row.getByRole("button", {name:"Test connection"}).click();
  await expect(row.getByText("Connected", {exact:true})).toBeVisible();
  expect(probes).toBe(2);
  await row.getByRole("button", {name:"Edit Notion"}).click();
  const dialog = page.getByRole("dialog");
  const enable = dialog.getByRole("checkbox", {name:"Enable for all fleets"});
  await expect(dialog.getByRole("button", {name: "Sign in again"})).toBeVisible();
  await expect(enable).toBeVisible();
  await shot(page, info, "edit-hosted-mcp");
  await expect(enable).not.toBeChecked();
  await enable.check();
  await dialog.getByRole("button", {name:"Save changes"}).click();
  await expect(dialog).toBeHidden();
  expect(patch).toEqual({display_name:"Notion", enabled:true});
  await expect(page.getByRole("listitem", {name: "Sentry"}).getByRole("switch")).toHaveCount(0);
});
