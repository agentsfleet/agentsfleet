import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import {expectWebSources} from "./fixtures/web-sources";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {RESEARCH, researchTurn} from "./fixtures/web-research-data";

test("a customer can follow a research question, both actions, and the cited answer in fleet chat", async ({page, chatProbe, isMobile}, info) => {
  await page.route("**/live/v1/tenants/me/apps/github/repositories?*", route =>
    route.fulfill({json: {connected: false, items: [], next_cursor: null}}));
  // Exercise both supported citation styles across the two browser projects.
  await page.goto(`${chatProbe}?research=1${isMobile ? "&plain=1" : ""}`);
  const chat = page.getByRole("log", {name: "Chat"});
  const question = chat.locator('[data-role="user"]');
  const answer = chat.locator('[data-role="assistant"]');
  const [first] = RESEARCH.sources;
  await expect(question).toContainText(RESEARCH.question);
  await expect(answer.getByText(RESEARCH.answer, {exact: true})).toBeVisible();
  const citation = answer.getByRole("link", {name: isMobile ? first.url : first.title, exact: true});
  await expect(citation).toBeVisible();
  await expect(citation).toHaveAttribute("href", first.url);
  const group = answer.getByRole("button", {name: "Tool activity: Searched the web and read a page"});
  await group.click();
  const actions = answer.getByRole("list", {name: "Tool activity"});
  await expect(actions.getByRole("button", {name: /Searched the web/})).toContainText(RESEARCH.query);
  await expect(actions.getByRole("button", {name: /Read page/})).toContainText(first.url);
  await checkResearchContrast(answer, group, actions);
  const search = actions.locator('li[data-tool="web_search"]');
  const receipt = search.getByLabel("Recorded web sources");
  await search.getByRole("button", {expanded: false}).click();
  await expect(receipt.getByRole("link")).toHaveCount(RESEARCH.sources.length);
  for (const source of RESEARCH.sources) await expect(receipt.getByRole("link", {name: source.title})).toHaveAttribute("href", source.url);
  await search.getByRole("button", {expanded: true}).click();
  await question.scrollIntoViewIfNeeded();
  await page.screenshot({path: info.outputPath("research-chat.png"), scale: "css", animations: "disabled"});
  if (isMobile) {
    await citation.scrollIntoViewIfNeeded();
    await expect(citation).toBeInViewport();
    await group.click();
    await citation.scrollIntoViewIfNeeded();
    await expect(citation).toBeInViewport();
    await page.screenshot({path: info.outputPath("research-answer.png"), scale: "css", animations: "disabled"});
  }

  await page.reload();
  await expect(question).toContainText(RESEARCH.question);
  await expect(answer.getByText(RESEARCH.answer, {exact: true})).toBeVisible();
  await expect(citation).toBeVisible();
  await expect(citation).toHaveAttribute("href", first.url);
  const panel = page.getByRole("region", {name: "Sources", exact: true});
  await expect(panel.getByRole("link", {name: "Connect a repository provider"})).toBeVisible();
  await expectWebSources(page, new Map(RESEARCH.sources.map(source => [source.url, source.title])));
});

async function checkResearchContrast(answer: Locator, group: Locator, actions: Locator) {
  const [first] = RESEARCH.sources;
  const page = answer.page();
  await page.mouse.move(0, 0);
  for (const [theme, heading, caption] of [["light", "rgb(65, 77, 92)", "rgb(102, 112, 123)"], ["dark", "rgb(170, 184, 203)", "rgb(133, 139, 149)"]] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(group).toHaveCSS("color", heading);
    await expect(group).toHaveCSS("font-weight", "550");
    await expect(actions.getByText(RESEARCH.query, {exact: true})).toHaveCSS("color", caption);
    await expect(actions.getByText(first.url, {exact: true})).toHaveCSS("color", caption);
    await expect(answer.getByText(RESEARCH.answer, {exact: true})).not.toHaveCSS("color", caption);
  }
}

test("expanding citations keeps both source labels when the browser normalizes their URLs", async ({page, chatProbe}) => {
  const sources = [...RESEARCH.sources, {url: "https://example.com", title: "Example"}, {url: "https://example.com/", title: "Example home"}];
  const turn = researchTurn(SCHEDULE_TURN, false);
  const search = turn.tool_calls?.calls[0];
  if (!search) throw new Error("Missing search call in the research fixture");
  search.sources = sources;
  await page.route(/\/messages(?:\?|$)/, route =>
    route.fulfill({json: {items: [turn], total: null, next_cursor: null}}));
  await page.goto(`${chatProbe}?research=1`);
  await expectWebSources(page, new Map(sources.map(source => [source.url, source.title])));
});

test("the Page receipt aligns its source and output to the header gutter in both themes", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  const destination = RESEARCH.sources[1];
  const excerpt = "Domains reserved for documentation, testing and examples.";
  await page.route(/\/messages(?:\?|$)/, async route => {
    const response = await route.fetch();
    const body = await response.json();
    const read = body.items[0].tool_calls.calls[1];
    read.arguments.url = destination.url;
    read.sources = [destination];
    read.output_head = excerpt;
    read.output_line_count = 1;
    await route.fulfill({response, json: body});
  });
  await Promise.all([
    page.goto(`${chatProbe}?research=1`),
    reference.goto(new URL("../../../../../docs/human_app.html#nosy-magpie", import.meta.url).href),
  ]);
  await page.getByRole("button", {name: "Tool activity: Searched the web and read a page"}).click();
  const fetched = page.locator('li[data-tool="web_fetch"]');
  await fetched.getByRole("button", {expanded: false}).first().press("Enter");
  const followed = reference.locator("#domain-browser-follow");
  await followed.locator(":scope > summary").press("Enter");

  const react = fetched.locator("[data-dashboard-panel]").filter({hasText: excerpt});
  const html = followed.locator(".chat-log").filter({hasText: excerpt});
  for (const theme of ["light", "dark"]) {
    for (const panel of [react, html]) {
      await panel.page().evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
      await expect(panel.getByRole("link", {name: destination.title})).toHaveAttribute("href", destination.url);
    }
    const design = await receiptInsets(html);
    expect(design.source).toBeCloseTo(design.header, 0);
    expect(design.output).toBeCloseTo(design.header, 0);
    expect(design.trailing).toBeCloseTo(design.header, 0);
    expect(await receiptInsets(react)).toEqual(design);
  }
  await reference.close();
});

async function receiptInsets(panel: Locator) {
  return panel.evaluate(root => {
    const panelBox = root.getBoundingClientRect();
    const header = root.querySelector("header > i:first-child, :scope > div:first-child > svg:first-child");
    const link = root.querySelector(".web-sources a");
    const leading = link?.querySelector("svg");
    const end = link?.lastElementChild;
    const trailing = end?.matches("svg") ? end : end?.querySelector("svg");
    const output = root.querySelector("pre code, h4.sr-only + div > span");
    if (!header || !leading || !trailing || !output) throw new Error("Missing Page receipt content");
    return {header: Math.round(header.getBoundingClientRect().left - panelBox.left),
      source: Math.round(leading.getBoundingClientRect().left - panelBox.left),
      trailing: Math.round(panelBox.right - trailing.getBoundingClientRect().right),
      output: Math.round(output.getBoundingClientRect().left - panelBox.left)};
  });
}
