import { expect, type Locator, type TestInfo } from "@playwright/test";

/** Position the card above the sticky composer, which browser viewport checks cannot see. */
export async function captureFleetReceipt(card: Locator, info: TestInfo, name: string): Promise<void> {
  await card.evaluate(node => {
    const viewport = node.closest(".fleet-thread-viewport");
    if (!viewport) throw new Error("Tool receipt is outside the thread viewport");
    viewport.scrollBy({top: node.getBoundingClientRect().top - viewport.getBoundingClientRect().top - 12, behavior: "instant"});
  });
  await expect.poll(() => card.evaluate(node => {
    const footer = node.closest(".fleet-thread-viewport")?.querySelector('[data-testid="fleet-chat-footer"]');
    return footer !== undefined && footer !== null && node.getBoundingClientRect().bottom <= footer.getBoundingClientRect().top - 8;
  })).toBe(true);
  const path = info.outputPath(`${name}.png`);
  await card.screenshot({path, animations: "disabled", scale: "css"});
  await info.attach(name, {path, contentType: "image/png"});
}
