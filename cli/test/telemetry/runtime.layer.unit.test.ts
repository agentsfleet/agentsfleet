// telemetryRuntimeLayer coverage. agentsfleet's runtime layer reads
// process.env / process.stdout.isTTY / os directly — there is no
// CliConfig service to mock. Tests stub env (AGENTSFLEET_TELEMETRY_DISABLED,
// DO_NOT_TRACK, AGENTSFLEET_TELEMETRY_DEBUG, CI, AGENTSFLEET_STATE_DIR) plus
// process.stdout.isTTY for each case and clean up in afterEach.

import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { Effect } from "effect";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { useFreshStateDir } from "../helpers-cli-state.ts";
import { telemetryRuntimeLayer } from "../../src/services/telemetry/runtime.layer.ts";
import { TelemetryRuntime } from "../../src/services/telemetry/runtime.service.ts";

const ENV_KEYS = [
  "AGENTSFLEET_TELEMETRY_DISABLED",
  "DO_NOT_TRACK",
  "AGENTSFLEET_TELEMETRY_DEBUG",
  "CI",
  "GITHUB_ACTIONS",
  "GITLAB_CI",
  "CIRCLECI",
  "JENKINS_URL",
  "BUILDKITE",
] as const;

const stateDir = useFreshStateDir();
const saved: Record<string, string | undefined> = {};
let savedIsTty: unknown;

beforeEach(() => {
  for (const k of ENV_KEYS) saved[k] = process.env[k];
  for (const k of ENV_KEYS) delete process.env[k];
  savedIsTty = process.stdout.isTTY;
  setTty(false);
});

afterEach(() => {
  for (const k of ENV_KEYS) {
    if (saved[k] === undefined) delete process.env[k];
    else process.env[k] = saved[k];
  }
  Object.defineProperty(process.stdout, "isTTY", { value: savedIsTty, configurable: true });
});

function setTty(value: boolean): void {
  Object.defineProperty(process.stdout, "isTTY", { value, configurable: true });
}

async function buildRuntime() {
  return await Effect.runPromise(
    Effect.gen(function* () {
      return yield* TelemetryRuntime;
    }).pipe(Effect.provide(telemetryRuntimeLayer)),
  );
}

describe("telemetryRuntimeLayer", () => {
  it("grants + bootstraps telemetry.json and populates runtime metadata on clean first run", async () => {
    const dir = stateDir();
    const rt = await buildRuntime();
    expect(rt.consent).toBe("granted");
    expect(rt.isFirstRun).toBe(true);
    expect(rt.isCi).toBe(false);
    expect(existsSync(path.join(dir, "telemetry.json"))).toBe(true);
    expect(typeof rt.deviceId).toBe("string");
    expect(typeof rt.sessionId).toBe("string");
    expect(rt.configDir).toBe(dir);
    expect(rt.tracesDir).toBe(`${dir}/traces`);
    expect(typeof rt.os).toBe("string");
    expect(typeof rt.arch).toBe("string");
    expect(typeof rt.cliVersion).toBe("string");
    expect(rt.cliVersion.length).toBeGreaterThan(0);
  });

  it.each([
    { label: "AGENTSFLEET_TELEMETRY_DISABLED=1", envKey: "AGENTSFLEET_TELEMETRY_DISABLED", seedGranted: false },
    { label: "DO_NOT_TRACK=1 (wins over telemetry.json granted)", envKey: "DO_NOT_TRACK", seedGranted: true },
  ])("denies when $label", async ({ envKey, seedGranted }) => {
    const dir = stateDir();
    process.env[envKey] = "1";
    if (seedGranted) {
      mkdirSync(dir, { recursive: true });
      writeFileSync(
        path.join(dir, "telemetry.json"),
        JSON.stringify({
          consent: "granted",
          device_id: "x",
          session_id: "y",
          session_last_active: Date.now(),
        }),
      );
    }
    const rt = await buildRuntime();
    expect(rt.consent).toBe("denied");
  });

  it("emits the first-run notice on stderr when granted + TTY", async () => {
    setTty(true);
    const chunks: string[] = [];
    const original = process.stderr.write.bind(process.stderr);
    process.stderr.write = ((chunk: unknown) => {
      chunks.push(String(chunk));
      return true;
    }) as typeof process.stderr.write;
    try {
      const rt = await buildRuntime();
      expect(rt.isTty).toBe(true);
      expect(chunks.join("")).toContain("agentsfleet");
    } finally {
      process.stderr.write = original;
    }
  });

  it.each([
    { envKey: "CI", value: "true" },
    { envKey: "GITHUB_ACTIONS", value: "1" },
  ])("detects CI via $envKey=$value", async ({ envKey, value }) => {
    process.env[envKey] = value;
    const rt = await buildRuntime();
    expect(rt.isCi).toBe(true);
  });

  it.each([
    { value: "1", expected: true },
    { value: "true", expected: true },
    { value: "yes", expected: false },
  ])("AGENTSFLEET_TELEMETRY_DEBUG=$value yields showDebug=$expected", async ({ value, expected }) => {
    process.env.AGENTSFLEET_TELEMETRY_DEBUG = value;
    const rt = await buildRuntime();
    expect(rt.showDebug).toBe(expected);
  });

  it("surfaces persisted distinctId when telemetry.json carries one", async () => {
    const dir = stateDir();
    mkdirSync(dir, { recursive: true });
    writeFileSync(
      path.join(dir, "telemetry.json"),
      JSON.stringify({
        consent: "granted",
        device_id: "anything",
        session_id: "anything",
        session_last_active: Date.now(),
        distinct_id: "user-123",
      }),
    );
    const rt = await buildRuntime();
    expect(rt.distinctId).toBe("user-123");
  });
});
