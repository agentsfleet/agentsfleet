import type { ThreadPage } from "@/lib/api/turns";
import type { Locator, Page } from "@playwright/test";
import { expect } from "@playwright/test";
import {test} from "./fixtures/chat-probe";
import { DEPLOY_FAILURE_CAUSE } from "./fixtures/deploy-failure-data";

async function rowMetrics(row: Locator) {
  return row.evaluate(element => {
    const bounds = element.getBoundingClientRect();
    const glyph = element.querySelector("svg")!;
    const glyphBox = glyph.getBoundingClientRect();
    const disclosure = element.querySelector(":scope > svg:last-child, :scope > i:last-child > svg")!;
    const caret = disclosure.getBoundingClientRect();
    const label = element.querySelector(".tool-action, [data-chat-loading], .overflow-label")!;
    const style = getComputedStyle(element);
    return {
      height: Math.round(bounds.height), size: style.fontSize, leading: style.lineHeight, weight: style.fontWeight,
      color: style.color, padding: style.padding, glyphColor: getComputedStyle(glyph).color,
      paths: [...glyph.querySelectorAll("path")].map(path => path.getAttribute("d")),
      iconSize: glyphBox.width, iconLeft: Math.round(glyphBox.left - bounds.left),
      textLeft: Math.round(label.getBoundingClientRect().left - bounds.left),
      caretSize: caret.width, caretInset: Math.round(bounds.right - caret.right),
    };
  });
}

const design = (view: string) => new URL("../../../../../docs/human_app.html#" + view, import.meta.url).href;

async function replayFailedGroup(page: Page) {
  await page.route(/\/messages(?:\?|$)/, async route => {
    const response = await route.fetch();
    const body: ThreadPage = await response.json();
    const turn = body.items[0];
    if (!turn) throw new Error("Missing saved turn");
    // The run fails on the final command after several successful calls.
    const names = ["task_start", "http_request", ...Array<string>(9).fill("shell")];
    turn.status = "fleet_error";
    turn.tool_calls = {calls: names.map((name, index) => ({
      name, call_id: `1:${index}`, arguments: {}, duration_ms: 264,
      status: index === names.length - 1 ? "failed" : "succeeded",
    }))};
    await route.fulfill({response, json: body});
  });
}

test("a collapsed tool group heading paints on reload before interaction", async ({page, chatProbe}) => {
  await page.emulateMedia({reducedMotion: "no-preference"});
  await page.goto(chatProbe + "?alignment=1&geometry=1");
  await page.reload({waitUntil: "domcontentloaded"});
  const group = page.getByRole("button", {name: "Tool activity: Worked · 2 steps"});
  const label = group.locator(".overflow-label > span");
  await expect(group).toHaveAttribute("aria-expanded", "false");
  await expect(label).toHaveText("Worked · 2 steps");
  await expect(label).toBeVisible();
  await expect(label).toHaveCSS("mask-image", "none");
  await expect(label).toHaveCSS("text-overflow", "ellipsis");
});

test("work outcomes and command rows follow the conversation design", async ({page, chatProbe, isMobile}, info) => {
  const reference = await page.context().newPage();
  for (const surface of [page, reference]) await surface.setViewportSize({width: isMobile ? 393 : 1440, height: 920});
  const done = reference.locator("#fleet-capture + article .work-group").filter({has: reference.locator("summary").filter({hasText: /^Worked for 3s/})});
  const recovered = reference.getByRole("group", {name: "Worked for 8s · 6 steps"}).first();
  const shell = reference.locator("#tool-case-shell");
  const glyphs = new Map<string, (string | null)[]>();
  for (const [query, view, sample, label] of [
    ["?research=1", "linkwarden-restore", done, "work-done"],
    ["?alignment=1&geometry=1", "chat-outcomes", recovered, "work-recovered"],
    ["?alignment=1&toolCases=catalog", "linkwarden-tools", shell, "shell"],
  ] as const) {
    await reference.goto(design(view));
    const row = sample.locator(":scope > summary");
    if (label === "shell") await shell.locator("xpath=ancestor::details[1]/summary").click();
    await page.goto(chatProbe + query);
    const group = page.getByRole("button",{name:/^Tool activity:/});
    if (label === "shell") await group.click();
    const actual = label === "shell" ? page.locator('li[data-tool="shell"] button').first() : group;
    await actual.scrollIntoViewIfNeeded();
    await row.scrollIntoViewIfNeeded();
    glyphs.set(label, (await rowMetrics(actual)).paths);
    // The mock draws its outlined check by hand; every other glyph shares the app's paths.
    const metrics = async (node: Locator) => ({...await rowMetrics(node), ...(label === "work-recovered" ? {paths: []} : {})});
    for (const theme of ["light", "dark"]) {
      for (const surface of [page, reference]) {
        await surface.mouse.move(1, 1);
        await surface.evaluate(async value => {document.documentElement.dataset.theme=value; await document.fonts.ready;},theme);
      }
      const expected = await metrics(row);
      await expect.poll(() => metrics(actual)).toEqual(expected);
      const prefix = theme === "dark" ? label : label + "-light";
      await actual.screenshot({path:info.outputPath(prefix+"-app.png"),animations:"disabled",scale:"css"});
      await row.screenshot({path:info.outputPath(prefix+"-design.png"),animations:"disabled",scale:"css"});
    }
  }
  // The outlined check of a retried run is a different glyph from the filled check of a clean one.
  expect(glyphs.get("work-recovered")?.length).toBeGreaterThan(0);
  expect(glyphs.get("work-recovered")).not.toEqual(glyphs.get("work-done"));
  await reference.close();
});

