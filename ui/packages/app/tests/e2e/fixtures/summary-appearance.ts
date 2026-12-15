import {expect, type Locator} from "@playwright/test";

/** Compare the rendered rows in their panel's own coordinates; each page has different chrome. */
async function appearance(scope: Locator, selector: string) {
  return scope.locator(selector).evaluateAll(elements => elements.map(element => {
    const panel = element.closest("aside");
    if (!panel) throw new Error("Missing Summary panel");
    const origin = panel.getBoundingClientRect();
    // The prototype places the landscape above the aside. Compare rows from the same content origin.
    const landscape = panel.querySelector(":scope > .fleet-summary-banner")?.getBoundingClientRect().height ?? 0;
    const box = element.getBoundingClientRect(), css = getComputedStyle(element);
    const family = css.fontFamily.split(",")[0]!.replaceAll('"', "").replace("Manrope Variable", "Manrope");
    return {
      box: [box.x - origin.x, box.y - origin.y - landscape, box.width, box.height].map(Math.round),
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
    await document.fonts.ready;
  });
}

export const changedFileSelectors = [
  ["h2"],
  ["li"], ["li > :first-child"], ["li > :nth-child(2)"], ["li > :nth-child(3)"],
] as const;
