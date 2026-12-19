import { expect, test, type Locator, type TestInfo } from "@playwright/test";

/** Position the card above the sticky composer, which browser viewport checks cannot see. */
export async function captureFleetReceipt(card: Locator, info: TestInfo, name: string): Promise<void> {
  await expect.poll(() => card.evaluate(node => {
    const viewport = node.closest(".fleet-thread-viewport");
    const footer = viewport?.querySelector('[data-testid="fleet-chat-footer"]');
    if (!viewport || !footer) throw new Error("Tool receipt is outside the thread viewport");
    const bounds = node.getBoundingClientRect();
    const top = viewport.getBoundingClientRect().top;
    if (bounds.top >= top && bounds.bottom <= footer.getBoundingClientRect().top - 8) return true;
    // The viewport can restore its anchor while the opened disclosure settles.
    viewport.scrollBy({top: bounds.top - top - 12, behavior: "instant"});
    return false;
  })).toBe(true);
  const path = info.outputPath(`${name}.png`);
  await card.screenshot({path, animations: "disabled", scale: "css"});
  await info.attach(name, {path, contentType: "image/png"});
}

/** Report fixture placement and painted row extents when CI does not retain PNGs. */
async function receiptGeometry(card: Locator) {
  const png = await card.screenshot({animations: "disabled", scale: "css"});
  return card.evaluate(async (node, data) => {
    const image = new Image();
    image.src = data;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Cannot read screenshot pixels");
    ctx.drawImage(image, 0, 0);
    const pixels = new Uint32Array(ctx.getImageData(0, 0, image.width, image.height).data.buffer);
    const rows = [];
    // The first four columns may be the full-height vertical rule.
    for (let y = 0; y < image.height; y += 16) {
      let left = image.width, right = -1, count = 0;
      for (let i = y * image.width; i < Math.min(pixels.length, (y + 16) * image.width); i++) {
        const x = i % image.width;
        if (x < 4 || pixels[i] === pixels[image.width - 2]) continue;
        left = Math.min(left, x);
        right = Math.max(right, x);
        count++;
      }
      if (count) rows.push([y, left, right, count]);
    }
    const {x, y, width, height} = node.getBoundingClientRect();
    return {x, y, width, height, scale: devicePixelRatio, font: getComputedStyle(node).font, rows};
  }, "data:image/png;base64," + png.toString("base64"));
}

/** Freeze both renders so a shared CSS change cannot silently move the reference. */
export async function checkFleetScreenshots(design: Locator, dashboard: Locator, name: string) {
  if (process.platform !== "linux") return;
  const options = {animations: "disabled", scale: "css", threshold: 0, maxDiffPixels: 0} as const;
  for (const [side, card] of [["reference", design], ["dashboard", dashboard]] as const) {
    const filename = `${name}-${side}.png`;
    // Collect both sides and both themes in one failing run.
    const errors = test.info().errors.length;
    await expect.soft(card).toHaveScreenshot(filename, options);
    if (test.info().errors.length > errors) {
      console.error(filename, JSON.stringify(await receiptGeometry(card)));
    }
  }
}
