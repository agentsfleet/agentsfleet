import * as crypto from "node:crypto";
import { expect, type Page, test } from "@playwright/test";
import { signInAs } from "./fixtures/auth";
import { getDefaultWorkspaceId, seedFleet } from "./fixtures/seed";
import {
  gotoWorkspace,
  openSettingsDestination,
  openWorkspaceMenu,
  openFleetFromSidebar,
  workspaceEntryPattern,
} from "./fixtures/nav";
import { cleanWorkspaceFleets } from "./fixtures/teardown";
import { FIXTURE_KEY, NEW_FLEET_COPY } from "./fixtures/constants";
import {
  installPaintBoundaryAudit,
  readBlankFrameEvidence,
  readBlankFrames,
} from "./fixtures/blank-frame-audit";

const ROUTE_TIMEOUT_MS = 10_000;
const LOADING_LABEL = "Loading…";
const STREAM_PREFIX = `dashboard-fluidity-${crypto.randomBytes(4).toString("hex")}`;

// Wait for the conversation or an empty workspace's New fleet after the entry redirect.
async function expectFleetsRouteLoaded(page: Page): Promise<void> {
  await expect(page.getByLabel("Fleet chat", {exact: true}).or(
    page.getByRole("form", {name: NEW_FLEET_COPY.composer, exact: true}),
  ).filter({visible: true})).toBeVisible({ timeout: ROUTE_TIMEOUT_MS });
}

async function installBlankFrameAudit(page: Page): Promise<void> {
  await expectFleetsRouteLoaded(page);
  await expectShellLoadingFallback(page);
  await page.evaluate(installPaintBoundaryAudit);
}

async function expectShellLoadingFallback(page: Page): Promise<void> {
  const fallback = page.getByTestId("shell-route-loading");
  await expect(fallback).toBeHidden();
  // Probe the empty slot and restore it in one browser task. Yielding with
  // React-owned nodes detached lets hydration or a live update remove them
  // a second time, crashing React and turning the next link into a reload.
  const emptySlot = await fallback.evaluate((element) => {
    const container = element.parentElement;
    if (!container) throw new Error("shell route container is missing");
    const nodes = Array.from(container.childNodes).filter((node) => node !== element);
    const isVisible = (node: Element | null): boolean => {
      if (!node || node.closest('[aria-hidden="true"]')) return false;
      const box = node.getBoundingClientRect();
      return node.checkVisibility({ visibilityProperty: true }) && box.width > 0 && box.height > 0;
    };
    try {
      for (const node of nodes) container.removeChild(node);
      const status = element.querySelector('[role="status"]');
      return {
        visible: isVisible(element),
        statusVisible: isVisible(status),
        text: element.textContent,
        mainText: element.closest("main")?.innerText,
      };
    } finally {
      for (const node of nodes) container.insertBefore(node, element);
    }
  });
  expect(emptySlot.visible).toBe(true);
  expect(emptySlot.statusVisible).toBe(true);
  expect(emptySlot.text).toBe(LOADING_LABEL);
  expect(emptySlot.mainText).toContain(LOADING_LABEL);
  await expect(fallback).toBeHidden();
  await expectFleetsRouteLoaded(page);
}

async function blankFrameCount(page: Page): Promise<number> {
  try {
    return await page.evaluate(readBlankFrames);
  } finally {
    const evidence = await page.evaluate(readBlankFrameEvidence);
    if (evidence.blankFrames > 0) {
      await test.info().attach("dashboard-blank-frame-evidence", {
        contentType: "application/json",
        body: JSON.stringify(evidence),
      });
    }
  }
}

