import {mkdirSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";

const DEV_APP_ORIGIN = "https://app-dev.agentsfleet.net";
const ROOT = resolve(import.meta.dirname, "../../../..");
const APP = resolve(ROOT, "ui/packages/app");
export const SPECS =
  "^((?!.*acceptance/).*/)?(chat-[^/]+|fleet-[^/]+|ux-[^/]+|usage-shortcut|conversation-state-parity|empty-fleet-design|ai-apps|oauth-facade|human-app-mcp|launch-review-[^/]+|linkwarden-summary-narrow|mcp-chat-activity|tool-row-parity|turn-surfaces|web-research-chat)\\.spec\\.ts$";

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
