import crypto from "node:crypto";
import os from "node:os";
import path from "node:path";

import { CLI_SESSION_CACHE_ENV, revokeAndRemoveSessionCache } from "./fixtures/session-cache.ts";
import { CLERK_SECRET_KEY_ENV } from "./fixtures/constants.ts";

const ACCEPTANCE_LANE = {
  deterministic: "deterministic",
  live: "live",
} as const;

const TERMINAL_OUTCOME = {
  passed: "passed",
  failed: "failed",
  preflightFailed: "preflight_failed",
  summaryMissing: "summary_missing",
  testsSkipped: "tests_skipped",
} as const;

export const BUN_TEST_TIMEOUT_MS = 120_000;
const PREFLIGHT_TIMEOUT_MS = 120_000;
// Strict timeout ladder: BUN_TEST_TIMEOUT_MS (120s) < FILE_PROCESS_TIMEOUT_MS
// (900s) < smallest CI acceptance-cli job timeout (`deploy-dev-acceptance.yml:153`
// `timeout-minutes: 20` = 1200s; `post-release.yml:89` `timeout-minutes: 25` =
// 1500s), so run-lane.ts reaps a wedged spec and revokes cached sessions before
// CI cancels the job.
export const FILE_PROCESS_TIMEOUT_MS = 900_000;
const SUMMARY_TAIL_MAX_CHARACTERS = 64 * 1024;
const PREFLIGHT_ENTRYPOINT = "test/acceptance/global-setup.ts";
const LIVE_TEARDOWN_PRELOAD = "./test/acceptance/global-teardown.ts";
export const LIVE_FILE_CONCURRENCY = 5;
export const DETERMINISTIC_FILE_CONCURRENCY = 4;
export const LIVE_HANDSHAKE_FILE = "test/acceptance/lifecycle-after-login.spec.ts";
// The only two specs that mutate the shared `admin` tenant provider posture;
// they run sequentially inside one pool unit so they never conflict with each
// other and never stall behind unrelated `regular`-tenant specs.
export const LIVE_ADMIN_SERIAL_GROUP: ReadonlyArray<string> = [
  "test/acceptance/referential-integrity.spec.ts",
  "test/acceptance/tenant-provider-mutation.spec.ts",
];
const SUMMARY_EVENT = "cli_acceptance_lane_summary";
const REGISTERED_RE = /Ran\s+(\d+)\s+tests?\b/;
const PASSED_RE = /(\d+)\s+pass\b/;
const FAILED_RE = /(\d+)\s+fail\b/;
const SKIPPED_RE = /(\d+)\s+skip\b/;
// Every acceptance spec the deterministic lane runs (`*.test.ts` harness unit
// checks run in `test-unit-cli` via `bun test`). A `.spec.ts` not on the live
// list runs here, so a new spec cannot land in no lane at all.
const ACCEPTANCE_FILE_GLOB = "test/acceptance/**/*.spec.ts";

export type AcceptanceLane = (typeof ACCEPTANCE_LANE)[keyof typeof ACCEPTANCE_LANE];

export interface LaneCounts {
  readonly registered: number;
  readonly passed: number;
  readonly failed: number;
  readonly skipped: number;
}

// Ordered longest-processing-time-first (LPT) so slow prime journeys start at
// t = 0 instead of trailing at the end of the worker queue.
const LIVE_ACCEPTANCE_FILES: ReadonlyArray<string> = [
  "test/acceptance/lifecycle-after-login.spec.ts",
  "test/acceptance/journeys/envoy-live.spec.ts",
  "test/acceptance/journeys/dispatcher-live.spec.ts",
  "test/acceptance/journeys/smith-live.spec.ts",
  "test/acceptance/journeys/scout-live.spec.ts",
  "test/acceptance/journeys/workspace-handoff-live.spec.ts",
  "test/acceptance/memory-search-live.spec.ts",
  "test/acceptance/usage-live.spec.ts",
  "test/acceptance/lifecycle-with-token.spec.ts",
  "test/acceptance/logs-turns-live.spec.ts",
  "test/acceptance/api-key-rotation-live.spec.ts",
  "test/acceptance/platform-operator-live.spec.ts",
  "test/acceptance/secret-vault.spec.ts",
  "test/acceptance/concurrency.spec.ts",
  "test/acceptance/fleet-update-delete.spec.ts",
  "test/acceptance/referential-integrity.spec.ts",
  "test/acceptance/tenant-provider-mutation.spec.ts",
  "test/acceptance/schedule-live.spec.ts",
  "test/acceptance/workspace-mutation.spec.ts",
  "test/acceptance/perf.spec.ts",
  "test/acceptance/chat-negatives.spec.ts",
  "test/acceptance/login-negatives.spec.ts",
];

export interface CommandResult {
  readonly exitCode: number;
  readonly outputTail: string;
}

interface LaneResult {
  readonly exitCode: number;
  readonly counts: LaneCounts | null;
}

export type WorkUnit = ReadonlyArray<string>;

export interface LiveExecutionPlan {
  readonly handshake: string;
  readonly units: ReadonlyArray<WorkUnit>;
}

