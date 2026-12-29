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
  { key: "320", width: 320, height: 650 },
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
    const rows = [...dialog.querySelectorAll("a, label, [data-branch-row]")].filter(el => el.getBoundingClientRect().height > 0);
    const active = document.activeElement;
    const focusTarget = active?.closest("li")?.querySelector("label") ?? active;
    const outline = focusTarget && getComputedStyle(focusTarget);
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
      focusedOutline: outline ? [outline.outlineWidth, outline.outlineStyle, outline.outlineColor].join(" ") : null,
    };
  });
}

test("global Search, repo picker, and Configure branches match geometry across themes, 1440px, 375px, and 200% zoom", async ({ page, chatProbe, isMobile }) => {
  test.skip(isMobile, "Desktop matrix explicitly exercises 1440px, 375px, and 200% zoom viewports.");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", route =>
    route.fulfill({ json: REPOS }),
  );
  await page.route("**/live/v1/tenants/me/apps/github/repositories/*/*/branches?*", route =>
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

      await page.mouse.move(0, 0);
      // 1. Global Search dialog with keyboard focus on the first result row.
      await page.getByRole("button", { name: "Search fleets and pages" }).click();
      const searchBox = page.getByRole("searchbox", { name: "Search fleets and pages" });
      await expect(searchBox).toBeVisible();
      await searchBox.press("ArrowDown");
      await expect(page.locator('a:focus-visible')).toHaveCSS("outline-width", "2px");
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
      await expect(page.getByRole("checkbox")).toHaveCount(REPOS.items.length);
      await expect(repoSearch).toBeFocused();
      await repoSearch.press("ArrowUp");
      await expect(page.getByRole("checkbox").last()).toBeFocused();
      await page.keyboard.press("ArrowDown");
      await expect(repoSearch).toBeFocused();
      await repoSearch.press("ArrowDown");
      await page.keyboard.press("Space");
      await expect(page.getByRole("checkbox").first()).toBeChecked();
      await expect(page.locator('[role=checkbox]:focus-visible ~ label')).toHaveCSS("outline-width", "2px");
      const pickerMetrics = await measureDialog(page);
      expect(pickerMetrics.overflowX, `picker ${theme} ${view.key} page overflow`).toBe(false);
      expect(pickerMetrics.dialogOverflowX, `picker ${theme} ${view.key} dialog overflow`).toBe(false);
      expect(pickerMetrics.headingGap, `picker ${theme} ${view.key} heading gap`).toBe(20);
      expect(pickerMetrics.minRowHeight, `picker ${theme} ${view.key} row height`).toBeGreaterThanOrEqual(44);
      expect(pickerMetrics.dialogWidth, `picker vs search width ${theme} ${view.key}`).toBe(searchMetrics.dialogWidth);
      expect(pickerMetrics.focusedOutline).toBe(searchMetrics.focusedOutline);
      if (captureDir) {
        await page.screenshot({ path: join(captureDir, `compare-repo-picker-${theme}-${view.key}.png`), animations: "disabled" });
      }

      // 3. Configure branches dialog with a long branch name and open menu.
      const pickerDialog = page.getByRole("dialog", { name: "Choose repositories" });
      await pickerDialog.getByRole("checkbox", { name: "agentsfleet/very-long-service-name-with-multi-segment-repo-path" }).check();
      await pickerDialog.getByRole("button", { name: "Done" }).click();
      const configure = page.getByRole("button", { name: "Configure branches" });
      await expect(configure).toBeVisible();
      await expect(page.getByRole("button", { name: "Send", exact: true })).toBeInViewport({ratio: 1});
      const bar = page.locator('[data-composer-part="repositories"]');
      await expect(bar).toHaveCSS("font-family", /Manrope/);
      await expect(bar.locator("svg")).toHaveCount(3);
      for (const icon of await bar.locator("svg").all()) {
        await expect(icon).toHaveCSS("width", "16px");
        await expect(icon).toHaveAttribute("aria-hidden", "true");
      }
      await page.mouse.move(0, 0);
      if (captureDir) await page.screenshot({ path: join(captureDir, `new-fleet-${theme}-${view.key}.png`), animations: "disabled" });
      await configure.click();
      const branchCombo = page.getByRole("combobox", { name: "Base branch for agentsfleet/linkwarden" });
      await expect(branchCombo).toBeVisible();
      await branchCombo.click();
      await page.getByRole("option", { name: LONG_BRANCH }).click();
      await expect(branchCombo).toContainText(LONG_BRANCH);
      if (captureDir) await page.screenshot({ path: join(captureDir, `branch-selection-${theme}-${view.key}.png`), animations: "disabled" });
      if (view.key === "375") {
        expect(await branchCombo.evaluate(node => node.getBoundingClientRect().height)).toBeGreaterThanOrEqual(44);
      }
      await branchCombo.press("Enter");
      const custom = page.getByRole("option", { name: "Other branch…" });
      await expect(custom).toBeInViewport({ ratio: 0.99 });
      const branchMetrics = await measureDialog(page);
      expect(branchMetrics.minRowHeight).toBeGreaterThanOrEqual(44);
      expect(branchMetrics.overflowX, `branches ${theme} ${view.key} page overflow`).toBe(false);
      expect(branchMetrics.dialogOverflowX, `branches ${theme} ${view.key} dialog overflow`).toBe(false);
      if (captureDir) {
        await page.screenshot({ path: join(captureDir, `compare-branches-${theme}-${view.key}.png`), animations: "disabled" });
      }
      await page.keyboard.press("End");
      await expect(custom).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("textbox", {name: "Custom branch for agentsfleet/linkwarden"})).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(configure).toBeFocused();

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

test("filtered pages keep selections visible after clearing search and reject conflicting checkout folders", async ({page, chatProbe}) => {
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", route => {
    const params = new URL(route.request().url()).searchParams;
    const query = params.get("q");
    const second = params.get("cursor") === "100";
    const full_name = query === "tools" ? (second ? "acme/tools" : "acme/tools-ui") : "other/tools";
    return route.fulfill({json: {connected: true, items: [{full_name, private: true, default_branch: "main"}], next_cursor: second ? null : "100"}});
  });
  await page.goto(`${chatProbe}?newFleet=1`);
  await page.getByRole("button", {name: /^Choose repositories/}).click();
  const search = page.getByRole("searchbox");
  await search.fill("tools");
  await expect(page.getByRole("checkbox", {name: "acme/tools-ui"})).toBeVisible();
  await page.getByRole("button", {name: "Load more repositories"}).click();
  const item = page.getByRole("checkbox", {name: "acme/tools", exact: true});
  await item.check();
  await search.clear();
  await expect(item).toBeChecked();
  await page.getByRole("checkbox", {name: "other/tools"}).check();
  await expect(page.getByRole("alert")).toContainText("tools");
  await expect(page.getByRole("button", {name: "Done"})).toBeDisabled();
  await item.uncheck();
  await page.getByRole("button", {name: "Done"}).click();
  await expect(page.getByRole("button", {name: /^Choose repositories/})).toContainText("other/tools");
});

