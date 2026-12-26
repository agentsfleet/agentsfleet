import {expect, test} from "@playwright/test";
import { catalogToolCases, privateToolNames } from "../../../../../tests/fixtures/fleet-tool-cases";

const review = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

test("The tool examples fleet filters the original tool examples without losing open results", async ({page, isMobile}) => {
  if (!isMobile) await page.setViewportSize({width: 1480, height: 1210});
  await page.goto(review("guffbolt-review"));
  await expect(page.locator("#tool-reference")).toHaveCount(0);
  await page.getByRole("main").getByRole("link", {name: "Tool examples", exact: true}).click();
  await expect(page).toHaveURL(review("linkwarden-tools"));
  await expect(page.locator("#page-title")).toHaveText("Tool walkthrough");
  const reference = page.locator("#tool-reference");
  const search = reference.getByRole("searchbox", {name: "Search tool examples"});
  await expect(search).toBeInViewport();
  if (!isMobile) {
    const gap = await reference.evaluate(el => el.getBoundingClientRect().top - (el.closest("#transcript")?.getBoundingClientRect().top ?? NaN));
    expect(Math.abs(gap)).toBeLessThan(24);
  }
  const names = reference.locator(".tool-names code:visible");
  const tools = catalogToolCases.map(tool => tool.name);
  await expect(names).toHaveText(tools);
  await expect(reference.locator("output")).toHaveText(`${tools.length} tools`);
  const files = reference.getByRole("group", {name: "Files and patches", exact: true});
  await files.locator(":scope > summary").click();
  const read = reference.locator("#tool-case-file_read");
  await read.locator(":scope > summary").click();
  await expect(read.locator(".trace-detail")).toBeVisible();
  await search.fill("MCP");
  await expect(names).toHaveText(tools.filter(tool => tool === "tool_search" || tool.includes("mcp")));
  await expect(reference.locator("#tool-case-mcp__docs__lookup")).toBeVisible();
  await search.fill("read file");
  await expect(names).toHaveText(["file_read"]);
  await expect(read.locator(".trace-detail")).toBeVisible();
  await expect(reference.locator(".large-file-example")).toBeHidden();
  await search.fill("memory recall");
  await expect(reference.locator(".tool-coverage code:visible")).toHaveText([...privateToolNames]);
  await expect(reference.locator("[data-tool^=memory_]")).toHaveCount(0);
  await search.fill("nonexistent");
  await expect(reference.getByText(/No matching examples/)).toBeVisible();
  await search.clear();
  await expect(names).toHaveText(tools);
  await expect(reference.locator(".tool-example-group[open]")).toHaveCount(1);
  await expect(read.locator(".trace-detail")).toBeVisible();
  await expect(reference.locator(".large-file-example")).toBeVisible();
});

test("compact approval choices keep their tap targets and keyboard denial keeps access restricted", async ({page, isMobile}) => {
  await page.goto(review("linkwarden-restore"));
  await page.getByText("Fleet settings", {exact: true}).click();
  const access = page.getByRole("region", {name: "Can access"});
  await access.getByRole("button", {name: "Review access restore request"}).click();
  const request = page.getByRole("region", {name: "Restore GitHub access"});
  await expect(request).toBeFocused();
  for (const name of ["Approve", "Deny"]) {
    const button = request.getByRole("button", {name, exact: true});
    await page.keyboard.press("Tab");
    await expect(button).toBeFocused();
    const size = await button.evaluate(el => ({
      target: el.getBoundingClientRect().height,
      visible: el.querySelector("span")?.getBoundingClientRect().height,
    }));
    expect(size.visible).toBeLessThanOrEqual(30);
    expect(size.target).toBeGreaterThanOrEqual(isMobile ? 44 : 36);
  }
  await page.keyboard.press("Enter");
  await expect(request).toHaveText("GitHub access denied");
  await expect(request.getByRole("button")).toHaveCount(0);
  await expect(request).toBeFocused();
  await expect(access).toContainText("Restricted");
});