export function parseLaneCounts(output: string): LaneCounts | null {
  const registered = readCount(output, REGISTERED_RE);
  const passed = readCount(output, PASSED_RE);
  const failed = readCount(output, FAILED_RE);
  if (registered === null || passed === null || failed === null) return null;
  return {
    registered,
    passed,
    failed,
    skipped: readCount(output, SKIPPED_RE) ?? 0,
  };
}

function readCount(output: string, pattern: RegExp): number | null {
  const value = output.match(pattern)?.[1];
  if (value === undefined) return null;
  const parsed = Number.parseInt(value, 10);
  return Number.isFinite(parsed) ? parsed : null;
}

export function deterministicAcceptanceFiles(root: string): ReadonlyArray<string> {
  const live = new Set(LIVE_ACCEPTANCE_FILES);
  return [...new Bun.Glob(ACCEPTANCE_FILE_GLOB).scanSync({ cwd: root })]
    .filter((file) => !live.has(file))
    .sort();
}

// A deterministic file that skips is a live-only file put in the wrong lane:
// without an https target it registers skip-only placeholders and passes
// having proved nothing. The deterministic lane therefore fails on any skip.
export function laneOutcome(
  lane: AcceptanceLane,
  exitCode: number,
  counts: LaneCounts,
): { readonly exitCode: number; readonly terminalOutcome: string } {
  if (exitCode !== 0) return { exitCode, terminalOutcome: TERMINAL_OUTCOME.failed };
  if (lane === ACCEPTANCE_LANE.deterministic && counts.skipped > 0) {
    return { exitCode: 1, terminalOutcome: TERMINAL_OUTCOME.testsSkipped };
  }
  return { exitCode, terminalOutcome: TERMINAL_OUTCOME.passed };
}

export function liveExecutionPlan(): LiveExecutionPlan {
  const adminSet = new Set(LIVE_ADMIN_SERIAL_GROUP);
  const units: WorkUnit[] = [];
  let adminInserted = false;
  for (const file of LIVE_ACCEPTANCE_FILES) {
    if (file === LIVE_HANDSHAKE_FILE) continue;
    if (adminSet.has(file)) {
      if (!adminInserted) {
        units.push(LIVE_ADMIN_SERIAL_GROUP);
        adminInserted = true;
      }
      continue;
    }
    units.push([file]);
  }
  return { handshake: LIVE_HANDSHAKE_FILE, units };
}

export function acceptanceTestCommand(
  lane: AcceptanceLane,
  files: ReadonlyArray<string>,
): ReadonlyArray<string> {
  return [
    "bun", "test",
    ...(lane === ACCEPTANCE_LANE.live ? ["--preload", LIVE_TEARDOWN_PRELOAD] : []),
    "--timeout", String(BUN_TEST_TIMEOUT_MS),
    ...files,
  ];
}

export async function executeAndStream(
  command: ReadonlyArray<string>,
  timeoutMs: number,
  extraEnv?: Readonly<Record<string, string>>,
): Promise<CommandResult> {
  const env = extraEnv ? { ...process.env, ...extraEnv } : process.env;
  const child = Bun.spawn([...command], { cwd: process.cwd(), env, stdout: "pipe", stderr: "pipe" });
  let timedOut = false;
  let exited = false;
  const timer = setTimeout(() => { timedOut = true; child.kill("SIGKILL"); }, timeoutMs);
  try {
    const [stdoutTail, stderrTail, exitCode] = await Promise.all([
      streamTail(child.stdout, process.stdout),
      streamTail(child.stderr, process.stderr),
      child.exited.then((code) => { exited = true; return code; }),
    ]);
    return { exitCode: timedOut ? 124 : exitCode, outputTail: `${stdoutTail}\n${stderrTail}` };
  } finally {
    clearTimeout(timer);
    if (!exited) {
      child.kill("SIGKILL");
      await child.exited.catch(() => undefined);
    }
  }
}

function parseLane(value: string | undefined): AcceptanceLane {
  if (value === ACCEPTANCE_LANE.deterministic || value === ACCEPTANCE_LANE.live) {
    return value;
  }
  throw new Error(`acceptance lane must be ${ACCEPTANCE_LANE.deterministic} or ${ACCEPTANCE_LANE.live}`);
}

async function runTestFile(
  lane: AcceptanceLane,
  file: string,
  extraEnv?: Readonly<Record<string, string>>,
): Promise<LaneResult> {
  const result = await executeAndStream(acceptanceTestCommand(lane, [file]), FILE_PROCESS_TIMEOUT_MS, extraEnv);
  return { exitCode: result.exitCode, counts: parseLaneCounts(result.outputTail) };
}

async function runBoundedUnits(
  lane: AcceptanceLane,
  units: ReadonlyArray<WorkUnit>,
  concurrency: number,
  extraEnv?: Readonly<Record<string, string>>,
): Promise<ReadonlyArray<LaneResult>> {
  const results: LaneResult[] = [];
  let nextIndex = 0;
  async function worker(): Promise<void> {
    while (nextIndex < units.length) {
      const unit = units[nextIndex++];
      if (!unit) continue;
      for (const file of unit) results.push(await runTestFile(lane, file, extraEnv));
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, units.length) }, worker));
  return results;
}

