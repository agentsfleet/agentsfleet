import { expect, type Page } from "@playwright/test";
import { SUMMARY_PREVIEW_MAX_ROWS } from "@/components/domain/shared/summary/SummaryPreview";

/** The Sources panel also links to repository setup. Only compare the evidence under Files and links. */
export async function expectWebSources(page: Page, expected: ReadonlyMap<string, string>, timeout?: number) {
  const sources = page.getByRole("region", { name: "Sources", exact: true });
  const filesAndLinks = sources.locator("details", { has: page.locator("summary", { hasText: "Files and links" }) });
  await expect(filesAndLinks).toBeVisible({ timeout });
  if ((await filesAndLinks.getAttribute("open")) === null) {
    await filesAndLinks.locator(":scope > summary").click();
  }
  if (expected.size > SUMMARY_PREVIEW_MAX_ROWS) {
    const preview = filesAndLinks.getByRole("region", { name: "Web sources", exact: true });
    await expect(preview.getByRole("listitem")).toHaveCount(SUMMARY_PREVIEW_MAX_ROWS, { timeout });
    await filesAndLinks.getByRole("button", { name: `View all ${expected.size} sources`, exact: true }).click();
  }
  const links = filesAndLinks.getByRole("link");
  await expect(links).toHaveCount(expected.size, { timeout });
  const actual = await links.evaluateAll(elements =>
    elements.map(link => [link.getAttribute("href"), link.textContent?.trim()]));
  const pairs = Array.from(expected, ([url, label]) => [new URL(url).href, label]);
  expect(actual).toEqual(pairs);
}
