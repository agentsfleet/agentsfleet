import { expect, type Page } from "@playwright/test";
import { hostedCatalogue } from "@/tests/helpers/hosted-catalogue";
import { test } from "./fixtures/chat-probe";

const apps = ["github", "slack", "linear", "jira", "zoho", "pushover"];

async function palette(page: Page, reference: boolean, providers: string[]) {
  return page.evaluate(({reference, apps, providers}) => {
    const styles = (selector: string) => {
      const element = document.querySelector(selector);
      if (!element) throw new Error("Missing " + selector);
      return getComputedStyle(element);
    };
    const panel = (selector: string) => {
      const css = styles(selector);
      return [css.backgroundColor, css.borderColor, css.borderRadius];
    };
    const icons = [...apps, ...providers].map(id => {
      const row = reference && id.endsWith("-mcp") ? "#mcp-server-" + id.slice(0, -4) : "#app-" + id;
      const css = styles(row + (reference ? " .resource-icon" : ' [data-slot="provider-mark"]'));
      return [id, css.color, css.backgroundColor, css.borderWidth, css.width, css.height];
    });
    return {
      apps: panel(reference ? ".app-tiles" : "[data-dashboard-panel]:has(#app-github)"),
      servers: panel(reference ? "#mcp-server-list" : "#mcp-servers [data-dashboard-panel]"),
      icons,
    };
  }, {reference, apps, providers});
}

for (const theme of ["dark", "light"] as const) {
  test(`Apps & tools matches panel and service colors in ${theme}`, async ({page, chatProbe, isMobile}) => {
    await page.emulateMedia({reducedMotion: "reduce"});
    const expected = new Map<number, Awaited<ReturnType<typeof palette>>>();
    let highlight = "";
    let providers: string[] = [];
    for (const reference of [true, false]) {
      await page.goto(reference ? new URL("../../../../../docs/human_app.html#connections", import.meta.url).href
        : chatProbe + "?resourcePages=1&resource=integrations&hosted=available&directory=1");
      const signIn = page.getByRole("button", {name: "Sign in to Notion"});
      await expect(signIn).toBeVisible();
      await page.evaluate(async theme => {
        document.documentElement.dataset.theme = theme;
        await document.fonts.ready;
        await Promise.all(document.getAnimations().filter(a => a instanceof CSSTransition).map(a => a.finished));
      }, theme);
      if (reference) {
        // An app added to the list since the reference was drawn has no color there to compare with.
        const drawn = await page.locator("#mcp-server-list .mcp-server").evaluateAll(rows => rows.map(row => row.id));
        providers = hostedCatalogue.map(entry => entry.id).filter(id => drawn.includes("mcp-server-" + id.replace(/-mcp$/, "")));
      }
      for (const width of isMobile ? [320, 390] : [1440]) {
        await page.setViewportSize({width, height: isMobile ? 844 : 900});
        const colors = await palette(page, reference, providers);
        if (reference) expected.set(width, colors);
        else expect(colors).toEqual(expected.get(width));
      }
      const row = page.getByRole("listitem", {name: "Notion", exact: true});
      await signIn.focus();
      if (reference) {
        highlight = await row.evaluate(el => getComputedStyle(el).backgroundColor);
        expect(highlight).not.toEqual(expected.get(isMobile ? 390 : 1440)?.servers[0]);
        expect(highlight).not.toBe("rgba(0, 0, 0, 0)");
      }
      await expect(row).toHaveCSS("background-color", highlight);
      if (!isMobile) {
        await signIn.blur();
        await row.hover();
        await expect(row).toHaveCSS("background-color", highlight);
        await page.mouse.move(0, 0);
      }
    }
  });
}
