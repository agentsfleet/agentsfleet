import {expect, type Locator, type Page} from "@playwright/test";
import {test} from "./fixtures/chat-probe";

const mock = (view: string) => new URL(`../../../../../docs/human_app.html#${view}`, import.meta.url).href;

function metrics(node: Locator) {
  return node.evaluate(async element => {
    // Read the settled state and skip Tailwind's transparent placeholder shadows.
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    await Promise.allSettled(element.getAnimations().map(animation => animation.finished));
    const style = getComputedStyle(element);
    const {width, height} = element.getBoundingClientRect();
    return {width, height, size: style.fontSize, weight: style.fontWeight, leading: style.lineHeight,
      color: style.color, fill: style.backgroundColor, radius: style.borderRadius, padding: style.padding,
      shadow: style.boxShadow.split(/, (?=rgb)/).filter(layer => !layer.startsWith("rgba(0, 0, 0, 0) ")),
      outline: style.outlineStyle === "none" ? null : [style.outline, style.outlineOffset]};
  });
}

async function readSources(page: Page) {
  const sources = page.getByRole("region", {name: "Sources", exact: true});
  await sources.getByText("Files and links", {exact: true}).click();
  const links = sources.getByRole("link");
  const toggle = sources.getByRole("button", {name: "View all 7 sources"});
  await expect(links).toHaveCount(3);
  await page.evaluate(() => document.fonts.ready);
  const row = await metrics(links.first());
  const preview = await metrics(sources);
  await toggle.press("Enter");
  await expect(links).toHaveCount(7);
  const pages = await links.evaluateAll(items => items.map(item => ({
    url: item.getAttribute("href"), title: item.textContent?.trim(),
  })));
  const expanded = await metrics(sources);
  await sources.getByRole("button", {name: "Show fewer sources"}).press("Enter");
  await expect(toggle).toBeFocused();
  await expect(links).toHaveCount(3);
  return {row, preview, expanded, pages};
}

async function goTo(page: Page, touch: boolean) {
  await page.keyboard.press("Control+k");
  const dialog = page.getByRole("dialog", {name: "Go to"});
  const field = dialog.getByRole("searchbox");
  await expect(field).toBeFocused();
  const tracking = await dialog.getByRole("heading", {name: "Go to"}).evaluate(title => getComputedStyle(title).letterSpacing);
  const result = {name: "Restore and verify", exact: true};
  const row = dialog.getByRole("link", result).or(dialog.getByRole("button", result));
  await row.waitFor();
  await page.mouse.move(0, 0);
  const focused = await metrics(field);
  const rest = await metrics(row);
  if (!touch) await row.hover();
  const hover = await metrics(row);
  await page.mouse.move(0, 0);
  await field.press("ArrowDown");
  await expect(row).toBeFocused();
  const selected = await metrics(row);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  return {tracking, focused, rest, hover, selected};
}

test("the Fleet and reference agree on dense Sources and Go to states", async ({page, chatProbe, isMobile}) => {
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(mock("posthog-sources"));
  const reference = await readSources(page);
  const search = await goTo(page, isMobile);
  await page.route(/\/fleets(?:\?|$)/, async route => {
    const response = await route.fetch();
    const body = await response.json();
    body.items[0].name = "Restore and verify";
    await route.fulfill({response, json: body});
  });
  await page.route(/\/messages(?:\?|$)/, async route => {
    const response = await route.fetch();
    const body = await response.json();
    for (const turn of body.items) {
      const [search, read] = turn.tool_calls.calls;
      search.sources = reference.pages;
      read.sources = [{url: reference.pages[0]?.url}];
    }
    await route.fulfill({response, json: body});
  });
  await page.goto(`${chatProbe}?research=1`);
  expect(await readSources(page)).toEqual(reference);
  expect(await goTo(page, isMobile)).toEqual(search);
});

test("a response copies only the visible lines and keeps one frame", async ({page}) => {
  await page.addInitScript(() => Object.defineProperty(navigator, "clipboard", {value: {
    writeText: async (text: string) => {document.body.dataset.copied = text;},
  }}));
  await page.goto(mock("recorded-changes"));
  const http = page.locator("#review-http");
  await http.locator("summary").click();
  await expect(http.locator(".tool-output")).toHaveCount(1);
  await http.getByRole("button", {name: "Copy output preview"}).click();
  const copied = () => page.evaluate(() => document.body.dataset.copied?.split("\n"));
  expect(await copied()).toHaveLength(3);
  await http.getByRole("button", {name: "Show all"}).click();
  await http.getByRole("button", {name: "Copy output", exact: true}).click();
  expect(await copied()).toHaveLength(5);
  await http.getByRole("button", {name: "Show less"}).click();
  await expect(http.getByRole("button", {name: "Copy output preview"})).toBeVisible();
});
