import type {Page} from "@playwright/test";
import {chromium} from "@playwright/test";
import {FIXED_TIME, type Colors, type Theme} from "./model";
import {DOCUMENT, load, mount, openSection, visit} from "./reference";

export type PageCase = {route: string; title: string};
export type PageFleet = {
  name: string;
  home: string;
  sections: {name: string; walkthrough: boolean; cases: PageCase[]}[];
  /** Hash links in the fleet's Summary, by route. */
  links: PageCase[];
};
/** What a person finds on the reference page: every sidebar fleet, what it shows, and the page's own status colors. */
export type PageMap = {fleets: PageFleet[]; colors: Record<Theme, Colors>};

/** Reads the page as it is now. Nothing about its contents is stored in this skill. */
export async function readPage(file: string): Promise<PageMap> {
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({viewport: {width: 1440, height: 900}, reducedMotion: "reduce", serviceWorkers: "block"});
    page.setDefaultTimeout(5000);
    await page.clock.setFixedTime(new Date(FIXED_TIME));
    await mount(page, file);
    await load(page, DOCUMENT + "#empty", "dark");
    const fleets: PageFleet[] = [];
    for (const fleet of await sidebar(page)) fleets.push({...fleet, ...(await contents(page, fleet))});
    return {fleets, colors: {dark: await colors(page, "dark"), light: await colors(page, "light")}};
  } finally {
    await browser.close();
  }
}

async function sidebar(page: Page) {
  const list = page.locator("#workspace-fleets");
  if (!(await list.isVisible())) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  return list.locator("a").evaluateAll((nodes) =>
    nodes.map((node) => ({name: node.textContent?.trim() ?? "", home: node.getAttribute("href")?.slice(1) ?? ""})));
}

async function contents(page: Page, fleet: {name: string; home: string}) {
  await visit(page, fleet);
  const sections: PageFleet["sections"] = [];
  const groups = page.locator("#transcript .fleet-example-group");
  for (let i = 0; i < (await groups.count()); i++) sections.push({...(await openSection(groups.nth(i))), walkthrough: false});
  sections.push(...(await page.locator("#transcript .audit-chapter").evaluateAll((nodes) =>
    nodes.map((node) => ({
      name: node.querySelector("h2")?.textContent?.trim() ?? "",
      walkthrough: true,
      cases: [...node.querySelectorAll(".audit-turn")].map((turn) => ({
        route: turn.getAttribute("data-embedded-case") ?? "",
        title: turn.querySelector(":scope > h3")?.textContent ?? "",
      })),
    })))));
  const links = await page.locator('.summary a[href^="#"]').evaluateAll((nodes) =>
    nodes.map((node) => ({route: node.getAttribute("href")?.slice(1) ?? "", title: node.textContent?.trim() ?? ""})));
  return {sections, links};
}

async function colors(page: Page, theme: Theme): Promise<Colors> {
  return page.evaluate((name) => {
    document.documentElement.dataset.theme = name;
    const swatch = document.body.appendChild(document.createElement("span"));
    const read = (token: string) => {
      if (!getComputedStyle(swatch).getPropertyValue(token)) throw new Error(`The page has no ${token} color`);
      swatch.style.color = `var(${token})`;
      return getComputedStyle(swatch).color;
    };
    const found = {attention: read("--attention"), failure: read("--fleet-failure"), success: read("--success")};
    swatch.remove();
    return found;
  }, theme);
}

