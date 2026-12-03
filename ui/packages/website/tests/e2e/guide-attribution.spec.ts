import { expect, test } from "@playwright/test";

test("the static agent guide attributes a footer click exactly once", async ({ context, page }) => {
  const captured: unknown[] = [];
  await page.exposeFunction("recordGuideEvent", (event: string, properties: unknown) => {
    captured.push({ event, properties });
  });
  await page.addInitScript(() => {
    Object.assign(window, {
      requestIdleCallback: () => 0,
      __UZ_ANALYTICS_CONFIG__: { enabled: true, key: "local-test", host: location.origin },
    });
  });
  await context.route("https://github.com/agentsfleet/agentsfleet", route => route.fulfill({ body: "Project" }));
  await page.goto("/agents");
  // The guide loads its analytics SDK on first interaction when idle prefetch is deferred.
  await page.route("**/*", route => {
    if (route.request().resourceType() !== "script") return route.fallback();
    return route.fulfill({
      contentType: "text/javascript",
      body: "export default { init() {}, capture(event, properties) { window.recordGuideEvent(event, properties); } };",
    });
  });
  await page.getByRole("contentinfo").getByRole("link", { name: "Source on GitHub" }).click();
  await expect.poll(() => captured).toEqual([{
    event: "navigation_clicked",
    properties: { source: "footer_github", surface: "footer", target: "github", path: "/agents" },
  }]);
});