test.describe("authenticated dashboard fluidity", () => {
  let streamWorkspaceId: string | null = null;

  test.afterEach(async () => {
    if (!streamWorkspaceId) return;
    await cleanWorkspaceFleets(
      FIXTURE_KEY.regular,
      streamWorkspaceId,
      STREAM_PREFIX,
    );
    streamWorkspaceId = null;
  });

  test("New fleet opens its composer while the fleet list is loading", async ({page}, info) => {
    const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    await signInAs(page, FIXTURE_KEY.regular);
    await page.addInitScript(() => {
      const observer = new MutationObserver(() => {
        if (!document.querySelector('textarea[aria-label="What would you like your fleet to do?"]:enabled')) return;
        performance.mark("new-fleet-composer-ready");
        observer.disconnect();
      });
      observer.observe(document, {subtree: true, childList: true, attributes: true, attributeFilter: ["disabled"]});
    });
    const path = `**/live/v1/workspaces/${workspaceId}/fleets?*`;
    const release = Promise.withResolvers<void>();
    let sidebarRequested = false;
    await page.route(path, async route => {
      sidebarRequested = true;
      await release.promise;
      await route.continue();
    });
    try {
      await page.goto(`/w/${workspaceId}/fleets/new`, {waitUntil: "domcontentloaded"});
      await expect.poll(() => sidebarRequested, {timeout: ROUTE_TIMEOUT_MS}).toBe(true);
      const composer = page.getByRole("textbox", {name: "What would you like your fleet to do?"});
      const loadingFleets = page.getByText("Loading fleets…", {exact: true});
      await expect(loadingFleets).toBeVisible();
      await expect(composer).toBeEnabled({timeout: ROUTE_TIMEOUT_MS});
      await composer.fill("Review the release checklist.");
      const timing = await page.evaluate(() => {
        const ready = performance.getEntriesByName("new-fleet-composer-ready")[0]?.startTime;
        const models = performance.getEntriesByType("resource").find((entry): entry is PerformanceResourceTiming => {
          const path = new URL(entry.name).pathname;
          return entry instanceof PerformanceResourceTiming && path.startsWith("/live/v1/workspaces/") && path.endsWith("/models");
        });
        return {composerReadyMs: ready, afterModelResponseMs: ready !== undefined && models ? ready - models.responseEnd : undefined};
      });
      expect(timing.composerReadyMs).toEqual(expect.any(Number));
      await info.attach("new-fleet-composer-performance", {contentType: "application/json", body: JSON.stringify({
        ...timing,
        sidebarRequested,
        sidebarResponseHeld: true,
      })});
      release.resolve();
      await expect(loadingFleets).toBeHidden({timeout: ROUTE_TIMEOUT_MS});
      await expect(composer).toHaveValue("Review the release checklist.");
    } finally {
      release.resolve();
      await page.unroute(path);
    }
  });

  test(
    "test_shell_navigation_and_workspace_creation_survive_boundary_split",
    async ({ page }) => {
      const pageErrors: string[] = [];
      page.on("pageerror", (error) => pageErrors.push(error.message));
      await signInAs(page, FIXTURE_KEY.regular);
      const workspaceId = await gotoWorkspace(page, FIXTURE_KEY.regular, "fleets");
      await expectFleetsRouteLoaded(page);
      await installBlankFrameAudit(page);

      await openSettingsDestination(page, "Security");
      await expect(page).toHaveURL(/\/settings\/security(?:\?|$)/, {
        timeout: ROUTE_TIMEOUT_MS,
      });
      await expect(page.getByRole("heading", { name: "Security", exact: true })).toBeVisible();

      const switcher = page.getByTestId("workspace-switcher");
      await openWorkspaceMenu(page);
      await page.getByTestId("workspace-new").click();
      let createDialog = page.getByRole("dialog", {
        name: "Create workspace",
      });
      await expect(createDialog).toBeVisible();
      await createDialog.getByLabel("Name").fill("not-submitted");
      await createDialog.getByRole("button", { name: "Cancel" }).click();
      await expect(createDialog).toBeHidden();
      await expect(switcher).toBeFocused();

      await openWorkspaceMenu(page);
      await page.getByTestId("workspace-new").click();
      createDialog = page.getByRole("dialog", { name: "Create workspace" });
      await expect(createDialog.getByLabel("Name")).toHaveValue("");
      await createDialog.getByRole("button", { name: "Cancel" }).click();

      await page.setViewportSize({ width: 390, height: 844 });
      const mobileNavigation = page.getByRole("navigation", {name: "Primary", exact: true});
      await expect(mobileNavigation).toBeVisible();
      // Cancel handed focus back to the switcher, and a focused trigger shows
      // its tooltip; at this width it covers Open navigation. Escape dismisses it.
      await page.keyboard.press("Escape");
      await expect(page.getByRole("tooltip")).toHaveCount(0);
      await mobileNavigation.getByRole("button", {name: "Open navigation", exact: true}).click();
      const expanded = page.getByRole("navigation", {name: "Expanded navigation"});
      await expect(expanded.locator("summary").filter({hasText: "Your Fleets"})).toBeVisible();
      await expanded.getByRole("link", {name: "New fleet", exact: true}).click();
      await expect(page).toHaveURL(workspaceEntryPattern(workspaceId), {
        timeout: ROUTE_TIMEOUT_MS,
      });
      await expect(mobileNavigation).toBeVisible();
      await expect(page.locator("main")).toBeVisible();
      expect(pageErrors).toEqual([]);
      expect(await blankFrameCount(page)).toBe(0);
    },
  );

  test(
    "test_inner_navigation_preserves_content_and_prefetch",
    async ({ page }) => {
      const prefetchedRoutes: string[] = [];
      page.on("request", (request) => {
        if (request.headers()["next-router-prefetch"] === "1") {
          prefetchedRoutes.push(request.url());
        }
      });

      await signInAs(page, FIXTURE_KEY.regular);
      await gotoWorkspace(page, FIXTURE_KEY.regular, "fleets");
      await expectFleetsRouteLoaded(page);
      await page.getByRole("button", { name: /^Workspace and account menu(?::|$)/ }).click();
      await page.getByRole("menuitem", { name: "Models", exact: true }).hover();
      await expect.poll(
        () =>
          prefetchedRoutes.some((url) => url.includes("/settings/models")),
        { timeout: ROUTE_TIMEOUT_MS },
      ).toBe(true);
      await page.keyboard.press("Escape");
      await expect(page.getByRole("menu")).toBeHidden();
      await installBlankFrameAudit(page);

      await openSettingsDestination(page, "Models");
      await openSettingsDestination(page, "Security");
      await expect(page).toHaveURL(/\/settings\/security(?:\?|$)/, {
        timeout: ROUTE_TIMEOUT_MS,
      });
      await expect(page.getByRole("heading", { name: "Security", exact: true })).toBeVisible();
      expect(await blankFrameCount(page)).toBe(0);
    },
  );

  test(
    "test_navigation_does_not_duplicate_live_subscriptions",
    async ({ page }) => {
      await page.addInitScript(() => {
        const NativeEventSource = window.EventSource;
        const audit = { active: 0, created: 0, maximum: 0 };
        class AuditedEventSource extends NativeEventSource {
          private auditClosed = false;

          constructor(url: string | URL, options?: EventSourceInit) {
            super(url, options);
            audit.active += 1;
            audit.created += 1;
            audit.maximum = Math.max(audit.maximum, audit.active);
          }

          close() {
            if (!this.auditClosed) {
              this.auditClosed = true;
              audit.active -= 1;
            }
            super.close();
          }
        }
        window.EventSource = AuditedEventSource;
        Reflect.set(window, "__streamAudit", audit);
      });
      await page.addInitScript(() => {
        const realFetch = window.fetch.bind(window);
        const auditedFetch = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
          const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
          const pathname = new URL(rawUrl, window.location.href).pathname;
          const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
          const audit: unknown = Reflect.get(window, "__streamAudit");
          const valid = method === "GET" && pathname.endsWith("/turns/stream")
            && typeof audit === "object" && audit !== null && "active" in audit && "created" in audit && "maximum" in audit;
          if (!valid) return realFetch(input, init);
          const counters = audit as { active: number; created: number; maximum: number };
          let open = true;
          counters.active += 1;
          counters.created += 1;
          counters.maximum = Math.max(counters.maximum, counters.active);
          const close = (): void => { if (open) { open = false; counters.active -= 1; } };
          init?.signal?.addEventListener("abort", close, { once: true });
          return realFetch(input, init).then(
            (res) => { if (!res.ok) close(); return res; },
            (err: unknown) => { close(); throw err; },
          );
        };
        window.fetch = Object.assign(auditedFetch, realFetch);
      });

      streamWorkspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
      const fleet = await seedFleet(FIXTURE_KEY.regular, streamWorkspaceId, {
        name: `${STREAM_PREFIX}-one`,
      });
      await signInAs(page, FIXTURE_KEY.regular);
      await page.goto(`/w/${streamWorkspaceId}/fleets/${fleet.id}`);
      await expect.poll(
        () =>
          page.evaluate(
            () =>
              (window as typeof window & {
                __streamAudit?: { created: number };
              }).__streamAudit?.created ?? 0,
          ),
        { timeout: ROUTE_TIMEOUT_MS },
      ).toBeGreaterThan(0);

      await openSettingsDestination(page, "Security");
      await expect(page).toHaveURL(/\/settings\/security(?:\?|$)/);
      await expect.poll(() => page.evaluate(() =>
        (window as typeof window & {__streamAudit?: {active: number}}).__streamAudit?.active ?? 0,
      )).toBe(0);
      await openFleetFromSidebar(page, streamWorkspaceId, fleet.id);

      const audit = await page.evaluate(
        () =>
          (window as typeof window & {
            __streamAudit?: {
              active: number;
              created: number;
              maximum: number;
            };
          }).__streamAudit,
      );
      expect(audit?.created).toBeGreaterThan(0);
      expect(audit?.active).toBeLessThanOrEqual(1);
      expect(audit?.maximum).toBeLessThanOrEqual(1);
      expect(
        await page.evaluate(
          () => performance.getEntriesByType("navigation").length,
        ),
      ).toBe(1);
    },
  );
});
