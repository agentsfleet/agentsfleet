import { expect, test, type Page } from "@playwright/test";

const review = (view: string, scenario?: string) =>
  new URL(`../../../../../docs/human_app.html${scenario ? `?mcp=${scenario}` : ""}#${view}`, import.meta.url).href;

const tabs = [
  ["App loading", "Workspace"],
  ["New fleet", "New fleet"],
  ["Conversation", "Restore and verify"],
  ["Apps & tools", "Apps & tools"],
  ["Terminal", "Terminal"],
  ["Usage", "Usage"],
  ["Models", "Models"],
  ["Secrets", "Secrets"],
  ["Team", "Team"],
  ["Security", "Security"],
  ["CLI sign-in", "CLI sign-in"],
  ["Sign-off", "Visual sign-off"],
] as const;

for (const theme of ["dark", "light"] as const) {
  test(`every human app review tab fits the viewport in ${theme}`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto(review("empty"));
    const themeButton = page.getByRole("button", { name: "Switch color theme" });
    if (theme === "light") await themeButton.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.evaluate(() => document.fonts.ready);
    const navigation = page.getByRole("navigation", { name: "Review views" });
    for (const [name, title] of tabs) {
      await test.step(name, async () => {
        const tab = navigation.getByRole("button", { name, exact: true });
        await tab.click();
        await expect(tab).toHaveAttribute("aria-current", "page");
        await expect(page.locator("#page-title")).toHaveText(title);
        await expect(themeButton).toBeInViewport({ ratio: 0.95 });
        expect(await page.locator("main").evaluate(main =>
          main.scrollWidth <= main.clientWidth + 1 && document.documentElement.scrollWidth <= innerWidth + 1,
        )).toBe(true);
      });
    }
    const connected = navigation.getByRole("button", { name: "Apps & tools" });
    await connected.click();
    const account = page.locator("#account-toggle");
    await account.click();
    const railItem = page.locator("#account-menu").getByRole("button", { name: "Apps & tools" });
    await expect(page.getByRole("button", {name: /Switch workspace/})).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(railItem).toBeFocused();
    await expect(connected).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    await expect(railItem).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    for (const selected of [connected, railItem]) {
      await expect(selected).toHaveAttribute("aria-current", "page");

      await expect(selected).toHaveCSS("background-image", "none");
      await expect(selected).toHaveCSS("box-shadow", "none");
    }
    await expect(page.locator(".fleet-mark")).toHaveCSS("box-shadow", "none");
    await expect(page.locator("#mcp-server-list")).toHaveCSS("border-inline-start-width", "1px");
    const serverIcon = page.locator("#mcp-server-list .resource-icon").first();
    await expect(serverIcon).toHaveCSS("border-inline-start-width", "0px");
    await expect(page.locator("#account-menu").getByRole("button", {name:"Secrets"})).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await expect(page.locator("#account-menu").getByRole("button", {name:"Secrets"})).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(railItem).toBeFocused();
    await expect(railItem).toHaveCSS("outline-style", "solid");
    await page.keyboard.press("Escape");
    await expect(account).toBeFocused();
    expect(errors).toEqual([]);
  });
}

test("search keeps the former page name and jumps directly to apps and servers", async ({ page }) => {
  await page.goto(review("empty"));
  const query = page.getByRole("searchbox", { name: "Search fleets and pages" });
  for (const name of ["Connected apps", "Slack", "Datadog"]) {
    await page.keyboard.press("Control+k");
    await query.fill(name);
    await query.press("Enter");
    await expect(page).toHaveURL(review("connections"));
    await expect(page.locator("#page-title")).toHaveText("Apps & tools");
    if (name === "Connected apps") continue;
    const target = page.getByRole(name === "Slack" ? "group" : "listitem", { name, exact: true });
    await expect(target).toBeFocused();
    await expect(target).toBeInViewport();
  }
  await expect(page.getByRole("listitem", { name: "Datadog" })).toContainText("Disabled for fleets");
  await expect(page.getByRole("listitem", { name: "Linear" })).toContainText("All fleets");
});

