import type { Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { WORKSPACE_LIST_PATH } from "@/lib/acceptance/workspace-fetch-audit";
import { readAudit, resetAudit } from "./fixtures/fetch-audit";
import { signInAs } from "./fixtures/auth";
import { FIXTURE_KEY } from "./fixtures/constants";
import { ensureSecondWorkspace, getDefaultWorkspaceId } from "./fixtures/seed";
import { openSettingsDestination, expectSelectedWorkspace, expectWorkspaceEntry, openWorkspaceMenu, workspaceHref, workspaceUrlPattern } from "./fixtures/nav";

const SECOND_WORKSPACE_NAME = "fixture-secondary";
const WORKSPACE_FETCH_LIMIT = 1;
const SWITCH_TIMEOUT_MS = 10_000;
async function expectWorkspaceFetchesWithinLimit(page: Page, label: string) {
  const snapshot = await readAudit(page);
  const workspaceFetches = snapshot.byPath[WORKSPACE_LIST_PATH] ?? 0;
  expect(workspaceFetches, `${label}: workspace list fetches`).toBeLessThanOrEqual(WORKSPACE_FETCH_LIMIT);
  expect(snapshot.total, `${label}: total audited fetches`).toBeLessThanOrEqual(WORKSPACE_FETCH_LIMIT);
}

test.describe("workspace fetch dedupe", () => {
  test("dashboard navigation and workspace switch do not repeat the workspace list call", async ({ page }) => {
    const primary = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    const secondary = await ensureSecondWorkspace(FIXTURE_KEY.regular, SECOND_WORKSPACE_NAME);
    expect(secondary.id).not.toEqual(primary);

    await signInAs(page, FIXTURE_KEY.regular);

    test.skip(!(await resetAudit(page)), "workspace fetch audit route is disabled");
    await page.goto(workspaceHref(primary, "fleets"));
    await expectWorkspaceEntry(page, primary);
    await expect(page.getByTestId("workspace-switcher")).toBeVisible();
    await expectWorkspaceFetchesWithinLimit(page, "fleets render");

    await resetAudit(page);
    await openSettingsDestination(page, "Secrets");
    await expect(page).toHaveURL(workspaceUrlPattern("secrets"));
    await expect(page.getByRole("heading", { name: "Secrets", exact: true })).toBeVisible();
    await expectWorkspaceFetchesWithinLimit(page, "secrets navigation");

    await resetAudit(page);
    await openWorkspaceMenu(page);
    await page.getByRole("menuitem", { name: secondary.name ?? secondary.id }).click();
    await expect(page).toHaveURL(new RegExp(`/w/${secondary.id}/secrets$`), {timeout: SWITCH_TIMEOUT_MS});
    await expectSelectedWorkspace(page, secondary.name ?? "Unnamed workspace");
    await expectWorkspaceFetchesWithinLimit(page, "workspace switch");
  });
});
