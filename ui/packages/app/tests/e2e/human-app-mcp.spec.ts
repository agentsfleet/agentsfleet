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
  await expect(form.getByLabel("Quick setup")).toBeFocused();
  await fillServer(page, "Sample tools", "https://mcp.example.test/tools");
  await expect(form.getByLabel("Slug", { exact: true })).toBeHidden();
  const advanced = form.locator("summary").filter({ hasText: /^Advanced$/ });
  await advanced.press("Enter");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("sample-tools");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveCSS("font-family", /Commit Mono/);
  await advanced.press("Enter");
  await form.getByLabel("Authentication").selectOption("header_secret");
  await form.getByLabel("Header name").fill("X-API-Key");
  await form.getByLabel("Header value").fill("sample-header-token");
  for (const field of ["Endpoint URL", "Header value"]) {
    await expect(form.getByLabel(field, { exact: true })).toHaveCSS("font-family", /Commit Mono/);
  }
  await expect(form.locator('input[type="password"]')).toHaveCount(1);
  await expect(form.getByLabel("Workspace secret")).toHaveCount(0);
  await form.getByRole("button", { name: "Add MCP server", exact: true }).click();
  const row = page.getByRole("listitem", { name: "Sample tools", exact: true });
  const probe = row.getByRole("button", { name: "Test connection" });
  await expect(probe).toBeFocused();
  await expect(row.getByText("Not tested")).toBeVisible();
  await probe.press("Enter");
  await expect(row.getByText("Connected")).toBeVisible();
  const edit = row.getByRole("button", { name: "Edit Sample tools" });
  await edit.click();
  const editing = page.getByRole("dialog", { name: "Edit MCP server" });
  await page.keyboard.press("Escape");
  await expect(edit).toBeFocused();
  await edit.click();
  await editing.getByLabel("Enable for fleets in all workspaces").uncheck();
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
  await expect(form.getByLabel("Token or API key")).toBeVisible();
  await expect(form.getByLabel("Workspace secret")).toHaveCount(0);
  await expect(form.getByLabel("Header name")).toBeHidden();
  await form.locator("summary").filter({ hasText: /^Advanced$/ }).press("Enter");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("linear-2");
  await form.getByLabel("Display name").fill("Équipe outils");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("equipe-outils");
  await form.getByLabel("Display name").fill("工具");
  await expect(form.getByLabel("Slug", { exact: true })).toHaveValue("mcp-server");
});

test("browser sign-in is reserved for hosted providers and custom servers use saved tokens", async ({ page }) => {
  await page.goto(review("connections"));
  const notion = page.getByRole("listitem", { name: "Notion", exact: true });
  const sentry = page.getByRole("listitem", { name: "Sentry", exact: true });
  await expect(notion.getByText("Search and edit pages")).toBeVisible();
  await expect(sentry.getByRole("button", { name: "Sign in to Sentry" })).toBeVisible();
  await expect(notion.getByRole("switch")).toHaveCount(0);
  await notion.getByRole("button", { name: "Sign in to Notion" }).click();
  const notionSignIn = page.getByRole("dialog", { name: "Connect Notion" });
  await expect(notionSignIn).toContainText("https://mcp.notion.com/mcp");
  await notionSignIn.getByRole("button", { name: "Preview connection" }).click();
  await expect(notion.getByText("Connected")).toBeVisible();
  await expect(notion).toBeFocused();
  await notion.getByRole("button", {name:"Manage Notion"}).click();
  await notion.getByRole("button", {name:"Edit Notion"}).click();
  const settings = page.getByRole("dialog", {name:"Edit MCP server"});
  await expect(settings.getByLabel("Enable for fleets in all workspaces")).toBeChecked();
  await settings.getByRole("button", {name:"Save changes"}).click();

  await page.getByRole("button", { name: "Add MCP server", exact: true }).click();
  const add = page.getByRole("dialog", { name: "Add MCP server" });
  await fillServer(page, "Team handbook", "https://handbook.example.test/mcp");
  await expect(add.getByRole("option", {name: /Browser sign-in/})).toHaveCount(0);
  await add.getByLabel("Authentication").selectOption("bearer_secret");
  await add.getByLabel("Token or API key").fill("sample-bearer-token");
  await add.getByRole("button", { name: "Add MCP server" }).click();
  const handbook = page.getByRole("listitem", { name: "Team handbook", exact: true });
  await expect(handbook.getByRole("button", { name: "Test connection" })).toBeFocused();
  await page.goto(review("mcp-scout"));
  const access = page.getByRole("region", { name: "Can access", exact: true });
  await expect(access).toContainText("Notion");
  await expect(access).toContainText("Team handbook");
  await expect(access).not.toContainText("Sentry");
});

