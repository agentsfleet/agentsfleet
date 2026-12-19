import { expect, type Locator, type TestInfo } from "@playwright/test";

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

/** Freeze both renders so a shared CSS change cannot silently move the reference. */
export async function checkFleetScreenshots(design: Locator, dashboard: Locator, name: string) {
  if (process.platform !== "linux") return;
  const options = {animations: "disabled", scale: "css", threshold: 0, maxDiffPixels: 0} as const;
  await expect(design).toHaveScreenshot(name + "-reference.png", options);
  await expect(dashboard).toHaveScreenshot(name + "-dashboard.png", options);
}
