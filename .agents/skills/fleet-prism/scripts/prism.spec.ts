import type {Browser, Page, Locator} from "@playwright/test";
import type {Placement} from "./manifest";
import type {Options, Result} from "./model";
import {appendFileSync, readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {test} from "@/tests/e2e/fixtures/chat-probe";
import {audit, mount, openReference, sample, verifyReference} from "./reference";
import {FIXED_TIME, message, recordError, result} from "./model";
import {expand, fixture, workspace, readOnly} from "./targets";
import {capture, compareImages} from "./evidence";

const DIR = process.env.PRISM_DIR!;
const OPTIONS: Options = JSON.parse(readFileSync(join(DIR, "run.json"), "utf8"));
const BASE: Result[] = OPTIONS.baseline ? JSON.parse(readFileSync(join(OPTIONS.baseline, "results.json"), "utf8")) : [];
const BEFORE = new Map(BASE.map((r) => [r.key, r]));

function emit(row: Result) {
  appendFileSync(join(DIR, "observations.jsonl"), JSON.stringify(row) + "\n");
}

test("exact sidebar, home routes, section titles, keyboard navigation and nested receipts", async ({page, browser}) => {
  writeFileSync(join(DIR, "browser.txt"), browser.version());
  await page.setViewportSize({width: 1440, height: 900});
  await page.clock.setFixedTime(new Date(FIXED_TIME));
  await audit(page, OPTIONS, emit);
});

if (OPTIONS.mode === "fixtures") {
  test("compare app fixtures", async ({browser, chatProbe}) => replay(browser, chatProbe));
} else if (OPTIONS.mode !== "inventory") {
  test("inspect conversations", async ({browser}) => replay(browser));
}

async function replay(browser: Browser, probe?: string) {
  const canvas = await browser.newPage();
  const errors: string[] = [];
  const context = {
    timezoneId: "UTC",
    locale: "en-US",
    deviceScaleFactor: 1,
    serviceWorkers: "block" as const,
    reducedMotion: OPTIONS.motion ? ("no-preference" as const) : ("reduce" as const),
  };
  const ref = await browser.newPage(context);
  await mount(ref, OPTIONS.reference);
  const app = await browser.newPage({...context, storageState: OPTIONS.target ? process.env.PRISM_STORAGE_STATE : undefined});
  if (OPTIONS.target) await readOnly(app, OPTIONS.target);
  for (const page of [ref, app]) {
    page.setDefaultTimeout(5000);
    page.setDefaultNavigationTimeout(20000);
    page.on("pageerror", (e) => errors.push(OPTIONS.target ? "Page exception" : e.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(OPTIONS.target ? "Browser console error" : msg.text());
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
async function inspect(c: Placement, theme: "dark" | "light", width: number, view: Surfaces) {
  let r = result(c, theme, width, c.kind === "receipt" ? "closed" : "visible");
  try {
    const body = await openReference(view.ref, c, theme);
    await verifyReference(body, c, theme);
    const reference = sample(body, c);
    r.reference = await capture(reference, DIR, r.key, "reference");
    let actual: Locator | undefined;
    if (view.probe) actual = await fixture(view.app, view.probe, c, r, theme);
    if (OPTIONS.target) await workspace(view.app, OPTIONS, c, r);
    if (actual) r.actual = await capture(actual, DIR, r.key, "target");
    await compareImages(view.canvas, DIR, r, OPTIONS.baseline, BEFORE.get(r.key));
    if (c.kind === "receipt" && !OPTIONS.target) {
      save(r, view.errors);
      r = {...result(c, theme, width, "open"), target: r.target, id: r.id};
      await expand(reference, false);
      r.reference = await capture(reference, DIR, r.key, "reference");
      if (actual) {
        await expand(actual, true);
        r.actual = await capture(actual, DIR, r.key, "target");
      }
      await compareImages(view.canvas, DIR, r, OPTIONS.baseline, BEFORE.get(r.key));
    }
  } catch (error) {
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
