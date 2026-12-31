import type {Browser, Locator, Page} from "@playwright/test";
import type {Placement} from "./manifest";
import type {Options, Result, Theme} from "./model";
import {appendFileSync, readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {test} from "@/tests/e2e/fixtures/chat-probe";
import {runCoreChecks} from "./checks";
import {context} from "./checks/harness";
import {capture, compareImages} from "./evidence";
import {FIXED_TIME, message, recordError, result} from "./model";
import {audit, mount, openReference, sample, verifyReference} from "./reference";
import {consumeAbortedNetworkConsoleError, expand, fixture, readOnly, workspace} from "./targets";

const DIR = (process.env.AFT_UI_AUDIT_DIR ?? process.env.PRISM_DIR)!;
const OPTIONS: Options = JSON.parse(readFileSync(join(DIR, "run.json"), "utf8"));
const BASE: Result[] = OPTIONS.baseline ? JSON.parse(readFileSync(join(OPTIONS.baseline, "results.json"), "utf8")) : [];
const BEFORE = new Map(BASE.map((r) => [r.key, r]));

function emit(row: Result) {
  appendFileSync(join(DIR, "observations.jsonl"), JSON.stringify(row) + "\n");
}

test("every sidebar fleet: keyboard navigation, sections, walkthrough turns, and draft retention", async ({page, browser}) => {
  writeFileSync(join(DIR, "browser.txt"), browser.version());
  await page.setViewportSize({width: 1440, height: 900});
  await page.clock.setFixedTime(new Date(FIXED_TIME));
  await audit(page, OPTIONS, emit);
});

if (OPTIONS.mode === "fixtures") {
  if (!OPTIONS.skipCoreChecks) {
    test("core audit checks: search web replay, 3-tier errors, markdown/progress, chrome/shortcuts/usage, AI app setup, OAuth consent", async ({browser, chatProbe}) => {
      await runCoreChecks(browser, OPTIONS, emit, chatProbe);
    });
  }
  test("compare app fixtures against the reference", async ({browser, chatProbe}) => replay(browser, chatProbe));
} else if (OPTIONS.mode === "reference") {
  if (!OPTIONS.skipCoreChecks) {
    test("core reference checks: search web replay, 3-tier errors, chrome/shortcuts/usage", async ({browser}) => {
      await runCoreChecks(browser, OPTIONS, emit);
    });
  }
  test("inspect reference placements", async ({browser}) => replay(browser));
} else if (OPTIONS.mode === "workspace") {
  test("inspect live workspace conversations", async ({browser}) => replay(browser));
}

async function replay(browser: Browser, probe?: string) {
  const canvas = await browser.newPage();
  const errors: string[] = [];
  const ref = await browser.newPage(context(OPTIONS));
  await mount(ref, OPTIONS.reference);
  const app = await browser.newPage({
    ...context(OPTIONS),
    storageState: OPTIONS.target ? (process.env.AFT_UI_AUDIT_STORAGE_STATE ?? process.env.PRISM_STORAGE_STATE) : undefined,
  });
  const aborted = OPTIONS.target ? await readOnly(app, OPTIONS.target) : new Map<string, number>();
  for (const page of [ref, app]) {
    page.setDefaultTimeout(5000);
    page.setDefaultNavigationTimeout(20000);
    page.on("pageerror", (e) => errors.push(OPTIONS.target ? "Page exception" : e.message));
    page.on("console", (msg) => {
      if (msg.type() !== "error") return;
      if (page === app && OPTIONS.target && consumeAbortedNetworkConsoleError(msg.text(), msg.location().url, aborted)) return;
      errors.push(OPTIONS.target ? "Browser console error" : msg.text());
    });
    if (!OPTIONS.target || page === ref) await page.clock.setFixedTime(new Date(FIXED_TIME));
  }
  try {
    for (const c of OPTIONS.selected) {
      console.log(c.fleet, "#" + c.route);
      for (const width of OPTIONS.widths)
        for (const theme of OPTIONS.themes) {
          const size = {width, height: width === 1440 ? 900 : 844};
          await Promise.all([ref.setViewportSize(size), app.setViewportSize(size)]);
          await inspect(c, theme, width, {ref, app, canvas, probe, errors});
        }
    }
  } finally {
    await Promise.all([ref.close(), app.close(), canvas.close()]);
  }
}

type Surfaces = {ref: Page; app: Page; canvas: Page; probe?: string; errors: string[]};
async function inspect(c: Placement, theme: Theme, width: number, view: Surfaces) {
  const colors = OPTIONS.manifest.colors[theme];
  const layer = view.probe ? (c.tool ? "visual-replay" : "react-render") : OPTIONS.target ? "live-execution" : "reference";
  let r = result(c, theme, width, c.kind === "receipt" ? "closed" : "visible", layer);
  try {
    const body = await openReference(view.ref, c, theme);
    await verifyReference(body, c, colors);
    const reference = sample(body, c);
    r.reference = await capture(reference, DIR, r.key, "reference");
    if (!r.observed) r.observed = `Reference verified for #${c.route} (${theme} ${width}px)`;
    let actual: Locator | undefined;
    if (view.probe) actual = await fixture(view.app, view.probe, c, r, colors);
    if (OPTIONS.target) await workspace(view.app, OPTIONS, c, r);
    if (actual) r.actual = await capture(actual, DIR, r.key, "target");
    await compareImages(view.canvas, DIR, r, OPTIONS.baseline, BEFORE.get(r.key));
    if (c.kind === "receipt" && !OPTIONS.target) {
      save(r, view.errors);
      r = {
        ...result(c, theme, width, "open", layer),
        target: r.target,
        id: r.id,
        observed: actual ? `Open receipt compared for ${c.tool} (visual replay only)` : `Open reference receipt verified for ${c.tool}`,
      };
      await expand(reference, false);
      r.reference = await capture(reference, DIR, r.key, "reference");
      if (actual) {
        await expand(actual, true);
        r.actual = await capture(actual, DIR, r.key, "target");
      }
      await compareImages(view.canvas, DIR, r, OPTIONS.baseline, BEFORE.get(r.key));
    }
  } catch (error) {
    r.observed = message(error);
    recordError(
      r,
      OPTIONS.target ? "Workspace check unavailable. Inspect the authorized session." : message(error),
      OPTIONS.target ? "BLOCKED" : "FAIL",
    );
  }
  save(r, view.errors);
}

function save(row: Result, errors: string[]) {
  for (const error of errors.splice(0)) recordError(row, error);
  emit(row);
}