function combineLaneResults(results: ReadonlyArray<LaneResult>): LaneResult {
  let registered = 0, passed = 0, failed = 0, skipped = 0;
  for (const result of results) {
    if (result.counts === null) return { exitCode: 1, counts: null };
    registered += result.counts.registered;
    passed += result.counts.passed;
    failed += result.counts.failed;
    skipped += result.counts.skipped;
  }
  return { exitCode: results.every((r) => r.exitCode === 0) ? 0 : 1, counts: { registered, passed, failed, skipped } };
}

async function streamTail(stream: ReadableStream<Uint8Array>, destination: NodeJS.WriteStream): Promise<string> {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let tail = "";
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      destination.write(value);
      tail = `${tail}${decoder.decode(value, { stream: true })}`.slice(-SUMMARY_TAIL_MAX_CHARACTERS);
    }
    return `${tail}${decoder.decode()}`.slice(-SUMMARY_TAIL_MAX_CHARACTERS);
  } finally {
    reader.releaseLock();
  }
}

function writeSummary(lane: AcceptanceLane, counts: LaneCounts, durationMs: number, terminalOutcome: string): void {
  process.stdout.write(
    `${SUMMARY_EVENT} lane=${lane} registered=${counts.registered} passed=${counts.passed} ` +
      `failed=${counts.failed} skipped=${counts.skipped} duration_ms=${durationMs} terminal_outcome=${terminalOutcome}\n`,
  );
}

async function runLiveLane(startedAt: number): Promise<number> {
  const cachePath = path.join(os.tmpdir(), `agentsfleet-cli-sessions-${crypto.randomUUID()}.json`);
  const cacheEnv = { [CLI_SESSION_CACHE_ENV]: cachePath };
  let cleanupPromise: Promise<void> | null = null;
  const cleanup = (): Promise<void> => {
    cleanupPromise ??= revokeAndRemoveSessionCache(process.env[CLERK_SECRET_KEY_ENV], cachePath);
    return cleanupPromise;
  };
  const onSignal = (signal: NodeJS.Signals): void => {
    void cleanup().finally(() => { process.exit(signal === "SIGINT" ? 130 : 143); });
  };
  process.once("SIGINT", onSignal);
  process.once("SIGTERM", onSignal);
  try {
    const preflight = await executeAndStream(["bun", PREFLIGHT_ENTRYPOINT], PREFLIGHT_TIMEOUT_MS, cacheEnv);
    if (preflight.exitCode !== 0) {
      writeSummary(ACCEPTANCE_LANE.live, { registered: 0, passed: 0, failed: 1, skipped: 0 },
        Date.now() - startedAt, TERMINAL_OUTCOME.preflightFailed);
      return preflight.exitCode;
    }
    const plan = liveExecutionPlan();
    const handshake = await runTestFile(ACCEPTANCE_LANE.live, plan.handshake, cacheEnv);
    if (handshake.exitCode !== 0 || handshake.counts === null) {
      const counts = handshake.counts ?? { registered: 0, passed: 0, failed: 1, skipped: 0 };
      writeSummary(ACCEPTANCE_LANE.live, counts, Date.now() - startedAt, TERMINAL_OUTCOME.failed);
      return 1;
    }
    const result = combineLaneResults([
      handshake,
      ...await runBoundedUnits(ACCEPTANCE_LANE.live, plan.units, LIVE_FILE_CONCURRENCY, cacheEnv),
    ]);
    return finishLane(ACCEPTANCE_LANE.live, result, startedAt);
  } finally {
    process.off("SIGINT", onSignal);
    process.off("SIGTERM", onSignal);
    await cleanup();
  }
}

function finishLane(lane: AcceptanceLane, result: LaneResult, startedAt: number): number {
  const counts = result.counts;
  if (counts === null) {
    writeSummary(lane, { registered: 0, passed: 0, failed: 1, skipped: 0 },
      Date.now() - startedAt, TERMINAL_OUTCOME.summaryMissing);
    return 1;
  }
  const outcome = laneOutcome(lane, result.exitCode, counts);
  writeSummary(lane, counts, Date.now() - startedAt, outcome.terminalOutcome);
  return outcome.exitCode;
}

async function runLane(lane: AcceptanceLane): Promise<number> {
  const startedAt = Date.now();
  if (lane === ACCEPTANCE_LANE.live) return runLiveLane(startedAt);
  const units: ReadonlyArray<WorkUnit> = deterministicAcceptanceFiles(process.cwd()).map((file) => [file]);
  const result = combineLaneResults(await runBoundedUnits(lane, units, DETERMINISTIC_FILE_CONCURRENCY));
  return finishLane(lane, result, startedAt);
}

if (import.meta.main) {
  try {
    process.exitCode = await runLane(parseLane(process.argv[2]));
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`${message}\n`);
    process.exitCode = 1;
  }
}
