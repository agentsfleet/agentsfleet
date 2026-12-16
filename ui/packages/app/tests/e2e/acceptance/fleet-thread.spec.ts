/**
 * fleet-thread.spec.ts — the operator's chat surface renders against the
 * durable turn log for an authenticated user.
 *
 * This acceptance surface pins authenticated mount, workspace navigation,
 * the transcript/composer sibling layout, optimistic steer rendering, and
 * the rule that browser requests never carry a client Authorization header.
 * Stream frame handling and reconnect behaviour are covered by the focused
 * registry and turn-stream tests where frame timing is deterministic.
 */
import type { Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { signInAs } from "./fixtures/auth";
import { FIXTURE_KEY } from "./fixtures/constants";
import { getDefaultWorkspaceId, seedFleet, expectFleetActive } from "./fixtures/seed";
import { cleanWorkspaceFleets } from "./fixtures/teardown";
import { openFleetFromSidebar, workspaceHref, workspaceUrlPattern } from "./fixtures/nav";
import { isFleetStreamPathname, SSE_CONTENT_TYPE, sseFrame, streamCorsHeaders } from "./fixtures/sse";
import { auditStream, documentIsMarked, markDocument, streamCount } from "./fixtures/soft-navigation";
import { FRAME_KIND, streamFleetTurnsUrl } from "@/lib/api/turns-types";
import { isSteerMessagesPathname } from "@/lib/api/fleets-types";

const CHAT_LABEL = "Fleet chat";
const COMPOSER_LABEL = "Chat composer";

// One seed prefix per test, declared beside the name generators so the seeder
// and the afterEach sweep share a single literal and can never drift. The
// sweep is not optional hygiene: an unswept row stays in the shared workspace
// long after the run ends.
const THREAD_PREFIX = "thread-spec-";
const REVISIT_PREFIX = "thread-revisit-";
const STEER_PROBE_PREFIX = "steer-probe-";
const LAYOUT_PREFIX = "thread-layout-";
const SEED_PREFIXES = [THREAD_PREFIX, REVISIT_PREFIX, STEER_PROBE_PREFIX, LAYOUT_PREFIX] as const;

// A roomy window and one short enough that a tall draft outgrows the chat.
const LAYOUT_WINDOWS = [
  { width: 1280, height: 800 },
  { width: 1280, height: 360 },
] as const;
const TALL_DRAFT = Array.from({ length: 30 }, (_, line) => `draft line ${line + 1}`).join("\n");
// The textarea stops growing at 12rem or 30% of the window, whichever is
// lower (SteerComposer).
const DRAFT_MAX_PX = 192;
const DRAFT_WINDOW_SHARE = 0.3;
const LAYOUT_TOLERANCE_PX = 1;
// A reply long enough to overflow the chat, so the sticky composer rides over
// real history and the viewport, never a frame box, does the scrolling.
const LONG_REPLY = Array.from({ length: 80 }, (_, line) => `long streamed reply line ${line + 1}`).join("\n");
const LONG_REPLY_ID = "9100000000000-1";
const FUTURE_RUN_OFFSET_MS = 60_000;
const ROUND_TRIP_TIMEOUT_MS = 10_000;
const ONE_OPEN_STREAM = { created: 1, open: 1 };

test.describe("fleet thread surface", () => {
  // Prefix-scoped so parallel workers
  // sharing the regular fixture workspace never delete a sibling's fleet.
  test.afterEach(async () => {
    const ws = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    for (const prefix of SEED_PREFIXES) {
      await cleanWorkspaceFleets(FIXTURE_KEY.regular, ws, prefix);
    }
  });

  test("renders the chat panel + composer for an authenticated user", async ({
    page,
  }) => {
    await signInAs(page, FIXTURE_KEY.regular);

    // Seed a uniquely-named fleet rather than reusing whatever an earlier
    // spec left behind: sibling specs clean the shared workspace from
    // parallel workers, and a borrowed fleet can vanish mid-test.
    const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    const tag = Math.random().toString(36).slice(2, 8);
    const fleet = await seedFleet(FIXTURE_KEY.regular, workspaceId, {
      name: `${THREAD_PREFIX}${tag}`,
    });
    await expectFleetActive(FIXTURE_KEY.regular, workspaceId, fleet.id);

    await page.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`));
    await expect(page).toHaveURL(workspaceUrlPattern(`fleets/${fleet.id}`));

    // The persistent Primary rail keeps the return route reachable beside the conversation.
    await expect(
      page.getByRole("navigation", { name: "Primary" }).locator("summary").filter({hasText: "Your Fleets"}),
    ).toBeVisible();
    await expect(page.getByText(fleet.name, { exact: true }).first()).toBeVisible();

    // The thread card mounts client-side and consumes the shared stream registry.
    // Its accessible label is stable across visual changes.
    const threadCard = page.getByLabel(CHAT_LABEL, { exact: true });
    await expect(threadCard).toBeVisible({ timeout: 10_000 });

    await expect(page.getByRole("navigation", { name: "Fleet sections" })).toHaveCount(0);
    await expect(threadCard.getByRole("link", { name: "Steer" })).toHaveCount(0);

    // The conversation carries role="log" + aria-live=polite.
    const log = threadCard.getByRole("log", { name: /chat/i });
    await expect(log).toBeVisible();

    // The composer always renders and never disables itself — sending does
    // not depend on the live feed or on the fleet being idle.
    const composer = page.getByLabel(COMPOSER_LABEL);
    await expect(composer).toBeVisible();
    const placeholder = composer.getByPlaceholder(/message your fleet/i);
    await expect(placeholder).toBeVisible();
    await expect(placeholder).toBeEnabled();
  });

  test("keeps Send in view and the frame still over a long reply, roomy or short", async ({
    page,
  }) => {
    await signInAs(page, FIXTURE_KEY.regular);
    const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    const fleet = await seedFleet(FIXTURE_KEY.regular, workspaceId, {
      name: `${LAYOUT_PREFIX}${Math.random().toString(36).slice(2, 8)}`,
    });
    await expectFleetActive(FIXTURE_KEY.regular, workspaceId, fleet.id);
    const streamPath = `/live/v1/workspaces/${workspaceId}/fleets/${fleet.id}/turns/stream`;
    const release = Promise.withResolvers<void>();
    let streamRequests = 0;
    await page.route((url) => isFleetStreamPathname(url.pathname, streamPath), async (route) => {
      const cors = streamCorsHeaders(route);
      if (route.request().method() === "OPTIONS") {
        await route.fulfill({ status: 204, headers: cors });
        return;
      }
      streamRequests += 1;
      if (streamRequests > 1) {
        // Hold every reconnect so the run stays exactly as first delivered.
        await release.promise;
        await route.abort();
        return;
      }
      await route.fulfill({
        contentType: SSE_CONTENT_TYPE,
        headers: cors,
        body: [
          sseFrame(FRAME_KIND.TURN_RECEIVED, {
            turn_id: LONG_REPLY_ID, actor: "webhook:layout-probe", created_at: Date.now() + FUTURE_RUN_OFFSET_MS,
          }),
          sseFrame(FRAME_KIND.CHUNK, {
            turn_id: LONG_REPLY_ID, text: LONG_REPLY, text_kind: "answer",
            stream_seq: 0, stream_start: true, stream_contiguous: true,
          }),
        ].join(""),
      });
    });
    try {
      await page.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`));
      await expect(page.getByText("long streamed reply line 80")).toBeAttached();
      const draft = page.getByLabel(COMPOSER_LABEL).getByRole("textbox");
      const root = page.getByTestId("fleet-thread-root");
      // The frame the live reply left, read at the roomy window before any draft.
      let held: number | undefined;

      for (const size of LAYOUT_WINDOWS) {
        // Blur first so the draft takes focus again at this size.
        await draft.blur();
        await page.setViewportSize(size);
        await afterPaint(page);
        const resized = await root.evaluate(readTurn, LONG_REPLY_ID);
        held ??= resized.scrollTop;
        if (size === LAYOUT_WINDOWS[0]) {
          // The reply arrived live, so the view stayed on its turn: the turn's
          // start is in view above the composer.
          expect(resized.turnTop).toBeGreaterThanOrEqual(resized.rootTop - LAYOUT_TOLERANCE_PX);
          expect(resized.turnTop).toBeLessThan(resized.footerTop);
        }
        // fill() never presses Enter, so the draft is typed but never sent.
        await draft.fill(TALL_DRAFT);
        await afterPaint(page);
        const layout = await root.evaluate((root) => {
          const edges = (el: Element) => {
            const { top, bottom, left, right } = el.getBoundingClientRect();
            return { top, bottom, left, right };
          };
          const scrolled: string[] = [];
          for (let el: Element | null = root; el; el = el.parentElement) {
            if (el.scrollTop !== 0) scrolled.push(`${el.tagName}#${el.id}.${el.className}`);
          }
          const viewport = root.querySelector('[role="presentation"]')!;
          return {
            root: edges(root),
            footer: edges(root.querySelector('[data-testid="fleet-chat-footer"]')!),
            send: edges(root.querySelector('button[aria-label="Send"]')!),
            viewportScrollTop: viewport.scrollTop,
            viewportOverflow: viewport.scrollHeight - viewport.clientHeight,
            draftHeight: root.querySelector("textarea")!.getBoundingClientRect().height,
            windowHeight: window.innerHeight,
            windowWidth: window.innerWidth,
            scrolled,
          };
        });
        await test.info().attach(`chat-layout-${size.height}`, {
          contentType: "application/json",
          body: JSON.stringify({ ...layout, resized }),
        });
        // The composer sits on the chat floor; Send is inside the chat frame
        // and the window.
        expect(Math.abs(layout.footer.bottom - layout.root.bottom)).toBeLessThanOrEqual(LAYOUT_TOLERANCE_PX);
        expect(layout.send.top).toBeGreaterThanOrEqual(layout.root.top - LAYOUT_TOLERANCE_PX);
        expect(layout.send.bottom).toBeLessThanOrEqual(layout.root.bottom + LAYOUT_TOLERANCE_PX);
        expect(layout.send.right).toBeLessThanOrEqual(layout.root.right + LAYOUT_TOLERANCE_PX);
        expect(layout.root.bottom).toBeLessThanOrEqual(layout.windowHeight + LAYOUT_TOLERANCE_PX);
        expect(layout.root.right).toBeLessThanOrEqual(layout.windowWidth + LAYOUT_TOLERANCE_PX);
        expect(layout.draftHeight).toBeLessThanOrEqual(
          Math.min(DRAFT_MAX_PX, layout.windowHeight * DRAFT_WINDOW_SHARE) + LAYOUT_TOLERANCE_PX,
        );
        // Only the conversation viewport scrolls; the root and every frame box
        // above it stay put while the reply overflows and the draft grows.
        expect(layout.viewportOverflow).toBeGreaterThan(0);
        expect(layout.scrolled).toEqual([]);
        // Match Claude: neither the live reply, the resize nor the draft moves the frame.
        expect(Math.abs(resized.scrollTop - held)).toBeLessThanOrEqual(LAYOUT_TOLERANCE_PX);
        expect(Math.abs(layout.viewportScrollTop - held)).toBeLessThanOrEqual(LAYOUT_TOLERANCE_PX);
      }
      await draft.fill("");
    } finally {
      release.resolve();
      await page.goto("about:blank");
      await page.unrouteAll({ behavior: "wait" });
    }
  });

  test("fleet thread releases its owned stream on navigation and opens one on return", async ({ page }) => {
    // The private owner disposes its buffers on exit. Returning stays within
    // the document and opens one fresh stream, without leaving an old one live.
    await signInAs(page, FIXTURE_KEY.regular);
    const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    const tag = Math.random().toString(36).slice(2, 8);
    const fleet = await seedFleet(FIXTURE_KEY.regular, workspaceId, {
      name: `${REVISIT_PREFIX}${tag}`,
    });
    await expectFleetActive(FIXTURE_KEY.regular, workspaceId, fleet.id);
    await auditStream(page, streamFleetTurnsUrl(workspaceId, fleet.id));

    await page.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`));
    await expect(page.getByLabel(CHAT_LABEL, { exact: true })).toBeVisible({ timeout: ROUND_TRIP_TIMEOUT_MS });
    await expect.poll(() => streamCount(page), { timeout: ROUND_TRIP_TIMEOUT_MS }).toEqual(ONE_OPEN_STREAM);
    await markDocument(page);

    await page.getByRole("navigation", { name: "Primary" }).getByRole("link", { name: "Secrets", exact: true }).click();
    await expect(page).toHaveURL(workspaceHref(workspaceId, "secrets"));
    await expect.poll(() => streamCount(page)).toEqual({created: 1, open: 0});
    await openFleetFromSidebar(page, workspaceId, fleet.id);
    await expect(page).toHaveURL(workspaceUrlPattern(`fleets/${fleet.id}`));

    await expect(page.getByLabel(CHAT_LABEL, { exact: true })).toBeVisible({ timeout: ROUND_TRIP_TIMEOUT_MS });
    await expect(page.getByLabel(COMPOSER_LABEL)).toBeVisible();
    expect(await documentIsMarked(page)).toBe(true);
    await expect.poll(() => streamCount(page)).toEqual({created: 2, open: 1});
  });

  test("steer submits through direct tenant CORS or same-origin proxy without same-origin Authorization headers", async ({
    page,
  }) => {
    // Same-origin app requests never carry a browser-set Authorization header;
    // canonical dashboard origins may steer directly to agentsfleetd over CORS.
    await signInAs(page, FIXTURE_KEY.regular);
    const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
    const tag = Math.random().toString(36).slice(2, 8);
    const fleet = await seedFleet(FIXTURE_KEY.regular, workspaceId, {
      name: `${STEER_PROBE_PREFIX}${tag}`,
    });
    await expectFleetActive(FIXTURE_KEY.regular, workspaceId, fleet.id);

    const seen: { method: string; url: string; auth: boolean }[] = [];
    page.on("request", (req) => {
      const h = req.headers();
      seen.push({
        method: req.method(),
        url: req.url(),
        auth: Boolean(h["authorization"]),
      });
    });

    await page.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`));
    const appOrigin = new URL(page.url()).origin;
    const apiOrigin = process.env.NEXT_PUBLIC_API_URL ? new URL(process.env.NEXT_PUBLIC_API_URL).origin : appOrigin;
    const threadCard = page.getByLabel(CHAT_LABEL, { exact: true });
    await expect(threadCard).toBeVisible({ timeout: 10_000 });

    const composer = page.getByLabel(COMPOSER_LABEL);
    const textarea = composer.getByPlaceholder(/message your fleet/i);
    await expect(textarea).toBeVisible();
    await textarea.fill("acceptance steer probe");
    await composer.getByRole("button", { name: /send/i }).click();

    // The optimistic row renders the message text immediately, regardless
    // of whether the send ultimately resolves to sent or to failed.
    await expect(threadCard.getByText(/acceptance steer probe/)).toBeVisible({
      timeout: 5_000,
    });

    // The write uses either the direct API message route on canonical origins
    // or the same-origin `/live/v1/...` proxy on non-canonical origins.
    await expect
      .poll(() => seen.filter((r) => {
        if (r.method !== "POST") return false;
        const parsed = new URL(r.url);
        if (!isSteerMessagesPathname(parsed.pathname, workspaceId, fleet.id)) return false;
        return parsed.pathname.startsWith("/live/v1/") ? parsed.origin === appOrigin : parsed.origin === apiOrigin;
      }).length, {
        timeout: 10_000,
      })
      .toBeGreaterThan(0);

    // Load-bearing assertion: zero same-origin requests carried a
    // browser-set Authorization header.
    const authHits = seen
      .filter((r) => r.url.startsWith(appOrigin) && r.auth)
      .map((r) => `${r.method} ${r.url}`);
    expect(authHits, authHits.join("\n")).toEqual([]);
  });
});

// Where a turn starts in the thread's frame: the first row it renders.
function readTurn(root: Element, turnId: string) {
  const viewport = root.querySelector('[role="presentation"]')!;
  const turn = root.querySelector(`[data-message-id="${turnId}"]`)!;
  return {
    scrollTop: viewport.scrollTop,
    turnTop: turn.getBoundingClientRect().top,
    rootTop: root.getBoundingClientRect().top,
    footerTop: root.querySelector('[data-testid="fleet-chat-footer"]')!.getBoundingClientRect().top,
  };
}

async function afterPaint(page: Page): Promise<void> {
  await page.evaluate(() => new Promise<void>((resolve) => {
    requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
  }));
}