test("repository picker stays anchored through first load, filtering, selection and reopening", async ({page, chatProbe, isMobile}) => {
  const first = Promise.withResolvers<void>();
  const refresh = Promise.withResolvers<void>();
  let requests = 0;
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", async route => {
    await (++requests === 1 ? first : refresh).promise;
    await route.fulfill({json: REPOS});
  });
  await page.goto(`${chatProbe}?newFleet=1`);
  const picker = pickerControls(page, isMobile);
  const {trigger, item, dialog, draft, done, search, capture, geometry} = picker;
  await draft.getByRole("textbox").fill("Review the release");
  await page.evaluate(() => document.fonts.ready);
  await checkTriggerSpace(page);
  const original = await watchComposer(page);
  await expect(trigger).toBeDisabled();
  await expect(dialog).toHaveCount(0);
  await capture("loading");
  await expect(draft).not.toHaveAttribute("data-disappeared", "true");
  first.resolve();
  await trigger.click();
  await expect(search).toBeFocused();
  await expect(done).toBeEnabled();
  const loading = await geometry();
  await search.fill("platform");
  expect(requests).toBe(1);
  await expect(item).toBeVisible();
  await expect(search).toBeFocused();
  expect(await geometry()).toEqual(loading);
  await search.press("Enter");
  await expect(item).toBeFocused();
  await page.keyboard.press("Space");
  await expect(item).toBeChecked();
  await capture("checked");
  await search.fill("not-found");
  await expect(dialog.getByText("No matching repositories.")).toBeVisible();
  await expect(dialog.getByText("1 selected")).toBeVisible();
  expect(await geometry()).toEqual(loading);
  await done.click();
  await expect(trigger).toBeFocused();
  await expect(trigger).toHaveAccessibleName("Choose repositories, selected agentsfleet/platform-images");
  expect(await draft.boundingBox()).toEqual(original);
  await checkReopening(page, picker, refresh.resolve, loading);
  await checkTriggerSpace(page);
  await expect(draft.getByRole("textbox")).toHaveValue("Review the release");
  await expect.poll(() => requests).toBe(4);
});