test("a deployment recovery can be reopened from Apps & tools", async ({ page }) => {
  await page.goto(review("connections"));
  await page.getByRole("button", { name: "Reconnect", exact: true }).click();
  await expect(page).toHaveURL(review("failure"));
  await expect(page.locator("#header-state")).toHaveText("Connection restored");
  await page.goBack();
  await expect(page).toHaveURL(review("connections"));
  await page.getByRole("button", { name: "View recovery" }).click();
  await expect(page).toHaveURL(review("failure"));
  await expect(page.locator("#header-state")).toHaveText("Connection restored");
});

test("the MCP prototype adds, tests, edits, toggles and deletes a workspace server", async ({ page }) => {
  await page.goto(review("connections", "empty"));
  const add = page.getByRole("button", { name: "Add MCP server", exact: true });
  await expect(page.getByText("No MCP servers yet")).toBeVisible();
  await add.press("Enter");
  const form = page.getByRole("dialog", { name: "Add MCP server" });
  await expect(form.getByLabel("Display name")).toBeFocused();
  await fillServer(page, "Sample tools", "https://mcp.example.test/tools");
  await expect(form.getByLabel("Slug", { exact: true })).toBeHidden();
  const advanced = form.locator("summary").filter({ hasText: /^Advanced$/ });
  await advanced.press("Enter");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("sample-tools");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveCSS("font-family", /Commit Mono/);
  await advanced.press("Enter");
  await form.getByLabel("Authentication").selectOption("header_secret");
  await form.getByLabel("Header name").fill("X-API-Key");
  await form.getByLabel("Workspace secret").selectOption("SUPPORT_API_KEY");
  for (const field of ["Endpoint URL", "Workspace secret"]) {
    await expect(form.getByLabel(field, { exact: true })).toHaveCSS("font-family", /Commit Mono/);
  }
  await expect(form.locator('input[type="password"]')).toHaveCount(0);
  await form.getByRole("button", { name: "Add MCP server", exact: true }).click();
  const row = page.getByRole("listitem", { name: "Sample tools", exact: true });
  const probe = row.getByRole("button", { name: "Test connection" });
  await expect(probe).toBeFocused();
  await expect(row.getByText("Not connected")).toBeVisible();
  await probe.press("Enter");
  await expect(row.getByText("Connected")).toBeVisible();
  const edit = row.getByRole("button", { name: "Edit Sample tools" });
  await edit.click();
  const editing = page.getByRole("dialog", { name: "Edit MCP server" });
  await page.keyboard.press("Escape");
  await expect(edit).toBeFocused();
  await edit.click();
  await editing.getByLabel("Enable for all fleets").uncheck();
  await editing.getByLabel("Display name").fill("Renamed tools");
  await editing.getByRole("button", { name: "Save changes" }).click();
  const renamed = page.getByRole("listitem", { name: "Renamed tools", exact: true });
  await expect(renamed.getByRole("button")).toHaveCount(3);
  const remove = renamed.getByRole("button", { name: "Delete Renamed tools" });
  await remove.click();
  const confirmation = page.getByRole("dialog", { name: "Delete MCP server?" });
  await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(remove).toBeFocused();
  await remove.click();
  await confirmation.getByRole("button", { name: "Delete server" }).click();
  await expect(page.getByText("No MCP servers yet")).toBeVisible();
  await expect(add).toBeFocused();
});

test("testing a disabled server reports only its connection status", async ({ page }) => {
  await page.goto(review("connections"));
  const row = page.getByRole("listitem", { name: "Datadog", exact: true });
  await row.getByRole("button", { name: "Test connection" }).click();
  await expect(row.getByRole("button", { name: "Test connection" })).toBeEnabled();
  await expect(row.getByText("Connected", { exact: true })).toBeVisible();
  await expect(row.getByRole("switch")).toHaveCount(0);
  await expect(row).not.toContainText(/\d+ (tools|ms)|last tested/i);
  await expect(row.getByRole("list")).toHaveCount(0);
});

