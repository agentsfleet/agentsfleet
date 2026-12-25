import type {Locator, Page} from "@playwright/test";
import type {Options, Result} from "./model";
import type {Placement} from "./manifest";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {resolve} from "node:path";
import {COLORS, message, recordError, result} from "./model";

// Route the prototype and its local assets under one origin so Chromium loads its fonts.
export const URL_ROOT = "http://aft-ui-audit.test";
export const DOCUMENT = URL_ROOT + "/docs/human_app.html";

export async function mount(page: Page, file: string) {
  const paths = new Set([
    "/docs/ux-assets/iana-reserved-domains.png",
    "/docs/ux-assets/domain-review.zip",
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
  await load(page, DOCUMENT + "#empty", "dark");
  const list = page.locator("#workspace-fleets");
  if (!(await list.isVisible())) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  const sidebar = await list.locator("a").evaluateAll((nodes) =>
    nodes.map((node) => ({
      name: node.textContent?.trim() ?? "",
      home: node.getAttribute("href")?.slice(1) ?? "",
    })),
  );
  const scope = options.selected;
  const first = result(scope[0], "dark", 1440, "sidebar", "reference");
  first.expected = "Exact 3 consolidated sidebar fleets: Restore and verify, Chat outcomes, Tool walkthrough";
  try {
    deepStrictEqual(sidebar, options.manifest.fleets);
    first.observed = sidebar.map((f) => `${f.name} (#${f.home})`).join(", ");
  } catch (err) {
    first.observed = sidebar.map((f) => `${f.name} (#${f.home})`).join(", ");
    recordError(first, message(err));
  }
  emit(first);

  for (const home of new Set(scope.map((item) => item.home))) {
    const rows = scope.filter((c) => c.home === home);
    const check = result(rows[0], "dark", 1440, "navigation", "reference");
    check.expected = `Keyboard Enter opens ${rows[0].fleet} (#${home}), preserves draft, and exposes all sections/chapters`;
    try {
      await visit(page, rows[0]);
      const input = page.locator("#message");
      if ((await input.isVisible()) && (await input.isEditable())) await input.fill("AFT UI Audit draft");
      const draft = (await input.count()) ? await input.inputValue() : null;

      if (home === "tool-audit") {
        const chapters = page.locator("#transcript .audit-chapter h2");
        deepStrictEqual(
          await chapters.allTextContents(),
          options.manifest.toolCoverage.walkthroughChapters.map((ch) => ch.name),
        );
        const turns = page.locator("#transcript .audit-turn");
        equal(await turns.count(), 71, "Tool walkthrough must contain 71 turns across 5 chapters");
        const catalogLink = page.getByRole("link", {name: "Tool catalog"});
        equal(await catalogLink.getAttribute("href"), "#linkwarden-tools");
      } else {
        for (const group of new Set(rows.map((c) => c.group))) {
          const embedded = options.manifest.cases.filter((c) => c.home === home && c.group === group && c.route !== home);
          if (embedded.length) await checkSection(page, embedded);
        }
      }

      if (draft !== null) equal(await input.inputValue(), draft, "Expanding examples replaced a draft");
      equal(new URL(page.url()).hash, "#" + home);
      equal(page.context().pages().length, 1, "Example opened another tab");
      check.observed = `Verified #${home} keyboard nav, draft retention, and structure`;
    } catch (err) {
      check.observed = message(err);
      recordError(check, message(err));
    }
    emit(check);
  }
}

export async function visit(page: Page, c: Pick<Placement, "fleet" | "home">) {
  const list = page.locator("#workspace-fleets");
  if (!(await list.isVisible())) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  await list.locator(`a[href="#${c.home}"]`).press("Enter");
  await page.waitForFunction((name) => document.querySelector("#page-title")?.textContent?.trim() === name, c.fleet);
  equal((await list.locator('[aria-current="page"]').textContent())?.trim(), c.fleet);
}

async function checkSection(page: Page, cases: Placement[]) {
  const c = cases[0];
  const section = page.locator("#transcript .fleet-example-group").filter({
    has: page.locator(":scope > summary", {hasText: c.section}),
  });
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
}

export async function openReference(page: Page, c: Placement, theme: string) {
  if (c.walkthrough) {
    await load(page, DOCUMENT + "#" + c.home, theme);
    equal(new URL(page.url()).hash, "#" + c.home);
    equal((await page.locator("#page-title").textContent())?.trim(), c.fleet);
    const turn = page.locator(`#transcript [data-embedded-case="${c.route}"]`);
    await turn.waitFor({state: "attached"});
    return turn;
  }
  await load(page, DOCUMENT + "#" + c.route, theme);
  equal(new URL(page.url()).hash, "#" + c.route);
  equal((await page.locator("#page-title").textContent())?.trim(), c.fleet);
  return page.locator("#transcript");
}

export async function verifyReference(body: Locator, c: Placement, theme: keyof typeof COLORS) {
  const colors = COLORS[theme];
  if (c.route === "chat-history") {
    const rows = body.locator(".review-history-turn");
    const show = body.getByText("Show 400 earlier messages", {exact: true});
    if (await show.count()) await show.press("Enter");
    equal(await rows.count(), 400);
    const more = body.getByRole("button", {name: "Load earlier messages"});
    if (await more.count()) {
      await more.press("Enter");
      equal(await rows.count(), 440);
    }
    return;
  }
  if (c.route === "linkwarden-tools") {
    const search = body.getByRole("searchbox", {name: "Search tool examples"});
    await search.fill("file_read");
    ok(await body.locator('[data-tool="file_read"]:visible').count(), "Tool search did not show file_read");
    await search.fill("");
    await checkOutcomes(body);
    return;
  }
  const expectedCopy = c.expected.map((phrase) =>
    c.route === "chat-queued" && phrase === "Waiting to start"
      ? "Queued"
      : c.route === "chat-running" && phrase === "Run started"
        ? "Working"
        : phrase,
  );
  const text = ((await body.textContent()) ?? "").replace(/\s+/g, " ");
  for (const phrase of [...c.prompts, ...expectedCopy]) {
    ok(text.includes(phrase.replace(/\s+/g, " ")), `Expected ${phrase} on #${c.route}`);
  }
  if (c.files) {
    const items = body.getByRole("region", {name: "Attachment checks"}).getByRole("listitem");
    deepStrictEqual(
      await items.allTextContents(),
      c.files.map((f) => (f.file ?? "Generated test image") + f.question + "Expected answer " + f.answer),
    );
  }
  if (c.privacyHidden) {
    ok(!text.includes(c.tool!) && !(await body.locator("[data-tool]").count()), `Private memory tool ${c.tool} leaked into visible DOM`);
  }
  if (c.route === "tool-web_search") {
    const citation = body.locator("a.reply-citation");
    ok((await citation.count()) > 0, "Web search walkthrough turn missing external citation link");
    equal(await citation.first().getAttribute("target"), "_blank");
  }
  if (c.route === "linkwarden-question" || c.route === "chat-question") {
    await checkQuestionNeutral(body);
  }
  if (c.route === "linkwarden-restore") await checkRestoreCommands(body, colors);
}

export async function checkQuestionNeutral(body: Locator) {
  const card = body.getByRole("region", {name: "Question for you", exact: true});
  const title = card.getByText("Question for you", {exact: true});
  await checkNeutralInk(title, "Question heading");
  const icon = title.locator("svg").first();
  if (await icon.count()) await checkNeutralInk(icon, "Question icon");
}

export async function checkNeutralInk(target: Locator, subject: string) {
  const neutral = await target.evaluate(node => {
    const color = getComputedStyle(node).color;
    const swatch = document.createElement("span");
    node.parentElement!.append(swatch);
    try {
      return ["--text", "--secondary", "--text-muted", "--text-dim"].some(token => {
        if (!getComputedStyle(node).getPropertyValue(token)) return false;
        swatch.style.color = `var(${token})`;
        return getComputedStyle(swatch).color === color;
      });
    } finally {
      swatch.remove();
    }
  });
  ok(neutral, `${subject} must use neutral ink`);
}

async function checkRestoreCommands(body: Locator, colors: (typeof COLORS)[keyof typeof COLORS]) {
  const group = body.getByRole("group", {name: "Worked · 3 steps", exact: true});
  const summary = group.locator(":scope > summary");
  equal(await summary.locator('[data-icon="warning"]').count(), 0, "Recovered command group must not show warning icon");
  await summary.press("Enter");
  const call = group.locator("#test-call");
  await call.locator("summary").press("Enter");
  const stateLabel = call.locator(".row-state");
  equal(await stateLabel.evaluate((n) => getComputedStyle(n).color), colors.amber, "Recovered command status must use warm amber");
  equal(await call.locator("footer").innerText(), "Exit 1");
  const laterGroup = body.getByRole("group", {name: "Worked · 11 steps", exact: true});
  equal(
    await laterGroup.locator(':scope > summary [data-icon="warning"]').count(),
    0,
    "Processed multi-step group must not display a warning icon",
  );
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
  ]) {
    ok(copy.includes(label), `Missing outcome label: ${label}`);
  }
}

export function sample(body: Locator, c: Placement) {
  if (c.kind === "receipt") return body.locator(`details[data-tool="${c.tool}"]`).first();
  if (c.privacyHidden) return body.getByText(c.reply!, {exact: true}).first();
  if (c.route === "linkwarden-question" || c.route === "chat-question") {
    return body.getByRole("region", {name: "Question for you"});
  }
  if (c.route === "linkwarden-restore") return body.locator("#test-call");
  if (c.route === "linkwarden-tools") return body.locator("#tool-reference");
  if (c.route === "scheduled") return body.page().locator(".wake-strip").first();
  if (c.route === "failure") return body.locator(".review-failure").first();
  if (c.route.startsWith("chat-")) return body.locator("#review-current");
  return body.locator(".assistant-turn").first();
}