function pickerControls(page: Page, isMobile: boolean) {
  const trigger = page.getByRole("button", {name: /^Choose repositories/});
  const dialog = page.getByRole("dialog", {name: "Choose repositories"});
  const search = dialog.getByRole("searchbox");
  const done = dialog.getByRole("button", {name: "Done"});
  const draft = page.locator("#fleet-steer-composer");
  const capture = async (stage: string) => {
    if (process.env.CAPTURE_PARITY_DIR) await page.screenshot({
      scale: "css", animations: "disabled", path: join(process.env.CAPTURE_PARITY_DIR, `picker-${isMobile ? "phone" : "desktop"}-${stage}.png`),
    });
  };
  const item = dialog.getByRole("checkbox", {name: "agentsfleet/platform-images"});
  const geometry = async () => Promise.all([dialog, search, done, draft].map(node => node.boundingBox()));
  return {trigger, item, dialog, draft, done, search, capture, geometry, isMobile};
}

async function watchComposer(page: Page) {
  const draft = page.locator("#fleet-steer-composer");
  const original = await draft.boundingBox();
  // An outer Suspense fallback can replace the entire composer for just one frame.
  await draft.evaluate(form => {
    new MutationObserver(() => {
      if (!form.getClientRects().length) form.dataset.disappeared = "true";
    }).observe(document.body, {attributes: true, attributeFilter: ["style"], childList: true, subtree: true});
  });
  return original;
}

type Picker = ReturnType<typeof pickerControls>;
async function checkReopening(page: Page, picker: Picker, resolve: () => void, loading: Awaited<ReturnType<Picker["geometry"]>>) {
  const {trigger, item, dialog, search, capture, geometry} = picker;
  await trigger.press("Enter");
  await expect(search).toHaveValue("");
  await expect(item).toBeChecked();
  expect(await geometry()).toEqual(loading);
  await item.uncheck();
  resolve();
  await expect(dialog.getByRole("checkbox")).toHaveCount(REPOS.items.length);
  await expect(item).not.toBeChecked();
  expect(await geometry()).toEqual(loading);
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  await trigger.press("Space");
  await expect(item).toBeChecked();
  await item.uncheck();
  await dialog.getByRole("button", {name: "Close"}).click();
  await expect(trigger).toBeFocused();
  await trigger.press("Enter");
  await expect(item).toBeChecked();
  const overlay = page.locator('div[data-state="open"]:has(+ [role="dialog"])');
  const position = {x: 4, y: 4};
  if (picker.isMobile) await overlay.tap({position});
  else await overlay.click({position});
  await expect(dialog).toBeHidden();
  await expect(trigger).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", {name: "Configure branches"})).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(trigger).toBeFocused();
  await capture("selected");
}

async function checkTriggerSpace(page: Page) {
  const bar = page.locator('[data-composer-part="repositories"]');
  const clearances = await bar.evaluate(node => {
    const top = node.getBoundingClientRect().top;
    const composer = node.nextElementSibling;
    if (!composer) throw new Error("Missing composer");
    const bottom = composer.getBoundingClientRect().top;
    return [...node.querySelectorAll("button")].map(button => {
      const box = button.getBoundingClientRect();
      return Math.min(box.top - top, bottom - box.bottom);
    });
  });
  expect(Math.min(...clearances)).toBeGreaterThanOrEqual(6);
}