test("mixed tool results match the design and keep the failed command visible in the details", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  for (const surface of [page, reference]) await surface.setViewportSize({width: 1440, height: 920});
  await reference.goto(design("chat-blocked"));
  const sample = reference.locator("#chat-blocked .work-group > summary");
  await replayFailedGroup(page);
  await page.goto(chatProbe + "?research=1");
  const group = page.getByRole("button", {name: "Tool activity: Tool results · 2 tools, 9 commands"});
  const failedCommand = page.locator('li[data-tool="shell"][data-state="failed"]');
  const failureLabel = failedCommand.getByText("Failed: running command", {exact: true});
  await expect(page.getByRole("alert", {name: "Your fleet couldn’t complete this request."})).toBeVisible();
  await expect(failedCommand).toBeHidden();
  await group.click();
  await expect(failureLabel).toBeVisible();
  for (const [theme, pink] of [["dark", "rgb(255, 182, 187)"], ["light", "rgb(149, 60, 73)"]] as const) {
    for (const surface of [page, reference]) {
      await surface.mouse.move(1, 1);
      await surface.evaluate(async value => {document.documentElement.dataset.theme = value; await document.fonts.ready;}, theme);
    }
    const expected = await rowMetrics(sample);
    await expect.poll(() => rowMetrics(group)).toEqual(expected);
    await expect(group.locator("[data-chat-loading]")).toHaveCSS("color", expected.color);
    await expect(failureLabel).toHaveCSS("color", pink);
  }
  await reference.close();
});

test("commands stack until there is room for a side-by-side Summary", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?alignment=1&toolCases=catalog");
  await page.getByRole("button", {name: /^Tool activity:/}).click();
  const row = page.locator('li[data-tool="shell"] button').first();
  await expect(row.locator("code").first()).toBeVisible();
  for (const width of [320, 640, 680, 681]) {
    await page.setViewportSize({width, height: 740});
    await page.evaluate(() => document.fonts.ready);
    const measure = () => row.evaluate(node => {
      const label = node.querySelector("[data-chat-loading] > span")?.getBoundingClientRect();
      const target = node.querySelector("code")?.getBoundingClientRect();
      if (!label || !target) throw new Error("Missing command label or target");
      return {height: node.getBoundingClientRect().height, offset: target.y - label.y};
    });
    await expect(async () => {
      const {height, offset} = await measure();
      if (width <= 680) {
        expect(height).toBeGreaterThanOrEqual(44);
        expect(offset).toBeGreaterThan(10);
      } else {
        expect(Math.abs(offset)).toBeLessThan(5);
      }
    }).toPass({timeout: 5_000});
  }
});

