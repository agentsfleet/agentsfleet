import type {Locator, Page} from "@playwright/test";
import type {Colors, Options, Result} from "./model";
import type {Placement} from "./manifest";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {resolve} from "node:path";
import {message, recordError, result} from "./model";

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

/** Opens every fleet by keyboard, expands all it shows, and checks that a draft survives. */
export async function audit(page: Page, options: Options, emit: (r: Result) => void) {
  await mount(page, options.reference);
  await load(page, DOCUMENT + "#empty", "dark");
  for (const home of new Set(options.selected.map((item) => item.home))) {
    const rows = options.manifest.cases.filter((c) => c.home === home);
    const check = result(rows[0], "dark", 1440, "navigation", "reference");
    check.expected = `Keyboard Enter opens ${rows[0].fleet} (#${home}), preserves a draft, and exposes every section`;
    try {
      await visit(page, {name: rows[0].fleet, home});
      const input = page.locator("#message");
      if ((await input.isVisible()) && (await input.isEditable())) await input.fill("AFT UI Audit draft");
      const draft = (await input.count()) ? await input.inputValue() : null;
      const groups = page.locator("#transcript .fleet-example-group");
      for (let i = 0; i < (await groups.count()); i++) {
        const {name, cases} = await openSection(groups.nth(i));
        deepStrictEqual(cases, rows.filter((c) => c.section === name).map(({route, title}) => ({route, title})));
      }
      for (const history of await page.locator("#transcript .example-history").all()) await checkHistory(history);
      const turns = rows.filter((c) => c.walkthrough).map((c) => c.route);
      deepStrictEqual(await page.locator("#transcript .audit-turn").evaluateAll((nodes) =>
        nodes.map((node) => node.getAttribute("data-embedded-case"))), turns);
      for (const c of rows.filter((c) => c.section === "Summary")) {
        await page.locator(`.summary a[href="#${c.route}"]`).first().waitFor();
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

/** A disclosure that names a number of messages opens that many. */
async function checkHistory(history: Locator) {
  const toggle = history.locator(":scope > summary");
  const named = Number(/\d+/.exec((await toggle.textContent()) ?? "")?.[0]);
  await toggle.press("Enter");
  const rows = history.locator(".review-history-turn");
  await rows.first().waitFor({state: "attached"});
  equal(await rows.count(), named, "The disclosure opens another number of messages than it names");
}

export async function visit(page: Page, fleet: {name: string; home: string}) {
  const list = page.locator("#workspace-fleets");
  if (!(await list.isVisible())) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  await list.locator(`a[href="#${fleet.home}"]`).press("Enter");
  await page.waitForFunction((name) => document.querySelector("#page-title")?.textContent?.trim() === name, fleet.name);
  equal((await list.locator('[aria-current="page"]').textContent())?.trim(), fleet.name);
}

/** Expands one group of examples by keyboard and lists what it holds. */
export async function openSection(section: Locator) {
  const toggle = section.locator(":scope > summary");
  if (!(await section.evaluate((node) => node.hasAttribute("open")))) await toggle.press("Enter");
  const children = section.locator("[data-embedded-case]");
  await children.first().waitFor({state: "attached"});
  return {
    name: (await toggle.textContent())?.trim() ?? "",
    cases: await children.evaluateAll((nodes) => nodes.map((node) => ({
      route: node.getAttribute("data-embedded-case") ?? "",
      title: node.querySelector(":scope > h3")?.textContent ?? "",
    }))),
  };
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

export async function verifyReference(body: Locator, c: Placement, colors: Colors) {
  if (c.route === "chat-history") {
    const rows = body.locator(".review-history-turn");
    const shown = await rows.count();
    ok(shown, "The long conversation shows no earlier messages");
    await body.getByRole("button", {name: "Load earlier messages"}).press("Enter");
    ok((await rows.count()) > shown, "Load earlier messages added nothing");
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

/** An element's color once every transition that leads to it has ended. */
export async function ink(target: Locator): Promise<string> {
  return target.evaluate(async (node) => {
    let color = getComputedStyle(node).color;
    for (let frame = 0, still = 0; frame < 300; frame++) {
      await new Promise(requestAnimationFrame);
      const next = getComputedStyle(node).color;
      still = next === color ? still + 1 : 0;
      color = next;
      if (still === 5) return color;
    }
    throw new Error("The color never settled");
  });
}

export async function checkNeutralInk(target: Locator, subject: string) {
  const color = await ink(target);
  const neutral = await target.evaluate((node, color) => {
    const parent = node.parentElement;
    if (!parent) throw new Error("The element has no parent");
    const swatch = parent.appendChild(document.createElement("span"));
    swatch.style.transition = "none";
    const match = ["--text", "--secondary", "--text-muted", "--text-dim"].some((token) => {
      if (!getComputedStyle(node).getPropertyValue(token)) return false;
      swatch.style.color = `var(${token})`;
      return getComputedStyle(swatch).color === color;
    });
    swatch.remove();
    return match;
  }, color);
  ok(neutral, `${subject} must use neutral ink, not ${color}`);
}

async function checkRestoreCommands(body: Locator, colors: Colors) {
  const group = body.getByRole("group", {name: "Worked · 3 steps", exact: true});
  const summary = group.locator(":scope > summary");
  equal(await summary.locator('[data-icon="warning"]').count(), 0, "Recovered command group must not show warning icon");
  await summary.press("Enter");
  const call = group.locator("#test-call");
  await call.locator("summary").press("Enter");
  const stateLabel = call.locator(".row-state");
  equal(await ink(stateLabel), colors.attention, "Recovered command status must use warm amber");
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
  if (c.route === "task-replies") return body.locator("#outreach-update");
  if (c.route === "linkwarden-tools") return body.locator("#tool-reference");
  if (c.route === "scheduled") return body.page().locator(".wake-strip").first();
  if (c.route === "failure") return body.locator(".review-failure").first();
  if (c.route.startsWith("chat-")) return body.locator("#review-current");
  return body.locator(".assistant-turn").first();
}
