import { expect, type Locator } from "@playwright/test";
import { catalogToolCases } from "../../../../../tests/fixtures/fleet-tool-cases";
import { test } from "./fixtures/chat-probe";

const catalog = catalogToolCases.map(tool => tool.name).sort();
const designUrl = new URL("../../../../../docs/human_app.html#linkwarden-tools", import.meta.url).href;

// Batch by state. All geometry and content reads happen after the theme transition.
async function measure(rows: Locator, theme: string) {
  await rows.page().evaluate(async mode => {
    document.documentElement.dataset.theme = mode;
    await document.fonts.ready;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    await Promise.allSettled(document.getAnimations()
      .filter(animation => Number(animation.effect?.getComputedTiming().endTime) < 1500)
      .map(animation => animation.finished));
  }, theme);
  const [geometry, details] = await Promise.all([measureGeometry(rows), measureContent(rows)]);
  const byName = new Map(details.map(item => [item.name, item]));
  return geometry.map(row => {
    const content = byName.get(row.name);
    if (!content) throw new Error("Missing content for " + row.name);
    return {...row, ...content};
  });
}

function measureGeometry(rows: Locator) {
  return rows.evaluateAll(elements => {
    function glyph(svg: SVGSVGElement | undefined, button: DOMRect, right: boolean) {
      const matrix = svg?.getScreenCTM();
      if (!svg || !matrix) throw new Error("Missing tool icon or chevron");
      const rect = svg.getBoundingClientRect();
      const box = svg.getBBox();
      const view = svg.viewBox.baseVal;
      const {filter, opacity, color} = getComputedStyle(svg);
      return {
        width: rect.width, height: rect.height, color, filter, opacity,
        edge: right ? button.right - rect.right : rect.left - button.left,
        center: (rect.top + rect.bottom - button.top - button.bottom) / 2,
        angle: Math.abs(Math.round(Math.atan2(matrix.b, matrix.a) * 180 / Math.PI)),
        paths: Array.from(svg.querySelectorAll("path"), path => path.getAttribute("d")),
        viewBox: [view.x, view.y, view.width, view.height],
        clipped: box.x < view.x - 0.01 || box.y < view.y - 0.01 ||
          box.x + box.width > view.x + view.width + 0.01 || box.y + box.height > view.y + view.height + 0.01,
      };
    }

    return elements.map(row => {
      const name = row.getAttribute("data-tool") ?? row.id.replace("tool-case-", "");
      const toggle = row.querySelector(":scope > summary") ?? row.querySelector("button");
      if (!toggle) throw new Error("Missing disclosure for " + name);
      const button = toggle.getBoundingClientRect();
      const icons = Array.from(toggle.querySelectorAll("svg")).filter(svg => svg.getClientRects().length);
      const {width, height} = row.getBoundingClientRect();
      return {
        name, width, height,
        overflow: row.scrollWidth > row.clientWidth + 1,
        expanded: row instanceof HTMLDetailsElement ? row.open : toggle.getAttribute("aria-expanded") === "true",
        icon: glyph(icons[0], button, false), chevron: glyph(icons.at(-1), button, true),
        panels: row.querySelectorAll("[data-dashboard-panel],.chat-log").length,
      };
    }).sort((a,b) => a.name.localeCompare(b.name));
  });
}