test("a blocked task uses attention ink and a failed request uses failure ink", async ({page, chatProbe}) => {
  await page.goto(chatProbe + "?visual=1&state=error");
  const summary = page.getByRole("complementary", {name: "Summary", includeHidden: true});
  const attention = summary.locator('section[aria-label="Needs attention"]');
  const failure = page.getByRole("alert", {name: DEPLOY_FAILURE_CAUSE});
  await expect(failure.getByRole("heading", {name: DEPLOY_FAILURE_CAUSE})).toBeVisible();
  for (const [theme, pink, amber] of [
    ["dark", "rgb(255, 182, 187)", "rgb(223, 182, 152)"],
    ["light", "rgb(149, 60, 73)", "rgb(134, 81, 46)"],
  ] as const) {
    await page.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    await expect(failure.locator("..")).toHaveCSS("border-inline-start-color", pink);
    await expect(attention.locator("h2")).toHaveCSS("color", pink);
    await expect(attention.locator(".overflow-label")).toHaveCSS("color", pink);
    await expect(attention.locator(".summary-leading")).toHaveCSS("color", pink);
    await expect(summary.getByText("Blocked", {exact: true})).toHaveCSS("color", amber);
  }
});

test("a recovered command keeps a neutral label and an amber exit in both themes", async ({page, chatProbe}) => {
  const reference = await page.context().newPage();
  await reference.goto(design("linkwarden-restore"));
  await page.goto(chatProbe + "?alignment=1&geometry=1");
  await page.getByRole("button", {name: "Tool activity: Worked · 2 steps"}).click();
  await reference.getByRole("group", {name: "Worked · 3 steps"}).locator(":scope > summary").click();
  const recovered = page.locator('li[data-state="recovered"]');
  const example = reference.locator("#test-call");
  for (const [theme, neutral, amber] of [["dark", "rgb(209, 214, 223)", "rgb(223, 182, 152)"], ["light", "rgb(65, 77, 92)", "rgb(134, 81, 46)"]] as const) {
    for (const surface of [page, reference]) {
      await surface.mouse.move(0, 0);
      await surface.evaluate(value => {document.documentElement.dataset.theme = value;}, theme);
    }
    for (const [row, trigger] of [
      [recovered, recovered.getByRole("button", {name: /Ran command/})],
      [example, example.locator(":scope > summary")],
    ] as const) {
      await expect(row.getByText("Ran command", {exact: true})).toHaveCSS("color", neutral);
      const exit = row.getByText("Exit 1 (recovered)", {exact: true});
      await expect(exit).toBeHidden();
      await trigger.click();
      await expect(exit).toHaveCSS("color", amber);
      await trigger.click();
    }
  }
  await reference.close();
});

test("A recovered group keeps the command gutter and hover color when the pointer moves", async ({page, chatProbe, isMobile}) => {
  test.skip(isMobile, "Hover requires a mouse");
  await page.goto(chatProbe + "?alignment=1&geometry=1");
  await page.getByRole("button", {name: "Tool activity: Worked · 2 steps", exact: true}).click();
  const command = page.locator('li[data-tool="shell"] button').first();
  await page.mouse.move(0, 0);
  await expect(command).toHaveCSS("color", "rgb(133, 139, 149)");
  const metrics = await rowMetrics(command);
  expect(metrics).toMatchObject({height: 36, padding: "8px 0px", textLeft: 24, caretInset: 0});
  await command.hover();
  await expect(command).toHaveCSS("color", "rgb(209, 214, 223)");
  expect(await rowMetrics(command)).toMatchObject({height: metrics.height, textLeft: metrics.textLeft, caretInset: metrics.caretInset});
  await command.press("Tab");
  await page.mouse.move(0, 0);
  await page.keyboard.press("Shift+Tab");
  await expect(command).toBeFocused();
  await expect(command).toHaveCSS("color", "rgb(209, 214, 223)");
});

test("long command targets remain readable with reduced motion", async ({page, chatProbe}) => {
  await page.setViewportSize({width: 393, height: 844});
  await page.emulateMedia({reducedMotion: "reduce"});
  await page.goto(chatProbe + "?alignment=1&toolCases=catalog");
  await page.getByRole("button", {name: /^Tool activity:/}).click();
  for (const name of ["http_request", "schedule"]) {
    const row = page.locator(`li[data-tool="${name}"] button`).first();
    const label = row.locator(".overflow-label");
    const distance = await label.evaluate(n => n.scrollWidth - n.clientWidth);
    expect(distance, name).toBeGreaterThan(0);
    // One press pans one label width; a long target takes several.
    const panTo = (key: string, end: number) => expect(async () => {
      await row.press(key);
      expect(Math.abs(await label.evaluate(n => n.scrollLeft) - end), name).toBeLessThanOrEqual(1);
    }).toPass({timeout: 5_000});
    await panTo("ArrowRight", distance);
    await panTo("ArrowLeft", 0);
    await expect(row).toHaveAttribute("aria-expanded", "false");
  }
});
