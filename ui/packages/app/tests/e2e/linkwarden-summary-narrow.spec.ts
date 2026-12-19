import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";

test("Linkwarden Summary title and return action match the narrow reference", async ({page, chatProbe, isMobile}) => {
  const reference = await page.context().newPage();
  const size = {width: isMobile ? 393 : 768, height: 900};
  await Promise.all([page, reference].map(surface => surface.setViewportSize(size)));
  await Promise.all([
    page.goto(chatProbe + "?alignment=1&geometry=1&toolCases=linkwarden"),
    reference.goto(new URL("../../../../../docs/human_app.html#linkwarden-restore", import.meta.url).href),
  ]);
  const banner = page.locator(".fleet-summary-banner");
  const mock = reference.locator(".summary-stack .summary-banner");
  await Promise.all([banner, mock].map(panel => panel.evaluate(async () => {await document.fonts.ready;})));
  for (const theme of ["dark", "light"]) {
    for (const surface of [page, reference]) await surface.evaluate(value => document.documentElement.dataset.theme = value, theme);
    if (isMobile) {
      const color = await reference.locator(".summary-stack").evaluate(node => getComputedStyle(node).backgroundColor);
      await expect(page.locator(".fleet-summary")).toHaveCSS("background-color", color);
    }
    for (const label of isMobile ? ["Summary", "Back to chat"] : ["Summary"]) {
      const appearance = (panel: typeof banner) => panel.getByText(label, {exact: true}).evaluate(node => {
        const style = getComputedStyle(node), range = document.createRange();
        range.selectNodeContents(node);
        const bounds = range.getBoundingClientRect();
        const bannerEl = node.closest(".fleet-summary-banner, .summary-banner");
        if (!bannerEl) throw new Error("Missing summary banner ancestor");
        const origin = bannerEl.getBoundingClientRect();
        return [bounds.x - origin.x, bounds.y - origin.y, bounds.width, bounds.height,
          style.fontSize, style.fontWeight, style.letterSpacing, style.lineHeight, style.color];
      });
      await expect.poll(() => appearance(banner)).toEqual(await appearance(mock));
    }
  }
  await reference.close();
});