function measureContent(rows: Locator) {
  return rows.evaluateAll(elements => {
    function content(row: Element) {
      const words = [];
      const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) {
        const text = walker.currentNode.textContent?.trim();
        const parent = walker.currentNode.parentElement;
        if (!text || !parent || parent.closest(".sr-only,[hidden],script,style,svg")) continue;
        if (text === "└" && parent.getAttribute("aria-hidden") === "true") continue;
        // Chromium can return text bounds for content hidden inside a closed disclosure.
        const folded = parent.closest("details:not([open])");
        if (folded && !folded.querySelector(":scope > summary")?.contains(parent)) continue;
        const range = document.createRange();
        range.selectNodeContents(walker.currentNode);
        if (range.getClientRects().length && getComputedStyle(parent).visibility === "visible") words.push(text);
      }
      return words.join(" ").replace(/\s+/g, " ").replace(/([+−]) (?=\d)/g, "$1");
    }

    function disclosures(row: Element, toggle: Element) {
      const controls = [];
      for (const control of row.querySelectorAll<HTMLElement>("summary,button[aria-expanded]")) {
        if (control === toggle || !control.getClientRects().length) continue;
        const folded = control.closest("details:not([open])");
        if (folded && !folded.querySelector(":scope > summary")?.contains(control)) continue;
        const label = control.getAttribute("aria-label") || control.innerText.trim();
        const arrow = control.querySelector<SVGSVGElement>(":scope > svg:last-child,:scope > i:last-child > svg");
        const matrix = arrow?.getScreenCTM();
        const open = control.parentElement instanceof HTMLDetailsElement ?
          control.parentElement.open : control.getAttribute("aria-expanded") === "true";
        const inset = arrow && Math.round(control.getBoundingClientRect().right - arrow.getBoundingClientRect().right);
        if (!matrix || inset === null || inset < 0 || inset > 12 || (matrix.a < 0) !== open) {
          throw new Error("Expected a right-aligned disclosure chevron for " + label);
        }
        controls.push({label, open, inset});
      }
      return controls;
    }

    return elements.map(row => {
      const name = row.getAttribute("data-tool") ?? row.id.replace("tool-case-", "");
      const toggle = row.querySelector(":scope > summary") ?? row.querySelector("button");
      if (!toggle) throw new Error("Missing disclosure for " + name);
      return {name, text: content(row), disclosures: disclosures(row, toggle)};
    });
  });
}

for (const density of [1, 2]) {
  test.describe(`Fleet at ${density}×`, () => {
    test.use({deviceScaleFactor: density, reducedMotion: "reduce"});
    test("the complete tool catalog matches human_app in both themes and disclosure states", async ({page, chatProbe, isMobile}) => {
      const viewport = {width: isMobile ? 393 : 1440, height: 1100};
      await page.setViewportSize(viewport);
      const reference = await page.context().newPage();
      await reference.setViewportSize(viewport);
      await Promise.all([reference.goto(designUrl), page.goto(chatProbe + "?alignment=1&toolCases=catalog")]);
      const chat = page.getByRole("log", {name: "Chat"});
      await chat.getByRole("button", {name: /^Tool activity:/}).click();
      const actual = chat.locator("li[data-tool]");
      const design = reference.locator('details[id^="tool-case-"]');
      for (const rows of [actual, design]) {
        await expect(rows).toHaveCount(catalog.length);
        expect(await rows.page().evaluate(() => devicePixelRatio)).toBe(density);
        await rows.page().mouse.move(0, 0);
      }
      await design.evaluateAll(rows => {
        for (const row of rows) {
          const group = row.parentElement?.closest("details");
          if (group && !group.open) group.querySelector<HTMLElement>(":scope > summary")?.click();
        }
      });
      for (const expanded of [false, true]) {
        if (expanded) {
          for (const rows of [actual, design]) await rows.evaluateAll(elements => {
            for (const row of elements) (row.querySelector<HTMLElement>(":scope > summary") ?? row.querySelector("button"))?.click();
          });
        }
        for (const theme of ["dark", "light"]) {
          const [rendered, samples] = await Promise.all([measure(actual, theme), measure(design, theme)]);
          compareRows(rendered, samples, theme, expanded);
        }
      }
      await reference.close();
    });
  });
}

type Measurements = Awaited<ReturnType<typeof measure>>;
function compareRows(rendered: Measurements, samples: Measurements, theme: string, expanded: boolean) {
  for (const batch of [rendered, samples]) expect(batch.map(row => row.name).sort()).toEqual(catalog);
  for (const [index, sample] of samples.entries()) {
    const {width, height, ...expected} = sample;
    const match = rendered[index];
    if (!match) throw new Error("Missing tool row " + sample.name);
    const {width: w, height: h, ...observed} = match;
    const label = [sample.name, theme, expanded ? "open" : "closed"].join(" ");
    const shape = {opacity: "1", filter: "none", clipped: false, center: 0, edge: 0};
    expect.soft(observed, label).toMatchObject({
      expanded, overflow: false,
      icon: {...shape, width: 18, height: 18, angle: 0},
      chevron: {...shape, width: 12, height: 12, angle: expanded ? 180 : 0},
    });
    expect.soft(observed, label).toEqual(expected);
    // The two columns can round fractional line heights to adjacent CSS pixels.
    expect.soft(Math.max(Math.abs(width - w), Math.abs(height - h)), label).toBeLessThanOrEqual(1);
  }
}