test("the MCP prototype keeps common setup short and explains provider authentication", async ({ page }) => {
  await page.goto(review("connections"));
  await page.getByRole("button", { name: "Add MCP server", exact: true }).click();
  const form = page.getByRole("dialog", { name: "Add MCP server" });
  await fillServer(page, "Linear", "https://mcp.linear.app/mcp");
  await expect(form.getByLabel("Slug", { exact: true })).toBeHidden();
  const examples = form.locator("summary").filter({ hasText: /^Authentication examples$/ });
  await examples.press("Enter");
  await expect(form.getByText("https://mcp.notion.com/mcp", { exact: true })).toBeVisible();
  await expect(form.getByText("codex mcp login notion", { exact: true })).toBeVisible();
  await expect(form.getByText(/Codex receives the bearer token/)).toBeVisible();
  await expect(form.getByRole("link", { name: "Notion setup guide" })).toBeVisible();
  await expect(form.getByText("x-api-key", { exact: true })).toBeVisible();
  await form.getByLabel("Authentication").selectOption("bearer_secret");
  await expect(form.getByLabel("Workspace secret")).toBeVisible();
  await expect(form.getByLabel("Header name")).toBeHidden();
  await form.locator("summary").filter({ hasText: /^Advanced$/ }).press("Enter");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("linear-2");
  await form.getByLabel("Display name").fill("Équipe outils");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("equipe-outils");
  await form.getByLabel("Display name").fill("工具");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("mcp-server");
});

test("browser sign-in works for the Notion example and a newly added MCP server", async ({ page }) => {
  await page.goto(review("connections"));
  const notion = page.getByRole("listitem", { name: "Notion", exact: true });
  const sentry = page.getByRole("listitem", { name: "Sentry", exact: true });
  await expect(notion.getByText("Sign-in required")).toBeVisible();
  await expect(sentry.getByRole("button", { name: "Sign in to Sentry" })).toBeVisible();
  await expect(notion.getByRole("switch")).toHaveCount(0);
  await notion.getByRole("button", { name: "Sign in to Notion" }).click();
  const notionSignIn = page.getByRole("dialog", { name: "Connect Notion" });
  await expect(notionSignIn).toContainText("agentsfleet receives a bearer token for this workspace connection");
  await notionSignIn.getByRole("button", { name: "Preview connected state" }).click();
  await expect(notion.getByText("Connected")).toBeVisible();
  await notion.getByRole("button", {name:"Edit Notion"}).click();
  const settings = page.getByRole("dialog", {name:"Edit MCP server"});
  await expect(settings.getByLabel("Enable for all fleets")).not.toBeChecked();
  await settings.getByLabel("Enable for all fleets").check();
  await settings.getByRole("button", {name:"Save changes"}).click();

  await page.getByRole("button", { name: "Add MCP server", exact: true }).click();
  const add = page.getByRole("dialog", { name: "Add MCP server" });
  await fillServer(page, "Team handbook", "https://handbook.example.test/mcp");
  await add.getByLabel("Authentication").selectOption("oauth");
  await expect(add.getByLabel("Workspace secret")).toBeHidden();
  await expect(add.getByLabel("Enable for all fleets after sign-in")).toBeChecked();
  await add.getByRole("button", { name: "Add MCP server" }).click();
  const handbook = page.getByRole("listitem", { name: "Team handbook", exact: true });
  const signIn = handbook.getByRole("button", { name: "Sign in to Team handbook" });
  await expect(signIn).toBeFocused();
  await signIn.press("Enter");
  await page.getByRole("dialog", { name: "Connect Team handbook" })
    .getByRole("button", { name: "Preview connected state" }).click();
  await expect(handbook.getByText("Connected")).toBeVisible();
  await expect(handbook.getByRole("button", { name: "Test connection" })).toBeFocused();
  await page.goto(review("mcp-scout"));
  const access = page.getByRole("region", { name: "Can access", exact: true });
  await expect(access).toContainText("Notion");
  await expect(access).toContainText("Team handbook");
  await expect(access).not.toContainText("Sentry");
});

