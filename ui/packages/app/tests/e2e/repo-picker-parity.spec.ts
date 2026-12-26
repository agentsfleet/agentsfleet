import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

const REPOS = {
  connected: true,
  items: [
    { full_name: "agentsfleet/linkwarden", default_branch: "main", private: false },
    { full_name: "agentsfleet/platform-images", default_branch: "main", private: true },
    { full_name: "agentsfleet/very-long-service-name-with-multi-segment-repo-path", default_branch: "main", private: true },
  ],
  next_cursor: null,
};

const LONG_BRANCH = "release/2026-q4-production-hardening-and-zero-downtime-migration-branch";
const BRANCHES = {
  default_branch: "main",
  items: [
    { name: "main" },
    { name: "dev" },
    { name: "staging" },
    { name: LONG_BRANCH },
  ],
  next_cursor: null,
};

const VIEWPORTS = [
  { key: "1440", width: 1440, height: 900 },
  { key: "375", width: 375, height: 812 },
  // 200% browser zoom on a 1440×900 desktop viewport corresponds to a 720×450 CSS layout viewport.
  { key: "zoom200", width: 720, height: 450 },
] as const;

type DialogMetrics = {
  dialogWidth: number;
  overflowX: boolean;
  dialogOverflowX: boolean;
  headingGap: number | null;
  minRowHeight: number | null;
  focusedTag: string | null;
  focusedOutline: string | null;
};

async function measureDialog(page: Page): Promise<DialogMetrics> {
  return page.evaluate(() => {
    const dialog = document.querySelector('[role="dialog"]');
    if (!dialog) throw new Error("Missing open dialog");
    const title = dialog.querySelector("h2");
    const input = dialog.querySelector('input[type="search"]');
    const rows = [...dialog.querySelectorAll("a, label")].filter(el => el.getBoundingClientRect().height > 0);
    const active = document.activeElement;
    const titleBox = title?.getBoundingClientRect();
    const inputBox = input?.getBoundingClientRect();
    const dialogBox = dialog.getBoundingClientRect();
    return {
      dialogWidth: Math.round(dialogBox.width),
      overflowX: document.documentElement.scrollWidth > window.innerWidth + 1,
      dialogOverflowX: dialog.scrollWidth > dialog.clientWidth + 1,
      headingGap: titleBox && inputBox ? Math.round(inputBox.top - titleBox.bottom) : null,
      minRowHeight: rows.length > 0 ? Math.min(...rows.map(r => Math.round(r.getBoundingClientRect().height))) : null,
      focusedTag: active?.tagName ?? null,
      focusedOutline: active ? getComputedStyle(active).outline : null,
    };
  });
}

