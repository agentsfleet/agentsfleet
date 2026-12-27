#!/usr/bin/env bun
// Enforce the coverage floor declared in cli/bunfig.toml. Bun 1.4.x
// parses `coverageThreshold` but does NOT fail the test run when the
// floor is missed; this script runs `bun test --coverage`, parses the
// "All files" summary, and exits non-zero if either function% or line%
// falls below the configured floor.
//
// Wired into package.json `test` so CI fails on coverage regressions.

import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { gradeLcov } from "./lcov-grade.mjs";

const SELF = fileURLToPath(import.meta.url);
const CLI_DIR = dirname(dirname(SELF));

function readThreshold() {
  const bunfigPath = join(CLI_DIR, "bunfig.toml");
  const raw = readFileSync(bunfigPath, "utf8");
  const match = raw.match(/coverageThreshold\s*=\s*\{\s*line\s*=\s*([0-9.]+)\s*,\s*function\s*=\s*([0-9.]+)/);
  if (!match) {
    console.error("enforce-coverage: failed to parse coverageThreshold from bunfig.toml");
    process.exit(2);
  }
  return { line: Number(match[1]), func: Number(match[2]) };
}

// The commands the suite shells out to. A box without one fails every case
// that spawns it with `Executable not found in $PATH`, once per case and with
// nothing naming the box; nine of those once scrolled past in a clipped CI log
// and read as nine broken tests. Named once, here, before anything runs.
const REQUIRED_COMMANDS = ["bash", "python3"];

function requireCommands() {
  const missing = REQUIRED_COMMANDS.filter(
    (name) => spawnSync("sh", ["-c", `command -v ${name}`], { stdio: "ignore" }).status !== 0,
  );
  if (missing.length > 0) {
    console.error(`enforce-coverage: this box lacks ${missing.join(", ")}, which the suite shells out to`);
    process.exit(2);
  }
}

function unitTestFiles() {
  const files = [...new Bun.Glob("test/**/*.{test,spec}.{js,ts}").scanSync({ cwd: CLI_DIR })]
    .filter((file) => !(file.startsWith("test/acceptance/") && file.endsWith(".spec.ts")))
    .sort();
  if (files.length === 0) {
    console.error("enforce-coverage: no unit test files matched under test/");
    process.exit(2);
  }
  return files;
}

function runTests() {
  // Delete any prior lcov.info first. parseSummary grades from that file, so a
  // run that exits 0 without rewriting it (a dropped reporter, a bun path
  // change) must fail on a missing file, never grade a stale green.
  rmSync(join(CLI_DIR, "coverage", "lcov.info"), { force: true });
  // Run every test file outside test/acceptance/**/*.spec.ts under coverage
  // (including test/acceptance/**/*.test.ts harness checks and
  // test/login.acceptance.spec.ts); test/acceptance/**/*.spec.ts runs once in
  // test:acceptance:deterministic:run or live acceptance rather than twice.
  // Default NO_COLOR=1 so interactive TTY runs match piped CI output deterministically.
  // --timeout 30000: spawn-based help-e2e / PTY tests flake at bun's 5s default
  // under parallel test-lane load; give the built-binary spawns realistic time.
  const files = unitTestFiles();
  const result = spawnSync("bun", ["test", "--coverage", "--timeout", "30000", ...files], {
    cwd: CLI_DIR,
    env: { ...process.env, NO_COLOR: process.env.NO_COLOR ?? "1" },
    // Inherited, because a pipe held here is cut when this script exits and the
    // failing test's output is lost.
    stdio: ["ignore", "inherit", "inherit"],
  });
  if (result.status !== 0) {
    console.error(`enforce-coverage: bun test exited ${result.status}`);
    process.exit(result.status ?? 1);
  }
}

function parseSummary() {
  const lcovPath = join(CLI_DIR, "coverage", "lcov.info");
  let raw;
  try {
    raw = readFileSync(lcovPath, "utf8");
  } catch {
    console.error(`enforce-coverage: missing ${lcovPath} — did bun test --coverage run?`);
    process.exit(2);
  }
  try {
    return gradeLcov(raw);
  } catch (err) {
    console.error(`enforce-coverage: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(2);
  }
}

function main() {
  const threshold = readThreshold();
  requireCommands();
  runTests();
  const { fn, line, uncovered } = parseSummary();
  const floorFn = threshold.func * 100;
  const floorLine = threshold.line * 100;
  console.log("");
  console.log(`enforce-coverage: floor function=${floorFn.toFixed(2)}% line=${floorLine.toFixed(2)}%`);
  console.log(`enforce-coverage: actual function=${fn.toFixed(2)}% line=${line.toFixed(2)}%`);
  if (fn < floorFn || line < floorLine) {
    console.error("enforce-coverage: FAIL — coverage below configured floor");
    if (line < floorLine && uncovered.length > 0) {
      console.error(`enforce-coverage: ${uncovered.length} uncovered line(s):`);
      for (const u of uncovered) console.error(`  ${u}`);
    }
    process.exit(1);
  }
  console.log("enforce-coverage: PASS");
}

main();
