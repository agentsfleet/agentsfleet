import {mkdirSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";

const ROOT = resolve(import.meta.dirname, "../../../..");
const APP = resolve(ROOT, "ui/packages/app");
const SPECS =
  "^((?!acceptance/).*/)?(chat-[^/]+|fleet-[^/]+|ux-[^/]+|conversation-state-parity|empty-fleet-design|human-app-mcp|launch-review-[^/]+|linkwarden-summary-narrow|mcp-chat-activity|tool-row-parity|turn-surfaces|web-research-chat)\\.spec\\.ts$";

export async function workflows(output: string) {
  const dir = resolve(output, "workflow-evidence");
  mkdirSync(output, {recursive: true});
  mkdirSync(dir);
  const env = {...process.env, BASE_URL: "http://localhost:3100", PLAYWRIGHT_JSON_OUTPUT_FILE: resolve(dir, "tests.json")};
  const args = ["bun", "run", "test:e2e", SPECS, "--reporter=line,json", "--output", resolve(dir, "artifacts")];
  writeFileSync(resolve(dir, "command.json"), JSON.stringify({cwd: "ui/packages/app", args, BASE_URL: env.BASE_URL}));
  return Bun.spawn(args, {cwd: APP, env, stdout: "inherit", stderr: "inherit"}).exited;
}

if (import.meta.main) {
  const folder = Bun.argv[2] ?? resolve(ROOT, ".tmp/fleet-prism", new Date().toISOString().replaceAll(":", "-"));
  process.exitCode = await workflows(folder);
}