test("the MCP prototype keeps form values and offers a Secrets link on refusal", async ({ page }) => {
  for (const [scenario, code, endpoint, auth, slug] of [
    ["errors", "UZ-MCP-002", "https://mcp.example.test/tools", "none", "linear"],
    ["errors", "UZ-MCP-003", "http://mcp.example.test/tools", "none", ""],
    ["errors", "UZ-MCP-003", "https://127.0.0.1/mcp", "none", ""],
    ["empty-vault", "UZ-MCP-004", "https://mcp.example.test/tools", "bearer_secret", ""],
  ] as const) {
    await page.goto(review("connections", scenario));
    await page.getByRole("button", { name: "Add MCP server", exact: true }).click();
    await fillServer(page, "Sample tools", endpoint);
    const form = page.getByRole("dialog", { name: "Add MCP server" });
    if (slug) {
      const advanced = form.locator("summary").filter({ hasText: /^Advanced$/ });
      await advanced.press("Enter");
      await form.getByLabel("Slug", { exact: true }).fill(slug);
      await advanced.press("Enter");
    }
    await form.getByLabel("Authentication").selectOption(auth);
    if (scenario === "empty-vault") {
      await expect(form.getByRole("link", { name: "Secrets" })).toHaveAttribute("href", "#secrets");
    }
    await form.getByRole("button", { name: "Add MCP server", exact: true }).click();
    await expect(form.getByRole("alert")).toContainText(code);
    if (slug) await expect(form.getByLabel("Slug", { exact: true })).toBeFocused();
    await expect(form.getByLabel("Display name")).toHaveValue("Sample tools");
    await expect(form.getByLabel("Endpoint URL")).toHaveValue(endpoint);
    await page.keyboard.press("Escape");
    await expect(form).toBeHidden();
  }
});

test("the MCP prototype retries a failed probe and preserves a stale settings draft", async ({ page }) => {
  await page.goto(review("connections", "probe-failure"));
  const linear = page.getByRole("listitem", { name: "Linear", exact: true });
  await linear.getByRole("button", { name: "Test connection" }).click();
  await expect(linear.getByRole("alert")).toContainText("UZ-MCP-005");
  await linear.getByRole("button", { name: "Test connection", exact: true }).click();
  await expect(linear.getByRole("alert")).toHaveCount(0);
  await expect(linear.getByText("Connected")).toBeVisible();

  await page.goto(review("connections", "conflict"));
  await linear.getByRole("button", {name:"Edit Linear"}).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Enable for all fleets").uncheck();
  await dialog.getByRole("button", {name:"Save changes"}).click();
  await expect(dialog.getByRole("alert")).toContainText("412");
  await dialog.getByRole("button", {name:"Load current settings"}).click();
  await expect(dialog.getByLabel("Enable for all fleets")).toBeChecked();
});

test("the MCP prototype explains workspace access and shows recorded tools in chat", async ({ page }) => {
  await page.goto(review("mcp-scout"));
  await expect(page.locator("#page-title")).toHaveText("Connect workspace tools");
  await expect(page.getByText("With MCP tools · Sample conversation")).toBeVisible();
  const access = page.getByRole("region", { name: "Can access", exact: true });
  await expect(access).toContainText("Linear");
  await expect(access).not.toContainText("Datadog");
  await expect(access.getByRole("link", { name: "Manage in Apps & tools" })).toHaveAttribute("href", "#connections");
  await expect(access.getByRole("switch")).toHaveCount(0);
  await expect(page.getByRole("switch", { name: "Allow all public internet access" })).not.toBeChecked();
  const search = page.locator('details[data-tool="tool_search"]');
  await search.locator(":scope > summary").press("Enter");
  const discovered = search.getByRole("list", { name: "Discovered tools" });
  await expect(discovered.getByRole("listitem")).toHaveText(["mcp__linear__list_issues", "mcp__linear__get_issue"]);
  const call = page.locator('details[data-tool="mcp__linear__list_issues"]');
  const summary = call.locator(":scope > summary");
  await expect(summary).toContainText("List issues");
  expect((await summary.getByText("List issues", { exact: true }).boundingBox())?.width).toBeGreaterThan(0);
  await expect(summary).toContainText("Linear");
  await summary.press("Enter");
  await expect(call.getByText(/"project": "linkwarden"/)).toBeHidden();
  await call.locator("summary").filter({ hasText: /^Arguments$/ }).press("Enter");
  await expect(call.getByText(/"project": "linkwarden"/)).toBeVisible();
  await call.locator("summary").filter({ hasText: /^Result$/ }).press("Enter");
  await expect(call.getByText(/LWR-42 · Verify restored title punctuation/)).toBeVisible();
  await expect(call).not.toContainText(/Authorization|SUPPORT_API_KEY/);
});

async function fillServer(page: Page, name: string, endpoint: string) {
  await page.getByLabel("Display name", { exact: true }).fill(name);
  await page.getByLabel("Endpoint URL", { exact: true }).fill(endpoint);
}
