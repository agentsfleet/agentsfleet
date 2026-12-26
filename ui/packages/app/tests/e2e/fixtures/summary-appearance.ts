import {expect, type Locator} from "@playwright/test";

/** Compare the rendered rows in their panel's own coordinates; each page has different chrome. */
async function appearance(scope: Locator, selector: string) {
  return scope.locator(selector).evaluateAll(elements => elements.map(element => {
    const panel = element.closest("aside");
    if (!panel) throw new Error("Missing Summary panel");
    const origin = panel.getBoundingClientRect();
    const banner = panel.querySelector(":scope > :is(.fleet-summary-banner, .summary-banner)");
    const contentTop = banner?.getBoundingClientRect().bottom ?? origin.y;
    const box = element.getBoundingClientRect(), css = getComputedStyle(element);
    const family = css.fontFamily.split(",")[0]!.replaceAll('"', "").replace("Manrope Variable", "Manrope");
    return {
      box: [box.x - origin.x, box.y - contentTop, box.width, box.height].map(Math.round),
      type: [family, css.fontSize, css.lineHeight, css.fontWeight, css.letterSpacing],
      ink: css.color, background: css.backgroundColor,
      border: css.borderTopWidth === "0px" ? null : [css.borderTopWidth, css.borderTopColor],
    };
  }));
}

export async function expectSummaryRows(app: Locator, design: Locator, selectors: readonly (readonly [string, string?])[]) {
  for (const [actual, reference = actual] of selectors) {
    const expected = await appearance(design, reference);
    expect(expected.length, reference).toBeGreaterThan(0);
    await expect.poll(() => appearance(app, actual), {message: actual}).toEqual(expected);
  }
}

export async function expectSummaryFonts(panel: Locator) {
  await panel.evaluate(async element => {
    const family = getComputedStyle(element).fontFamily.split(",")[0]!;
    const fonts = [`500 13px ${family}`, '400 13px "Commit Mono"'];
    for (const font of fonts) {
      const loaded = await document.fonts.load(font, "a");
      if (!loaded.length || loaded.some(face => face.status !== "loaded")) throw new Error(`Missing font: ${font}`);
    }
    const filePathFont = await document.fonts.load('600 12px "Commit Mono"', "a");
    if (!filePathFont.some(face => face.weight === "600")) throw new Error("Missing Commit Mono 600 for file paths");
    await document.fonts.ready;
  });
}

export const changedFileSelectors = [
  ["summary"], ["summary > :first-child"],
  ["li"], ["li > :first-child"], ["li > :nth-child(2)"],
] as const;

export async function expectApprovalAppearance(pending: Locator, sample: Locator) {
  const cue = (panel: Locator) => panel.getByText("Pending", {exact: true});
  for (const [theme, amber, mint] of [
    ["dark", "rgb(223, 182, 152)", "rgb(193, 240, 214)"],
    ["light", "rgb(134, 81, 46)", "rgb(36, 89, 61)"],
  ] as const) {
    for (const surface of [pending.page(), sample.page()]) {
      await surface.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    }
    for (const panel of [pending, sample]) {
      const link = panel.getByRole("link", {name: "Review in chat"});
      await expect(link).toHaveCSS("color", mint);
      await expect(link).toHaveCSS("font-size", "13px");
      await expect(link).toHaveCSS("line-height", "20px");
      await expect(cue(panel)).toHaveCSS("color", amber);
    }
  }
}
