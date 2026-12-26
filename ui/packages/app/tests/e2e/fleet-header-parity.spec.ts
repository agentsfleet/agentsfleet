import { expect, type Page } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

const mock = new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href;

async function measure(page: Page, theme: string) {
  return page.evaluate(async value => {
    document.documentElement.dataset.theme = value;
    await document.fonts.ready;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const pending = document.getAnimations()
      .filter(animation => Number(animation.effect?.getComputedTiming().endTime) < 1000);
    await Promise.race([
      Promise.allSettled(pending.map(animation => animation.finished)),
      new Promise<void>(resolve => {
        const deadline = performance.now() + 1000;
        const poll = () => {
          if (pending.every(animation => animation.playState !== "running") || performance.now() >= deadline) resolve();
          else requestAnimationFrame(poll);
        };
        requestAnimationFrame(poll);
      }),
    ]);

    // Both surfaces use the same sidebar. Exclude the mock's review toolbar above it.
    function required(selector: string) {
      const node = document.querySelector(selector);
      if (!node) throw new Error("Missing header element " + selector);
      return node;
    }
    const origin = required(".fleet-chat-heading, .topbar").getBoundingClientRect();
    function box(element: Element) {
      const {x, y, width, height} = element.getBoundingClientRect();
      return {x, center: y + height / 2 - origin.top, width, height, color: getComputedStyle(element).color};
    }
    function glyph(selector: string) {
      const svg = document.querySelector<SVGSVGElement>(selector);
      if (!svg?.getClientRects().length) return null;
      return {...box(svg), viewBox: svg.getAttribute("viewBox"),
        paths: Array.from(svg.querySelectorAll("path"), path => {
          const style = getComputedStyle(path);
          return [path.getAttribute("d"), style.fill, style.stroke, style.strokeWidth];
        })};
    }
    const title = required("[data-app-header-title], #page-title");
    const {fontSize, fontWeight, lineHeight} = getComputedStyle(title);
    const name = box(title);
    const stack = glyph("[data-app-header-icon], .fleet-mark svg");
    const menu = required('[aria-label="Fleet actions"]');
    const wordmark = document.querySelector('[aria-label="agentsfleet home"] span');
    return {
      stack, name, text: title.textContent, fontSize, fontWeight, lineHeight,
      stackGap: stack && name.x - stack.x - stack.width,
      menuGap: box(menu).x - name.x - name.width,
      target: box(menu), dots: glyph('[aria-label="Fleet actions"] svg'),
      logo: glyph('[aria-label="agentsfleet home"] svg'),
      wordmark: wordmark?.getClientRects().length ? box(wordmark) : null,
      collapse: glyph('[aria-label="Collapse navigation"] svg'),
      expand: innerWidth >= 768 ? glyph('[aria-label="Expand navigation"] svg') : null,
    };
  }, theme);
}

async function header(page: Page, url: string, width: number) {
  await page.setViewportSize({width, height: 990});
  await page.goto(url);
  const actions = page.getByRole("button", {name: "Fleet actions", exact: true});
  await expect(actions).toBeVisible();
  const samples = [];
  for (const theme of ["dark", "light"]) {
    await page.mouse.move(0, 0);
    const metrics = await measure(page, theme);
    const gap = width > 800 ? 12 : 8;
    const center = metrics.name.center;
    expect(metrics).toMatchObject({
      text: "Restore and verify", fontSize: "13px", fontWeight: "600", lineHeight: "20px",
      stack: width > 680 ? {width: 20, height: 20, center} : null,
      stackGap: width > 680 ? gap : null, menuGap: gap,
      target: {width: width > 680 ? 40 : 44, center}, dots: {width: 16, height: 16, center},
    });
    if (width === 1440) {
      expect(metrics).toMatchObject({logo: {center}, wordmark: {center}, collapse: {width: 20, height: 20, center}});
      await page.getByRole("button", {name: "Collapse navigation"}).hover();
      const hover = await measure(page, theme);
      expect(hover.collapse?.color).toBe(metrics.stack?.color);
      expect(hover.collapse?.width).toBe(20);
      await actions.hover();
      const highlight = actions.locator("span").first();
      await expect(highlight).toHaveCSS("width", "32px");
      await expect(highlight).toHaveCSS("background-color", theme === "dark" ? "rgb(32, 55, 80)" : "rgb(228, 240, 244)");
    }
    if (width < 768) {
      // The phone opens an overlay instead of expanding a desktop sidebar.
      await expect(page.getByRole("button", {name: url === mock ? "Expand navigation" : "Open navigation"})).toBeVisible();
    }
    samples.push(metrics);
  }
  await actions.press("Enter");
  await expect(page.getByRole("menu")).toBeVisible();
  await expect(page.locator('[aria-label="Fleet actions"]')).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("Escape");
  await expect(actions).toBeFocused();
  return samples;
}

for (const density of [1, 2]) {
  test.describe(`Fleet heading at ${density}×`, () => {
    test.use({deviceScaleFactor: density});
    test("the logo, sidebar toggle, stack, name and menu align with human_app", async ({page, chatProbe, isMobile}) => {
      for (const width of isMobile ? [393] : [1440, 900, 768]) {
        const reference = await header(page, mock, width);
        const app = await header(page, chatProbe + "?alignment=1&geometry=1&toolCases=restore", width);
        expect(app, `Fleet heading at ${width}px`).toEqual(reference);
      }
    });
  });
}
