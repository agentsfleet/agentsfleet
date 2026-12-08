import {expect, type Locator} from "@playwright/test";
import {test} from "./fixtures/chat-probe";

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

test("work outcomes and command rows follow the Linkwarden conversation design", async ({page, chatProbe}, info) => {
  const reference = await page.context().newPage();
  await reference.goto(new URL("../../../../../docs/human_app.html#linkwarden-tools", import.meta.url).href);
  const groups = reference.locator("#fleet-capture + article .work-group");
  const failed = groups.filter({has: reference.locator("summary").filter({hasText: /^Work failed$/})});
  const done = groups.filter({has: reference.locator("summary").filter({hasText: /^Worked for 3s/})});
  const shell = reference.locator("#tool-case-shell");
  await shell.locator("xpath=ancestor::details[1]/summary").click();
  for (const [query, design, label] of [
    ["?research=1", done.locator(":scope > summary"), "work-done"],
    ["?alignment=1&geometry=1", failed.locator(":scope > summary"), "work-failed"],
    ["?alignment=1&toolCases=catalog", shell.locator(":scope > summary"), "shell"],
  ] as const) {
    await page.goto(chatProbe + query);
    const group = page.getByRole("button",{name:/^Tool activity:/});
    if (label === "shell") await group.click();
    const actual = label === "shell" ? page.locator('li[data-tool="shell"] button').first() : group;
    await actual.scrollIntoViewIfNeeded();
    await design.scrollIntoViewIfNeeded();
    for (const theme of ["light", "dark"]) {
      for (const surface of [page, reference]) {
        await surface.mouse.move(1, 1);
        await surface.evaluate(async value => {document.documentElement.dataset.theme=value; await document.fonts.ready;},theme);
      }
      const expected = await rowMetrics(design);
      await expect.poll(() => rowMetrics(actual)).toEqual(expected);
      if (theme === "dark") {
        await actual.screenshot({path:info.outputPath(label+"-app.png"),animations:"disabled",scale:"css"});
        await design.screenshot({path:info.outputPath(label+"-design.png"),animations:"disabled",scale:"css"});
      }
    }
  }
  await reference.close();
});
