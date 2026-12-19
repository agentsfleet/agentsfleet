import { expect, test } from "@playwright/test";
import { signInAs } from "./fixtures/auth";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { expectAccessible, expectNoPageOverflow } from "./fixtures/accessibility";
import {expectWorkspaceEntry} from "./fixtures/nav";

const WIDTHS = [1440, 390, 320];
const CREATE_WORKSPACE = "Create workspace";
// Contrast is measured at rest; animation timing has separate browser checks.
test.use({reducedMotion: "reduce"});

for (const width of WIDTHS) {
  test(`workspace menu and creation preserve accessibility and keyboard focus at ${width}px`, async ({ page }) => {
    const workspaceId = await getDefaultWorkspaceId("regular");
    await page.setViewportSize({ width, height: 900 });
    await signInAs(page, "regular");
    await page.goto(`/w/${workspaceId}/fleets`);
    await expectWorkspaceEntry(page, workspaceId);
    const opener = page.getByRole("button", { name: /^Workspace and account menu(?::|$)/ });
    await expect(opener).toBeVisible();
    await opener.focus();
    await page.keyboard.press("Enter");
    // The first item opens the Switch workspace submenu, which holds Create workspace.
    // The menu mounts lazily; a key pressed before it has focus is lost.
    await expect(page.getByRole("menuitem", {name: /^Switch workspace:/})).toBeFocused();
    await page.keyboard.press("ArrowRight");
    const create = page.getByRole("menu", { name: /^Switch workspace(?::|$)/ }).getByRole("menuitem", { name: CREATE_WORKSPACE });
    await expect(create).toBeVisible();
    await expectAccessible(page, "Workspace menu");
    await expectNoPageOverflow(page);
    await page.keyboard.press("Escape");
    await expect(create).toBeHidden();
    await expect(opener).toBeFocused();
    await page.keyboard.press("Enter");
    // The menu mounts lazily; a key pressed before it has focus is lost.
    await expect(page.getByRole("menuitem", {name: /^Switch workspace:/})).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await create.click();
    const dialog = page.getByRole("dialog", { name: CREATE_WORKSPACE });
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAccessibleDescription(/.+/);
    await expect(page.getByRole("textbox", { name: "Name (optional)" })).toHaveAccessibleDescription(/.+/);
    await expectAccessible(page, "Create workspace");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(opener).toBeFocused();
  });
}

for (const width of [390, 320]) {
  test(`mobile rail exposes destinations and supports keyboard navigation at ${width}px`, async ({ page }) => {
    const workspaceId = await getDefaultWorkspaceId("regular");
    await page.setViewportSize({ width, height: 900 });
    await signInAs(page, "regular");
    await page.goto(`/w/${workspaceId}/fleets`);
    await expectWorkspaceEntry(page, workspaceId);
    const rail = page.getByRole("navigation", {name: "Primary", exact: true});
    await expect(rail).toBeVisible();
    await expect(rail.getByRole("link", {name: "New fleet", exact: true})).toBeVisible();
    await rail.getByTestId("workspace-switcher").click();
    for (const name of ["Secrets", "Apps & tools"]) {
      await expect(page.getByRole("menuitem", {name, exact: true})).toBeVisible();
    }
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toHaveCount(0);
    await expect(rail.getByRole("link", {name: "Plugins", exact: true})).toHaveCount(0);
    // On a phone the fleet list lives behind Open navigation, never in the rail.
    await expect(rail.locator("summary").filter({hasText: "Your Fleets"})).toHaveCount(0);
    const opener = rail.getByRole("button", {name: "Open navigation", exact: true});
    await opener.focus();
    await page.keyboard.press("Enter");
    const expanded = page.getByRole("navigation", {name: "Expanded navigation", exact: true});
    await expect(expanded).toBeVisible();
    const fleets = expanded.locator("summary").filter({hasText: "Your Fleets"});
    const before = page.url();
    await fleets.focus();
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(before);
    await expect(fleets.locator("..")).not.toHaveAttribute("open");
    await expectAccessible(page, "Mobile navigation");
    await expectNoPageOverflow(page);
    await page.keyboard.press("Escape");
    await expect(expanded).toBeHidden();
    await expect(opener).toBeFocused();
    await expect(rail).toBeVisible();
  });
}
