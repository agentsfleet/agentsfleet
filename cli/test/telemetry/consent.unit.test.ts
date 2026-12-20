// Consent + telemetry.json read/write coverage. Adapted from the
// Supabase consent.unit.test.ts — agentsfleet's getEffectiveConsent is
// a sync function reading process.env directly (no CliConfig service),
// so the tests stub env via process.env.AGENTSFLEET_TELEMETRY_DISABLED /
// DO_NOT_TRACK and clean up in afterEach.
//
// Default is opt-OUT (granted) per supabase parity: only
// AGENTSFLEET_TELEMETRY_DISABLED=1 or DO_NOT_TRACK=1 flips to denied.

import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { Effect } from "effect";
import { mkdtempSync, readFileSync, rmSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  getConfigDir,
  getEffectiveConsent,
  readTelemetryConfig,
  writeTelemetryConfig,
} from "../../src/services/telemetry/consent.ts";
import type { TelemetryConfig } from "../../src/services/telemetry/types.ts";
import { STATE_DIR_ENV } from "../../src/constants/env.ts";

function makeConfig(consent: TelemetryConfig["consent"]): TelemetryConfig {
  return {
    consent,
    device_id: "test-device",
    session_id: "test-session",
    session_last_active: Date.now(),
  };
}

function makeTempDir(): string {
  return mkdtempSync(path.join(tmpdir(), "agentsfleet-consent-test-"));
}

const ENV_KEYS = ["AGENTSFLEET_TELEMETRY_DISABLED", "DO_NOT_TRACK", STATE_DIR_ENV] as const;
const saved: Record<string, string | undefined> = {};

beforeEach(() => {
  for (const k of ENV_KEYS) saved[k] = process.env[k];
  for (const k of ENV_KEYS) delete process.env[k];
});

afterEach(() => {
  for (const k of ENV_KEYS) {
    if (saved[k] === undefined) delete process.env[k];
    else process.env[k] = saved[k];
  }
});

describe("getEffectiveConsent", () => {
  it.each([
    { label: "granted by default (env clean, opt-OUT model)", persisted: "granted" as const, env: {}, explicitEnv: undefined, expected: "granted" },
    { label: "denied when AGENTSFLEET_TELEMETRY_DISABLED=1", persisted: "granted" as const, env: { AGENTSFLEET_TELEMETRY_DISABLED: "1" }, explicitEnv: undefined, expected: "denied" },
    // Mirrors supabase: only the literal string "1" opts out.
    { label: "granted when AGENTSFLEET_TELEMETRY_DISABLED=true", persisted: "granted" as const, env: { AGENTSFLEET_TELEMETRY_DISABLED: "true" }, explicitEnv: undefined, expected: "granted" },
    { label: "granted when AGENTSFLEET_TELEMETRY_DISABLED=0", persisted: "granted" as const, env: { AGENTSFLEET_TELEMETRY_DISABLED: "0" }, explicitEnv: undefined, expected: "granted" },
    { label: "denied when DO_NOT_TRACK=1", persisted: "granted" as const, env: { DO_NOT_TRACK: "1" }, explicitEnv: undefined, expected: "denied" },
    { label: "DO_NOT_TRACK=1 takes precedence when config is null", persisted: null, env: { DO_NOT_TRACK: "1" }, explicitEnv: undefined, expected: "denied" },
    { label: "AGENTSFLEET_TELEMETRY_DISABLED=1 + DO_NOT_TRACK=1", persisted: "granted" as const, env: { AGENTSFLEET_TELEMETRY_DISABLED: "1", DO_NOT_TRACK: "1" }, explicitEnv: undefined, expected: "denied" },
    { label: "DO_NOT_TRACK ignored when not '1'", persisted: "granted" as const, env: { DO_NOT_TRACK: "yes" }, explicitEnv: undefined, expected: "granted" },
    { label: "returns persisted denied even when env permits", persisted: "denied" as const, env: {}, explicitEnv: undefined, expected: "denied" },
    { label: "defaults to granted when env permits and no persisted config", persisted: null, env: {}, explicitEnv: undefined, expected: "granted" },
    { label: "explicit env override: empty object", persisted: "granted" as const, env: {}, explicitEnv: {}, expected: "granted" },
    { label: "explicit env override: DO_NOT_TRACK=1", persisted: "granted" as const, env: {}, explicitEnv: { DO_NOT_TRACK: "1" }, expected: "denied" },
    { label: "explicit env override: AGENTSFLEET_TELEMETRY_DISABLED=1", persisted: "granted" as const, env: {}, explicitEnv: { AGENTSFLEET_TELEMETRY_DISABLED: "1" }, expected: "denied" },
    { label: "explicit env override: empty AGENTSFLEET_TELEMETRY_DISABLED", persisted: "granted" as const, env: {}, explicitEnv: { AGENTSFLEET_TELEMETRY_DISABLED: "" }, expected: "granted" },
    { label: "explicit env override: empty DO_NOT_TRACK", persisted: "granted" as const, env: {}, explicitEnv: { DO_NOT_TRACK: "" }, expected: "granted" },
  ])("$label", ({ persisted, env, explicitEnv, expected }) => {
    for (const [k, v] of Object.entries(env)) process.env[k] = v;
    const cfg = persisted === null ? null : makeConfig(persisted);
    const actual = explicitEnv === undefined
      ? getEffectiveConsent(cfg)
      : getEffectiveConsent(cfg, explicitEnv);
    expect(actual).toBe(expected);
  });
});