test("global Search, repo picker, and Configure branches match geometry across themes, 1440px, 375px, and 200% zoom", async ({ page, chatProbe, isMobile }) => {
  test.skip(isMobile, "Desktop matrix explicitly exercises 1440px, 375px, and 200% zoom viewports.");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.route("**/live/v1/tenants/me/connectors/github/repositories?*", route =>
    route.fulfill({ json: REPOS }),
  );
  await page.route("**/live/v1/tenants/me/connectors/github/repositories/*/*/branches?*", route =>
    route.fulfill({ json: BRANCHES }),
  );

  const captureDir = process.env.CAPTURE_PARITY_DIR;
  if (captureDir) mkdirSync(captureDir, { recursive: true });
  const recorded: unknown[] = [];

  for (const theme of ["dark", "light"] as const) {
    for (const view of VIEWPORTS) {
      await page.setViewportSize({ width: view.width, height: view.height });
      await page.goto(`${chatProbe}?newFleet=1&multiWorkspace=1`);
      await page.evaluate(async t => {
        sessionStorage.clear();
        document.documentElement.dataset.theme = t;
        await document.fonts.ready;
      }, theme);
      await page.reload();
      await page.evaluate(async t => {
        document.documentElement.dataset.theme = t;
        await document.fonts.ready;
      }, theme);

      // 1. Global Search dialog with keyboard focus on the first result row.
      await page.getByRole("button", { name: "Search fleets and pages" }).click();
      const searchBox = page.getByRole("searchbox", { name: "Search fleets and pages" });
      await expect(searchBox).toBeVisible();
      await searchBox.press("ArrowDown");
      const searchMetrics = await measureDialog(page);
      expect(searchMetrics.overflowX, `search ${theme} ${view.key} page overflow`).toBe(false);
      expect(searchMetrics.dialogOverflowX, `search ${theme} ${view.key} dialog overflow`).toBe(false);
      expect(searchMetrics.headingGap, `search ${theme} ${view.key} heading gap`).toBe(20);
      expect(searchMetrics.minRowHeight, `search ${theme} ${view.key} row height`).toBeGreaterThanOrEqual(44);
      if (captureDir) {
        await page.screenshot({ path: join(captureDir, `compare-search-${theme}-${view.key}.png`), animations: "disabled" });
      }
      await page.keyboard.press("Escape");

      // 2. GitHub repo picker dialog with keyboard focus on the first checkbox row.
      await page.getByRole("button", { name: /^Choose repositories/ }).click();
      const repoSearch = page.getByRole("searchbox", { name: "Search GitHub repositories" });
      await expect(repoSearch).toBeVisible();
      await repoSearch.press("ArrowDown");
      await page.keyboard.press("Space");
      const pickerMetrics = await measureDialog(page);
      expect(pickerMetrics.overflowX, `picker ${theme} ${view.key} page overflow`).toBe(false);
      expect(pickerMetrics.dialogOverflowX, `picker ${theme} ${view.key} dialog overflow`).toBe(false);
      expect(pickerMetrics.headingGap, `picker ${theme} ${view.key} heading gap`).toBe(20);
      expect(pickerMetrics.minRowHeight, `picker ${theme} ${view.key} row height`).toBeGreaterThanOrEqual(44);
      expect(pickerMetrics.dialogWidth, `picker vs search width ${theme} ${view.key}`).toBe(searchMetrics.dialogWidth);
      if (captureDir) {
        await page.screenshot({ path: join(captureDir, `compare-repo-picker-${theme}-${view.key}.png`), animations: "disabled" });
      }

      // 3. Configure branches dialog with a long branch name and open menu.
      const pickerDialog = page.getByRole("dialog", { name: "Choose repositories" });
      await pickerDialog.getByRole("checkbox", { name: "agentsfleet/very-long-service-name-with-multi-segment-repo-path" }).check();
      await pickerDialog.getByRole("button", { name: "Done" }).click();
      await page.getByRole("button", { name: "Configure branches" }).click();
      const branchCombo = page.getByRole("combobox", { name: "Base branch for agentsfleet/linkwarden" });
      await expect(branchCombo).toBeVisible();
      await branchCombo.click();
      await page.getByRole("option", { name: LONG_BRANCH }).click();
      await expect(branchCombo).toContainText(LONG_BRANCH);
      await branchCombo.click();
      const branchMetrics = await measureDialog(page);
      expect(branchMetrics.overflowX, `branches ${theme} ${view.key} page overflow`).toBe(false);
      expect(branchMetrics.dialogOverflowX, `branches ${theme} ${view.key} dialog overflow`).toBe(false);
      if (captureDir) {
        await page.screenshot({ path: join(captureDir, `compare-branches-${theme}-${view.key}.png`), animations: "disabled" });
      }
      await page.keyboard.press("Escape");
      await page.keyboard.press("Escape");

      recorded.push({ theme, viewport: view.key, search: searchMetrics, repoPicker: pickerMetrics, branches: branchMetrics });
    }
  }

  if (captureDir) {
    // Also capture reference docs/human_app.html repo picker in dark 1440 for side-by-side comparison.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(new URL("../../../../../docs/human_app.html#empty", import.meta.url).href);
    await page.evaluate(() => document.fonts.ready);
    await page.getByRole("button", { name: /Choose repositories/ }).click();
    await page.locator("#repo-search").press("ArrowDown");
    await page.screenshot({ path: join(captureDir, "reference-repo-picker-dark-1440.png"), animations: "disabled" });
    writeFileSync(join(captureDir, "comparison-metrics.json"), JSON.stringify(recorded, null, 2));
  }
});