test("the MCP prototype keeps form values and validates inline credentials on refusal", async ({ page }) => {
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
      await expect(form.getByLabel("Token or API key")).toBeVisible();
      await expect(form.getByRole("button", { name: "Add a workspace secret" })).toHaveCount(0);
    }
    await form.getByRole("button", { name: "Add MCP server", exact: true }).click();
    if (scenario === "empty-vault") {
      await expect(form.getByLabel("Token or API key")).toBeFocused();
    } else {
      await expect(form.getByRole("alert")).toContainText(code);
    }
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
  await dialog.getByLabel("Enable for fleets in all workspaces").uncheck();
  await dialog.getByRole("button", {name:"Save changes"}).click();
  await expect(dialog.getByRole("alert")).toContainText("412");
  await dialog.getByRole("button", {name:"Load current settings"}).click();
  await expect(dialog.getByLabel("Enable for fleets in all workspaces")).toBeChecked();
});

test("the access preview keeps expanded rows actionable", async ({page}) => {
  await page.goto(review("mcp-scout", "connected"));
  const access = page.getByRole("region", {name: "Can access"});
  const toggle = access.getByRole("button", {name: "View all 6 access entries"});
  const restrict = access.getByRole("button", {name: "Restrict access: Incident tools"});
  await expect(access.getByRole("listitem")).toHaveCount(3);
  await expect(restrict).toHaveCount(0);
  await toggle.press("Enter");
  await expect(access.getByRole("listitem")).toHaveCount(6);
  await restrict.click();
  await expect(restrict).toHaveAttribute("aria-busy", "true");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(access.getByRole("button", {name: "Allow access: Incident tools"})).toBeFocused();
  await access.getByRole("button", {name: "Show fewer access entries"}).press("Enter");
  await expect(toggle).toBeFocused();
  await expect(access.getByRole("listitem")).toHaveCount(3);
});

test("a completed preview connection focuses its row once", async ({page}) => {
  await page.goto(review("connections"));
  const hubspot = page.getByRole("listitem", {name: "HubSpot", exact: true});
  await hubspot.getByRole("button", {name: "Sign in to HubSpot"}).click();
  await page.getByRole("button", {name: "Preview connection"}).click();
  await expect(hubspot).toBeFocused();
  await page.reload();
  await expect(hubspot.getByRole("button", {name: "Sign in to HubSpot"})).toBeVisible();
  await expect(hubspot).not.toBeFocused();
});

test("the MCP prototype explains workspace access and shows recorded tools in chat", async ({ page }) => {
  await page.goto(review("mcp-scout"));
  await expect(page.locator("#page-title")).toHaveText("Restore and verify");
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

test("the existing directory searches live examples and keeps proposed networks preview-only", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width:320,height:844});
  await page.goto(review("connections"));
  const search = page.getByRole("searchbox", {name:"Search apps and MCP servers"});
  for (const name of ["LinkedIn","Bluesky"]) {
    await search.fill(name);
    await expect(page.getByRole("button", {name:"Sign in to Buffer"})).toBeVisible();
    await expect(page.getByRole("button", {name:"Sign in to " + name})).toHaveCount(0);
  }
  for (const name of ["Reddit", "Telegram"]) {
    await search.fill(name);
    const example = page.getByRole("group", {name, exact:true});
    await expect(example).toContainText("Preview only");
    await expect(example.getByRole("button")).toHaveCount(0);
  }
  await search.fill("atlassian");
  await expect(page.getByRole("group", {name:"Jira"})).toContainText("Follow and answer issues");
  await expect(page.locator("#app-count")).toHaveText("0 of 1 connected");
  await search.fill("repositories");
  await page.getByRole("button", {name: "Disconnect GitHub"}).click();
  await expect(page.getByRole("button", {name:"Connect GitHub"})).toBeVisible();
  await expect(page.locator("#app-count")).toHaveText("0 of 1 connected");
  await search.fill("datadog");
  await expect(page.getByRole("listitem", {name:"Datadog"})).toBeVisible();
  await page.getByRole("button", {name:"Clear search"}).click();
  await page.locator("#jump-mcp").click();
  await expect(page.locator(".mcp-servers")).toBeFocused();
  await expect(page).toHaveURL(review("connections"));
});

