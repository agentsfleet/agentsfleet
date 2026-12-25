import type {Browser, BrowserContextOptions, Page} from "@playwright/test";
import {coreResult, message, recordError, type Colors, type Options, type Result, type Theme, type VerificationLayer} from "../model";

/** Where a behavior check runs: the reference page, and the app as well when `probe` serves it. */
export type Surface = {
  browser: Browser;
  options: Options;
  emit: (r: Result) => void;
  probe?: string;
  theme: Theme;
  colors: Colors;
};

/** The browser settings every audit page shares. */
export const context = (options: Options): BrowserContextOptions => ({
  timezoneId: "UTC",
  locale: "en-US",
  deviceScaleFactor: 1,
  serviceWorkers: "block",
  reducedMotion: options.motion ? "no-preference" : "reduce",
});

export const viewport = (width: number) => ({width, height: width === 1440 ? 900 : 844});

/** Opens a page of its own for `use`, and always closes it. */
export async function onPage<T>({browser, options}: Pick<Surface, "browser" | "options">, width: number, use: (page: Page) => Promise<T>): Promise<T> {
  const page = await browser.newPage({...context(options), viewport: viewport(width)});
  page.setDefaultTimeout(5000);
  try {
    return await use(page);
  } finally {
    await page.close();
  }
}

type Spec = {home: string; id: string; title: string; expected: string; width?: number; layer?: VerificationLayer};

/** One behavior, one observation: what `run` returns, or why it failed. */
export async function check(surface: Surface, spec: Spec, run: (page: Page, r: Result) => Promise<string>) {
  const {options, theme, probe, emit} = surface;
  const width = spec.width ?? 1440;
  const fleet = options.manifest.fleets.find((f) => f.home === spec.home)?.name ?? spec.home;
  const r = coreResult(spec.home, fleet, spec.id, spec.title, theme, width, spec.layer ?? (probe ? "react-render" : "reference"), spec.expected);
  try {
    r.observed = await onPage(surface, width, (page) => run(page, r));
  } catch (err) {
    r.observed = message(err);
    recordError(r, message(err));
  }
  emit(r);
}
