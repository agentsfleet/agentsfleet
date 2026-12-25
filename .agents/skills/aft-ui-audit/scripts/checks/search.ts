import type {Page} from "@playwright/test";
import {equal, ok} from "node:assert/strict";
import {capture} from "../evidence";
import {FIXED_TIME} from "../model";
import {DOCUMENT, load, mount} from "../reference";
import {check, onPage, type Surface} from "./harness";

// Each label and how long the page's replay shows it.
const STEPS = [
  ["Sending…", 1100],
  ["Queued", 1200],
  ["Working", 1000],
  ["Thinking · 1s", 1100],
  ["Searching the web · IANA example domains", 1850],
] as const;

export function searchWalkthrough(surface: Surface) {
  const {options: {output, reference}, theme, probe} = surface;
  return check(surface, {
    home: "tool-audit",
    id: "walkthrough-search-web",
    title: "Search web walkthrough, replay, receipt inspection, and citation",
    expected: "Typing 'search web' + Enter jumps to web_search; Replay search steps through Sending… -> Queued -> Working -> Thinking -> Searching the web; receipt expands with input/result and external citation.",
  }, async (page, r) => {
    await page.clock.install({time: new Date(FIXED_TIME)});
    await mount(page, reference);
    await load(page, DOCUMENT + "#tool-audit", theme);
    const search = page.getByRole("searchbox", {name: "Find a tool in this chat"});
    await search.fill("search web");
    await search.press("Enter");
    const turn = page.locator("#audit-tool-web_search");
    await turn.waitFor({state: "visible"});
    await turn.getByRole("button", {name: "Replay search", exact: true}).click();
    for (const [label, stepMs] of STEPS) {
      await page.waitForFunction((expected) => document.querySelector("#search-progress")?.textContent?.includes(expected), label);
      await page.clock.runFor(stepMs);
    }
    equal(await turn.locator("#search-progress").isHidden(), true, "Replay progress must hide after result settles");
    const receipt = turn.locator('details[data-tool="web_search"]');
    if (!(await receipt.evaluate((el) => (el as HTMLDetailsElement).open))) await receipt.locator(":scope > summary").press("Enter");
    const detail = await receipt.innerText();
    ok(detail.includes("IANA example domains"), "Expanded web_search receipt missing query argument");
    ok(detail.includes("2 sources") || detail.includes("example.com"), "Expanded web_search receipt missing result");
    const citation = turn.locator("a.reply-citation");
    equal(await citation.getAttribute("href"), "https://www.iana.org/help/example-domains");
    equal(await citation.getAttribute("target"), "_blank");
    r.reference = await capture(turn, output, r.key, "reference");
    if (probe) r.actual = await onPage(surface, 1440, (app) => appReceipt(app, probe, theme, output, r.key));
    return `Sequence [${STEPS.map(([label]) => label).join(" -> ")}], receipt input/output + citation verified` +
      (probe ? " + React web_search receipt & citation verified" : "");
  });
}

async function appReceipt(app: Page, probe: string, theme: string, output: string, key: string) {
  await load(app, probe + "?research=1", theme);
  const chat = app.getByRole("log", {name: "Chat"});
  const group = chat.getByRole("button", {name: /^Tool activity:/}).first();
  if (await group.count()) await group.press("Enter");
  const receipt = chat.locator('li[data-tool="web_search"]').first();
  await receipt.waitFor();
  const toggle = receipt.getByRole("button", {expanded: false}).first();
  if (await toggle.count()) await toggle.press("Enter");
  ok((await receipt.innerText()).includes("IANA"), "React web_search receipt missing query/results");
  await chat.getByRole("link", {name: /IANA|Example Domains/i}).first().waitFor();
  return capture(chat.locator('[data-role="assistant"]').first(), output, key, "target");
}
