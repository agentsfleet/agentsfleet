import { expect, test, type Locator, type Page } from "@playwright/test";

const review = (view: string) =>
  new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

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
  test(`Models keeps the active gradient on selection and hover in ${theme}`, async ({page, isMobile}) => {
    await page.goto(review("models"));
    if (theme === "light") await page.getByRole("button", {name: "Switch color theme"}).click();
    await expect(page.locator(".topbar")).toHaveCSS("background-image", /linear-gradient/);
    const active = /linear-gradient\(105deg/;
    await expect(page.locator(".models-default")).toHaveCSS("background-image", active);
    const row = page.locator(".model-row").first();
    await expect(row).toHaveCSS("background-image", "none");
    await row.getByRole("button", {name: "Make active"}).click();
    await expect(row).toHaveCSS("background-image", active);
    await expect(page.locator(".models-default")).not.toHaveCSS("background-image", active);
    if (isMobile) return;
    await row.hover();
    await expect(row).toHaveCSS("background-image", active);
    await expect(row).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  });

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
    await checkAccountMenu(page, navigation);
    expect(errors).toEqual([]);
  });
}

async function checkAccountMenu(page: Page, navigation: Locator) {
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
  await expect(page.getByRole("button", {name:"Connect GitLab"})).toBeVisible();
  await expect(page.locator("#app-count")).toHaveText("0 of 2 connected");
  await search.fill("datadog");
  await expect(page.getByRole("listitem", {name:"Datadog"})).toBeVisible();
  await page.getByRole("button", {name:"Clear search"}).click();
  await page.locator("#jump-mcp").click();
  await expect(page.locator(".mcp-servers")).toBeFocused();
  await expect(page).toHaveURL(review("connections"));
});
