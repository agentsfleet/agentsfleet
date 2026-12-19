// Builds the shared dry-lane component bundle and Tailwind CSS once before
// Playwright workers spawn so each worker reads from disk instead of repeating
// the full React + PostCSS compilation on every worker and project.
import { execFile } from "node:child_process";
import { mkdir, unlink, writeFile } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import { applicationCss } from "./fleet-output-browser-assets";

const APP_ROOT = path.resolve(import.meta.dirname, "../../..");
const TMP_DIR = path.join(APP_ROOT, ".tmp");
const CHAT_PROBE_PATH = path.join(TMP_DIR, "dry-e2e-chat-probe.js");
const APP_CSS_PATH = path.join(TMP_DIR, "dry-e2e-app.css");
const BUILD_TIMEOUT_MS = 20_000;

export default async function dryGlobalSetup(): Promise<(() => Promise<void>) | undefined> {
  if (process.env.BASE_URL) return undefined;
  delete process.env.AF_DRY_CHAT_PROBE_FILE;
  delete process.env.AF_DRY_APP_CSS_FILE;
  await mkdir(TMP_DIR, { recursive: true });
  const [built, css] = await Promise.all([
    promisify(execFile)("bun", ["tests/e2e/fixtures/chat-browser-build.ts"], {
      cwd: APP_ROOT,
      maxBuffer: 4_000_000,
      timeout: BUILD_TIMEOUT_MS,
    }),
    applicationCss(APP_ROOT),
  ]);
  await Promise.all([
    writeFile(CHAT_PROBE_PATH, built.stdout, "utf8"),
    writeFile(APP_CSS_PATH, css, "utf8"),
  ]);
  process.env.AF_DRY_CHAT_PROBE_FILE = CHAT_PROBE_PATH;
  process.env.AF_DRY_APP_CSS_FILE = APP_CSS_PATH;

  return async () => {
    await Promise.all([
      unlink(CHAT_PROBE_PATH).catch(() => undefined),
      unlink(APP_CSS_PATH).catch(() => undefined),
    ]);
  };
}
