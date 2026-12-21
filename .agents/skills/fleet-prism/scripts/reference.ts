import type {Locator, Page} from "@playwright/test";
import type {Options, Result} from "./model";
import type {Placement} from "./manifest";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {resolve} from "node:path";
import {COLORS, recordError, result, message} from "./model";

// Route the prototype and its local assets under one origin so Chromium loads its fonts.
const URL_ROOT = "http://fleet-prism.test";
const DOCUMENT = URL_ROOT + "/docs/human_app.html";
export async function mount(page: Page, file: string) {
  const paths = new Set([
    "/docs/designs/fonts/commit-mono-400.woff2",
    "/docs/designs/fonts/commit-mono-500.woff2",
    "/ui/packages/website/public/illustrations/manrope.woff2",
    "/ui/packages/app/public/guffy-flight.webp",
  ]);
  await page.route("**/*", (route) => {
    const {origin, pathname} = new URL(route.request().url());
    if (origin !== URL_ROOT) return route.abort();
    if (pathname === "/docs/human_app.html") return route.fulfill({path: file, contentType: "text/html; charset=utf-8"});
    if (paths.has(pathname)) return route.fulfill({path: resolve(import.meta.dirname, "../../../..", "." + pathname)});
    return route.fulfill({status: 204});
  });
}

export async function load(page: Page, url: string, theme: string) {
  // Revisiting the same hash would leave prior disclosures and history expanded.
  if (page.url() === url && url.startsWith(DOCUMENT)) await page.goto("about:blank");
  await page.goto(url, {waitUntil: "domcontentloaded"});
  await page.evaluate(async (t) => {
    document.documentElement.dataset.theme = t;
    await document.fonts.ready;
  }, theme);
}

export async function audit(page: Page, options: Options, emit: (r: Result) => void) {
  await mount(page, options.reference);
  const url = DOCUMENT;
  await load(page, url + "#empty", "dark");
  const sidebar = await page.locator("#workspace-fleets a").evaluateAll((nodes) =>
    nodes.map((node) => ({
      name: node.textContent?.trim(),
      home: node.getAttribute("href")?.slice(1),
    })),
  );
  const scope = options.selected;
  const first = result(scope[0], "dark", 1440, "sidebar");
  try {
    deepStrictEqual(sidebar, options.manifest.fleets);
  } catch (err) {
    recordError(first, message(err));
  }
  emit(first);
  for (const home of new Set(scope.map((item) => item.home))) {
    const rows = scope.filter((c) => c.home === home);
    const check = result(rows[0], "dark", 1440, "navigation");
    try {
      await visit(page, rows[0]);
      const input = page.locator("#message");
      if ((await input.isVisible()) && (await input.isEditable())) await input.fill("Fleet Prism draft");
      const draft = (await input.count()) ? await input.inputValue() : null;
      for (const group of new Set(rows.map((c) => c.group))) {
        const embedded = options.manifest.cases.filter((c) => c.home === home && c.group === group && c.route !== home);
        if (embedded.length) await checkSection(page, embedded);
      }
      if (draft !== null) equal(await input.inputValue(), draft, "Expanding examples replaced a draft");
      equal(new URL(page.url()).hash, "#" + home);
      equal(page.context().pages().length, 1, "Example opened another tab");
    } catch (err) {
      recordError(check, message(err));
    }
    emit(check);
  }
}

async function visit(page: Page, c: Placement) {
  const list = page.locator("#workspace-fleets");
  if (!(await list.isVisible())) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  await list.locator(`a[href="#${c.home}"]`).press("Enter");
  await page.waitForFunction((name) => document.querySelector("#page-title")?.textContent?.trim() === name, c.fleet);
  equal((await list.locator('[aria-current="page"]').textContent())?.trim(), c.fleet);
}

async function checkSection(page: Page, cases: Placement[]) {
  const c = cases[0];
  const section = page.locator(`#transcript [data-example-group="${c.group}"]`);
  const toggle = section.locator(":scope > summary");
  equal((await toggle.textContent())?.trim(), c.section);
  if (!(await section.evaluate((node) => node.hasAttribute("open")))) await toggle.press("Enter");
  const children = section.locator("[data-embedded-case]");
  await children.first().waitFor({state: "attached"});
  deepStrictEqual(
    await children.evaluateAll((ns) =>
      ns.map((node) => [node.getAttribute("data-embedded-case"), node.querySelector(":scope > h3")?.textContent]),
    ),
    cases.map((row) => [row.route, row.title]),
  );
  if (c.request) ok((await section.textContent())?.includes(c.request), "Missing audit stage request");
}

export async function openReference(page: Page, c: Placement, theme: string) {
  // Open the direct route too. The same receipt can belong to an audit and a normal conversation.
  const url = DOCUMENT;
  await load(page, url + "#" + c.route, theme);
  equal(new URL(page.url()).hash, "#" + c.route);
  if (c.audit) {
    await load(page, url + "#" + c.home, theme);
    const section = page.locator(`[data-example-group="${c.group}"]`);
    await section.locator(":scope > summary").press("Enter");
    return section.locator(`[data-embedded-case="${c.route}"]`);
  }
  equal((await page.locator("#page-title").textContent())?.trim(), c.fleet);
  return page.locator("#transcript");
}

