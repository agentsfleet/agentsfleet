import type {Browser, Locator, Page} from "@playwright/test";
import {deepStrictEqual, equal, ok} from "node:assert/strict";
import {withHumanAppDownloads} from "../../../../tests/fixtures/human-app-downloads";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {coreResult, message, recordError, type FileEvidence, type Options, type Result} from "./model";
import {load} from "./reference";

async function save(page: Page, link: Locator, name: string, touch: boolean) {
  if (!touch) {
    await link.hover();
    equal(await link.locator(".file-save").evaluate(el => getComputedStyle(el).opacity), "1");
    await page.mouse.move(0, 0);
    await link.focus();
  }
  equal(await link.locator(".file-save").evaluate(el => getComputedStyle(el).opacity), "1");
  const [download] = await Promise.all([page.waitForEvent("download"), touch ? link.tap() : link.press("Enter")]);
  equal(download.suggestedFilename(), name);
  const failure = await download.failure();
  equal(failure, null, name + " " + failure);
  const bytes = readFileSync(await download.path());
  await download.delete();
  return bytes;
}

async function exercise(page: Page, theme: string, touch: boolean, document: string) {
  await load(page, document + "#files-delivered", theme);
  const delivery = page.locator("#delivered-files");
  for (const [name, asset] of [["reserved-domains.png", "iana-reserved-domains.png"], ["domain-review.zip", "domain-review.zip"]]) {
    const original = readFileSync(resolve(import.meta.dirname, "../../../../docs/ux-assets", asset));
    const link = delivery.getByRole("link", {name: "Save as… " + name, exact: true});
    deepStrictEqual(await save(page, link, name, touch), original);
  }
  const bytes = Buffer.from([0, 255, 65, 13, 10]);
  const filename = "Quarterly review 東京.bin";
  await page.locator("#file-input").setInputFiles({name: filename, mimeType: "application/octet-stream", buffer: bytes});
  await page.locator("#send-message").click();
  deepStrictEqual(await save(page, page.getByRole("link", {name: "Save as… " + filename}), filename, touch), bytes);

  await load(page, document + "#chat-files", theme);
  const states = page.locator("#chat-files");
  await states.getByRole("button", {name: "Cancel delivery of test-logs.zip"}).click();
  equal(await states.locator("small").getByText("Cancelled", {exact: true}).count(), 1);
  equal(await states.locator("a[download]").count(), 0);
  await states.getByRole("button", {name: "Retry delivery of title-tests.csv"}).click();
  const csv = await save(page, states.locator("a[download]"), "title-tests.csv", touch);
  equal(csv.toString(), "test,result\ntrailing question mark,pass\ntrailing period,pass\n");

  await load(page, document + "#files-restored", theme);
  const original = await save(page, page.locator("#files-restored a[download]"), "title-check.txt", touch);
  const updated = await save(page, page.locator("#files-verified a[download]"), "title-check.txt", touch);
  ok(original.toString().includes("test: FAIL") && updated.toString().includes("test: PASS"));
  deepStrictEqual(await save(page, page.locator("#files-restored a[download]"), "title-check.txt", touch), original);
}

export async function checkFiles(browser: Browser, options: Options, emit: (r: Result) => void) {
  await withHumanAppDownloads(options.reference, origin => matrix(browser, options, emit, origin));
}

async function matrix(browser: Browser, options: Options, emit: (r: Result) => void, origin: string) {
  for (const theme of options.themes) for (const width of options.widths) {
    const touch = width < 1440;
    const row = coreResult("tool-audit", "Tool walkthrough", "files-delivered", "Save conversation files", theme, width,
      "reference", "Exact ZIP, PNG and sent bytes, retry and recovery of the original named version");
    const page = await browser.newPage({hasTouch: touch, viewport: {width, height: touch ? 844 : 900}});
    page.setDefaultTimeout(5000);
    try {
      await page.route(url => url.origin !== origin, route => route.abort());
      await exercise(page, theme, touch, origin + "/docs/human_app.html");
      row.observed = "Saved local samples match, including the earlier version after retry and restore examples.";
    } catch (error) {
      recordError(row, message(error));
    } finally {
      await page.close();
    }
    emit(row);
  }
}

// Compare against the authorized recording, never a digest supplied by the page.
// Fetch only the constructed same-origin attachment URL. Do not persist user bytes.
export async function verifyRecordedFiles(scope: Locator, workspace: string, fleet: string, files: FileEvidence[]) {
  for (const file of files) {
    const path = `/live/v1/workspaces/${workspace}/fleets/${fleet}/turns/${file.turnId}/artifacts/${file.artifactId}/download`;
    const link = scope.locator(`a.upload-chip[download][href="${path}"]`);
    await link.waitFor({state: "visible"});
    const matches = await link.evaluate(async (node, {path, file}) => {
      if (!(node instanceof HTMLAnchorElement) || node.href !== location.origin + path) return false;
      const result = await fetch(location.origin + path, {mode: "same-origin", redirect: "error", cache: "no-store"});
      if (result.status !== 200 || !result.headers.get("content-disposition")?.startsWith("attachment;") ||
          !result.headers.get("cache-control")?.includes("no-store") || !result.body) return false;
      const reader = result.body.getReader();
      const bytes = new Uint8Array(file.sizeBytes);
      let offset = 0;
      for (;;) {
        const chunk = await reader.read();
        if (chunk.done) break;
        if (offset + chunk.value.length > bytes.length) {
          await reader.cancel();
          return false;
        }
        bytes.set(chunk.value, offset);
        offset += chunk.value.length;
      }
      if (offset !== bytes.length) return false;
      const sum = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
      return Array.from(sum, byte => byte.toString(16).padStart(2, "0")).join("") === file.sha256;
    }, {path, file});
    ok(matches, "Recorded attachment headers, byte length or digest differed");
  }
}
