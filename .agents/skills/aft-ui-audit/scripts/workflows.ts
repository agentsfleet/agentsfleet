import {mkdirSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";

const DEV_APP_ORIGIN = "https://app-dev.agentsfleet.net";
const ROOT = resolve(import.meta.dirname, "../../../..");
const APP = resolve(ROOT, "ui/packages/app");
// Offline basic-app Playwright specs (70 of 77 top-level specs).
// Excludes acceptance/ (live Clerk/API), the 6 Next.js-server smoke specs
// (a11y, auth-theme, dashboard-smoke, mobile-dashboard, smoke, wake-pulse —
// all 6 run in CI dry-app; deploy-dev qa runs only smoke.spec.ts), and
// models-team-parity (pinned to Linux FreeType pixel width in CI dry-app).
export const SPECS =
  "^((?!.*acceptance/).*/)?(account-settings|account-setup|ai-apps|app-colors|appearance-toggle|approval-recovery|brand-colors|chat-[^/]+|conversation-state-parity|creation-dialogs|empty-fleet-design|fleet-[^/]+|human-app-mcp|human-app-navigation|launch-review-[^/]+|linkwarden-summary-narrow|mcp-chat-activity|mcp-servers-apps|new-fleet|oauth-facade|orbit-analytics|repo-picker-parity|resource-settings|summary-cases|tool-row-parity|turn-surfaces|usage-report|usage-scale|usage-shortcut|ux-[^/]+|web-research-chat)\\.spec\\.ts$";

export async function workflows(output: string, baseUrl = DEV_APP_ORIGIN) {
  const dir = resolve(output, "workflow-evidence");
  mkdirSync(output, {recursive: true});
  mkdirSync(dir);
  const env = {...process.env, BASE_URL: baseUrl, PLAYWRIGHT_JSON_OUTPUT_FILE: resolve(dir, "tests.json")};
  const args = ["bun", "run", "test:e2e", SPECS, "--reporter=line,json", "--output", resolve(dir, "artifacts")];
  writeFileSync(resolve(dir, "command.json"), JSON.stringify({cwd: "ui/packages/app", args, BASE_URL: env.BASE_URL}));
  return Bun.spawn(args, {cwd: APP, env, stdout: "inherit", stderr: "inherit"}).exited;
}

if (import.meta.main) {
  const local = Bun.argv.includes("--local");
  const positional = Bun.argv.slice(2).filter((arg) => arg !== "--local");
  const folder = positional[0] ?? resolve(ROOT, ".tmp/aft-ui-audit", new Date().toISOString().replaceAll(":", "-"));
  const baseUrl = local ? "http://localhost:3100" : DEV_APP_ORIGIN;
  process.exitCode = await workflows(folder, baseUrl);
}