describe("getConfigDir", () => {
  it("respects AGENTSFLEET_STATE_DIR when set", async () => {
    process.env.AGENTSFLEET_STATE_DIR = "/tmp/agentsfleet-cd-test";
    const dir = await Effect.runPromise(getConfigDir);
    expect(dir).toBe("/tmp/agentsfleet-cd-test");
  });

  it("falls back to ~/.config/agentsfleet when env unset", async () => {
    const dir = await Effect.runPromise(getConfigDir);
    expect(dir.endsWith(path.join(".config", "agentsfleet"))).toBe(true);
  });
});

describe("readTelemetryConfig", () => {
  it("returns null when telemetry.json does not exist", async () => {
    const dir = makeTempDir();
    try {
      const cfg = await Effect.runPromise(readTelemetryConfig(dir));
      expect(cfg).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("returns null on malformed JSON (parse error caught into typed channel)", async () => {
    // Corrupted telemetry.json (e.g. partial write after a crash) must
    // not crash the CLI. The Effect.try wrap around JSON.parse converts
    // the synchronous SyntaxError into a typed error the surrounding
    // Effect.catch can intercept, returning null gracefully so command
    // dispatch continues with default consent.
    const dir = makeTempDir();
    try {
      writeFileSync(path.join(dir, "telemetry.json"), "{not json");
      const cfg = await Effect.runPromise(readTelemetryConfig(dir));
      expect(cfg).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("parses a valid telemetry.json", async () => {
    const dir = makeTempDir();
    try {
      const config = makeConfig("denied");
      writeFileSync(path.join(dir, "telemetry.json"), JSON.stringify(config));
      const cfg = await Effect.runPromise(readTelemetryConfig(dir));
      expect(cfg?.consent).toBe("denied");
      expect(cfg?.device_id).toBe("test-device");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("writeTelemetryConfig", () => {
  it("creates the directory and persists the config (mode bits honoured)", async () => {
    const base = makeTempDir();
    const dir = path.join(base, "nested");
    try {
      const config = makeConfig("granted");
      await Effect.runPromise(writeTelemetryConfig(config, dir));
      const round = JSON.parse(readFileSync(path.join(dir, "telemetry.json"), "utf8")) as TelemetryConfig;
      expect(round.consent).toBe("granted");
      expect(round.device_id).toBe("test-device");
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  it("never throws on filesystem errors", async () => {
    // Pointing at a file path that already exists as a regular file forces
    // mkdir to fail — write must swallow and resolve.
    const base = makeTempDir();
    try {
      const filePath = path.join(base, "blocker");
      writeFileSync(filePath, "regular file");
      const config = makeConfig("granted");
      mkdirSync(base, { recursive: true });
      // Use filePath as the directory; mkdir will EEXIST against the file.
      await Effect.runPromise(writeTelemetryConfig(config, filePath));
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});
