import type {Browser} from "@playwright/test";
import type {Options, Result} from "./model";
import {desktopChrome, mobileChrome} from "./checks/chrome";
import {errorTiers} from "./checks/errors";
import type {Surface} from "./checks/harness";
import {markdownAndProgress} from "./checks/markdown";
import {searchWalkthrough} from "./checks/search";
import {setupAndConsent} from "./checks/surfaces";
import {checkFiles} from "./files";
import {coreResult, recordError} from "./model";

/** The behavior checks: on the reference page, and on the app as well when `probe` serves it. */
export async function runCoreChecks(browser: Browser, options: Options, emit: (r: Result) => void, probe?: string) {
  await checkFiles(browser, options, emit);
  for (const theme of options.themes) {
    const surface: Surface = {browser, options, emit, probe, theme, colors: options.manifest.colors[theme]};
    await searchWalkthrough(surface);
    await errorTiers(surface);
    if (probe) await markdownAndProgress(surface, probe);
    for (const width of options.widths) {
      await (width < 680 ? mobileChrome(surface, width) : desktopChrome(surface));
      if (probe) await setupAndConsent(surface, probe, width);
    }
  }
  emit(liveBoundary(options));
}

/** Neither the page nor a replayed fixture proves that a tool ran. */
function liveBoundary(options: Options) {
  const live = coreResult(
    "tool-audit",
    "Tool walkthrough",
    "live-tool-execution-boundary",
    "Live backend tool execution (separate from visual fixture replay)",
    options.themes[0],
    options.widths[0],
    "live-execution",
    "Live tool execution requires matching live event, arguments, result, and turn status in an authorized workspace.",
  );
  live.observed = "Offline/reference mode cannot prove live execution; run with --workspace <ID>, AFT_UI_AUDIT_STORAGE_STATE, and --map, or execute aft-readiness on dev.";
  recordError(
    live,
    "Live tool execution not executed in offline mode. Visual replay and React fixture rendering do not prove live sandbox calls.",
    "UNVERIFIED",
  );
  return live;
}