export async function verifyReference(body: Locator, c: Placement, theme: keyof typeof COLORS) {
  const colors = COLORS[theme];
  if (c.route === "chat-history") {
    const rows = body.locator(".review-history-turn");
    equal(await rows.count(), 400);
    await body.getByRole("button", {name: "Load earlier messages"}).press("Enter");
    equal(await rows.count(), 440);
  }
  if (c.route === "linkwarden-tools") {
    const search = body.getByRole("searchbox", {name: "Search tool examples"});
    await search.fill("file_read");
    ok(await body.locator('[data-tool="file_read"]:visible').count(), "Tool search did not show file_read");
    await search.fill("");
    await checkOutcomes(body);
    return;
  }
  const text = ((await body.textContent()) ?? "").replace(/\s+/g, " ");
  for (const phrase of [...c.prompts, ...c.expected])
    ok(text.includes(phrase.replace(/\s+/g, " ")), `Expected ${phrase} on #${c.route}`);
  if (c.files) {
    const items = body.getByRole("region", {name: "Attachment checks"}).getByRole("listitem");
    deepStrictEqual(
      await items.allTextContents(),
      c.files.map((f) => (f.file ?? "Generated test image") + f.question + "Expected answer " + f.answer),
    );
  }
  if (c.kind === "preference")
    ok(!text.includes(c.tool!) && !(await body.locator("[data-tool]").count()), "Private tool visible");
  if (c.route === "linkwarden-question" || c.route === "chat-question") {
    await checkQuestion(body, colors.question);
  }
  if (c.route === "linkwarden-restore") await checkCommands(body, colors);
}

export async function checkQuestion(body: Locator, purple: string) {
  const card = body.getByRole("region", {name: "Question for you", exact: true});
  const title = card.getByText("Question for you", {exact: true});
  equal(await title.evaluate((node) => getComputedStyle(node).color), purple, "Question heading should be purple");
  if (await title.locator("svg").count())
    equal(
      await title
        .locator("svg")
        .first()
        .evaluate((n) => getComputedStyle(n).color),
      purple,
    );
  const tint = await card.evaluate((node, purple) => {
    const style = getComputedStyle(node);
    const test = document.createElement("span");
    test.style.transition = "none";
    node.appendChild(test);
    function tint(percent: number, base: string) {
      test.style.color = `color-mix(in srgb, ${purple} ${percent}%, ${base})`;
      return getComputedStyle(test).color;
    }
    const expected = tint(42, "transparent");
    const expectedFill = tint(6, "var(--lake, var(--bg))");
    test.remove();
    return {border: style.borderTopColor, expected, fill: style.backgroundColor, expectedFill};
  }, purple);
  equal(tint.border, tint.expected, "Question border should be purple");
  equal(tint.fill, tint.expectedFill, "Question background should have a purple tint");
}

async function checkCommands(body: Locator, colors: (typeof COLORS)[keyof typeof COLORS]) {
  const group = body.getByRole("group", {name: "Worked · 3 commands", exact: true});
  const summary = group.locator(":scope > summary");
  equal(await summary.locator('[data-icon="warning"]').count(), 0);
  await summary.press("Enter");
  const call = group.locator("#test-call");
  await call.locator("summary").press("Enter");
  equal(
    await call.getByText("Ran command (exit 1)", {exact: true}).evaluate((n) => getComputedStyle(n).color),
    colors.recovered,
  );
  equal(await call.locator("footer").innerText(), "Exit 1");
  const failure = body.getByText("Command failed · 2 tools, 9 commands", {exact: true}).first();
  equal(await failure.evaluate((n) => getComputedStyle(n).color), colors.failure);
}

async function checkOutcomes(body: Locator) {
  const examples = body.getByRole("group", {name: "Turn outcome examples"});
  await examples.locator(":scope > summary").press("Enter");
  const copy = await examples.innerText();
  for (const label of [
    "Waiting for reply.",
    "Sleeping until scheduled wake.",
    "Recorded.",
    "Timer",
    "Subagent",
    "The run expired",
  ])
    ok(copy.includes(label), `Missing ${label}`);
}

export function sample(body: Locator, c: Placement) {
  if (c.kind === "receipt") return body.locator(`details[data-tool="${c.tool}"]`).first();
  if (c.kind === "preference") return body.getByText(c.reply!, {exact: true}).first();
  if (c.route === "linkwarden-question" || c.route === "chat-question")
    return body.getByRole("region", {name: "Question for you"});
  if (c.route === "linkwarden-restore") return body.locator("#test-call");
  if (c.route === "linkwarden-tools") return body.locator("#tool-reference");
  if (c.route === "scheduled") return body.page().locator(".wake-strip").first();
  if (c.route === "failure") return body.locator(".review-failure").first();
  if (c.route.startsWith("chat-")) return body.locator("#review-current");
  return body.locator(".assistant-turn").first();
}