test("the Secrets reference includes all three sign-ins and saves only a normalized preview destination", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width:320,height:844});
  await page.goto(review("secrets"));
  await page.getByRole("button", {name:"Add secret"}).click();
  const form = page.locator("#secret-form");
  await form.getByLabel("Username and password").check();
  await expect(form.getByLabel("Username", {exact:true})).toBeVisible();
  await form.getByLabel("Custom headers").check();
  await expect(form.getByLabel("Header name")).toBeVisible();
  await form.getByLabel("API token").check();
  await form.getByPlaceholder("stripe").fill("stripe");
  await form.getByPlaceholder("api.example.com").fill("https://api.stripe.com/v1");
  await form.getByLabel("Token", {exact:true}).fill("sample-only");
  await form.getByRole("button", {name:"Add secret"}).click();
  const row = page.getByRole("row").filter({has:page.getByRole("button", {name:"Manage stripe", exact:true})});
  await expect(row).toContainText("api.stripe.com");
  await expect(row).not.toContainText(/sample-only|https:|\/v1/);
  const control = row.getByRole("button");
  expect(await control.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
});

test("the reference saves an inline write-only token and keeps preset setup in the directory", async ({page}) => {
  await page.goto(review("connections", "empty-vault"));
  const search = page.getByRole("searchbox", {name:"Search apps and MCP servers"});
  await search.fill("LinkedIn");
  await page.getByRole("button", {name: "Sign in to Buffer"}).click();
  await page.getByRole("button", {name: "Use Buffer API key instead"}).click();
  const form = page.getByRole("dialog");
  await expect(form.getByText("https://mcp.buffer.com/mcp")).toBeVisible();
  await expect(form.getByLabel("Enable for fleets in all workspaces")).toBeChecked();
  await form.getByLabel("Quick setup").selectOption("Apollo");
  await expect(form.getByText(/master key/)).toBeVisible();
  await expect(form.getByLabel("Header value")).toHaveValue("");
  await form.getByLabel("Header value").fill("unsaved-apollo");
  await form.getByLabel("Quick setup").selectOption("Buffer");
  await expect(form.getByLabel("Token or API key")).toHaveValue("");
  await form.getByLabel("Token or API key").fill("fixture-only");
  await form.getByRole("button", {name:"Add MCP server", exact:true}).click();
  await expect(search).toHaveValue("");
  await expect(page.getByRole("listitem", {name:"Buffer"})).toHaveCount(1);
  await expect(page.getByRole("listitem", {name:"Buffer"}).getByRole("button", {name:"Test connection"})).toBeFocused();
});

test("the provider directory previews sign-in, management and disconnection in place", async ({page, isMobile}) => {
  if (isMobile) await page.setViewportSize({width:320,height:844});
  await page.goto(review("connections"));
  const search = page.getByRole("searchbox", {name:"Search apps and MCP servers"});
  const requests: string[] = [];
  page.on("request", request => {if (/^https?:/.test(request.url())) requests.push(request.url());});
  await search.fill("sales");
  await expect(page.getByRole("region", {name:"MCP servers"}).getByRole("listitem")).toHaveCount(4);
  for (const [name, endpoint] of [
    ["Apollo", "https://mcp.apollo.io/mcp"], ["HubSpot", "https://mcp.hubspot.com"],
    ["Clay", "https://api.clay.com/v3/mcp"], ["Attio", "https://mcp.attio.com/mcp"],
    ["Buffer", "https://mcp.buffer.com/mcp"], ["X", "https://api.x.com/mcp"],
  ] as const) {
    await search.fill(name);
    const row = page.getByRole("listitem", {name, exact:true});
    const signIn = row.getByRole("button", {name:"Sign in to " + name});
    await signIn.click();
    const consent = page.getByRole("dialog", {name:"Connect " + name});
    await expect(consent).toContainText(endpoint);
    await expect(consent).toContainText("No provider request");
    expect(await consent.evaluate(el=>el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await consent.getByRole("button", {name:"Cancel"}).click();
    await expect(signIn).toBeFocused();
    await signIn.click();
    await consent.getByRole("button", {name:"Preview connection"}).click();
    const manage = row.getByRole("button", {name:"Manage " + name});
    await expect(row).toBeFocused();
    await expect(row).toContainText("Connected · All fleets");
    await expect(row.getByRole("button", {name:"Test connection"})).toBeHidden();
    await manage.click();
    await expect(manage).toHaveAttribute("aria-expanded","true");
    await expect(row.getByRole("button", {name:"Test connection"})).toBeVisible();
    expect(await row.evaluate(el=>el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await row.getByRole("button", {name:"Disconnect " + name}).click();
    await page.getByRole("dialog").getByRole("button",{name:"Disconnect",exact:true}).click();
    await expect(signIn).toBeFocused();
    await expect(search).toHaveValue(name);
  }
  await expect(page).toHaveURL(review("connections"));
  expect(requests).toEqual([]);
});
