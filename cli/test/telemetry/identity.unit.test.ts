// Identity resolution coverage. resolveIdentity persists into
// `telemetry.json` as the single source of truth (mirrors supabase's
// `~/Projects/oss/cli/apps/cli/src/shared/telemetry/identity.ts`).
// Tests redirect AGENTSFLEET_STATE_DIR to a per-case temp directory.

import { describe, expect, it } from "bun:test";
import { Effect } from "effect";
import { useFreshStateDir } from "../helpers-cli-state.ts";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import {
  clearDistinctId,
  resolveIdentity,
  saveDistinctId,
} from "../../src/services/telemetry/identity.ts";
import type { TelemetryConfig } from "../../src/services/telemetry/types.ts";

const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const SECONDS_PER_MINUTE = 60;
const MS_PER_SECOND = 1000 as const;

const stateDir = useFreshStateDir();

function writeTelemetry(dir: string, body: TelemetryConfig): void {
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, "telemetry.json"), JSON.stringify(body));
}

function readTelemetry(dir: string): TelemetryConfig {
  return JSON.parse(readFileSync(path.join(dir, "telemetry.json"), "utf8"));
}

describe("resolveIdentity", () => {
  it("bootstraps device_id, session_id, isFirstRun=true, persists telemetry.json, and omits distinctId on first run", async () => {
    const dir = stateDir();
    const id = await Effect.runPromise(resolveIdentity(dir));
    expect(id.deviceId).toMatch(UUID_PATTERN);
    expect(id.sessionId).toMatch(UUID_PATTERN);
    expect(id.isFirstRun).toBe(true);
    expect(id.distinctId).toBeUndefined();
    expect(existsSync(path.join(dir, "telemetry.json"))).toBe(true);
  });

  it("preserves device_id and reports isFirstRun=false when telemetry.json already exists", async () => {
    const dir = stateDir();
    const existingDevice = "11111111-1111-4111-8111-111111111111";
    const existingSession = "22222222-2222-4222-8222-222222222222";
    writeTelemetry(dir, {
      consent: "granted",
      device_id: existingDevice,
      session_id: existingSession,
      session_last_active: Date.now(),
    });
    const id = await Effect.runPromise(resolveIdentity(dir));
    expect(id.deviceId).toBe(existingDevice);
    expect(id.isFirstRun).toBe(false);
  });

  it("preserves session_id when last activity is within the 30-minute window", async () => {
    const dir = stateDir();
    const sessionId = "33333333-3333-4333-8333-333333333333";
    writeTelemetry(dir, {
      consent: "granted",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: sessionId,
      session_last_active: Date.now() - 10 * SECONDS_PER_MINUTE * MS_PER_SECOND,
    });
    const id = await Effect.runPromise(resolveIdentity(dir));
    expect(id.sessionId).toBe(sessionId);
  });

  it("rotates session_id after 30 minutes of inactivity", async () => {
    const dir = stateDir();
    const oldSessionId = "44444444-4444-4444-8444-444444444444";
    writeTelemetry(dir, {
      consent: "granted",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: oldSessionId,
      session_last_active: Date.now() - 31 * SECONDS_PER_MINUTE * MS_PER_SECOND,
    });
    const id = await Effect.runPromise(resolveIdentity(dir));
    expect(id.sessionId).not.toBe(oldSessionId);
    expect(id.sessionId).toMatch(UUID_PATTERN);
  });

  it("persists an updated session_last_active on every call", async () => {
    const dir = stateDir();
    const before = Date.now();
    writeTelemetry(dir, {
      consent: "granted",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: "22222222-2222-4222-8222-222222222222",
      session_last_active: Date.now() - 5000,
    });
    await Effect.runPromise(resolveIdentity(dir));
    const written = readTelemetry(dir);
    expect(written.session_last_active).toBeGreaterThanOrEqual(before);
  });

  it("surfaces persisted distinctId from telemetry.json", async () => {
    const dir = stateDir();
    writeTelemetry(dir, {
      consent: "granted",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: "22222222-2222-4222-8222-222222222222",
      session_last_active: Date.now(),
      distinct_id: "user-42",
    });
    const id = await Effect.runPromise(resolveIdentity(dir));
    expect(id.distinctId).toBe("user-42");
  });
});

describe("saveDistinctId", () => {
  it("writes a new telemetry.json carrying the distinct_id", async () => {
    const dir = stateDir();
    await Effect.runPromise(saveDistinctId(dir, "user-99"));
    const written = readTelemetry(dir);
    expect(written.distinct_id).toBe("user-99");
    expect(written.consent).toBe("granted"); // default when no prior config
  });

  it("preserves the existing consent value when one is persisted", async () => {
    const dir = stateDir();
    writeTelemetry(dir, {
      consent: "denied",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: "22222222-2222-4222-8222-222222222222",
      session_last_active: 1,
    });
    await Effect.runPromise(saveDistinctId(dir, "user-100"));
    const written = readTelemetry(dir);
    expect(written.consent).toBe("denied");
    expect(written.distinct_id).toBe("user-100");
  });
});

describe("clearDistinctId", () => {
  it("rewrites telemetry.json without the distinct_id field", async () => {
    const dir = stateDir();
    writeTelemetry(dir, {
      consent: "granted",
      device_id: "11111111-1111-4111-8111-111111111111",
      session_id: "22222222-2222-4222-8222-222222222222",
      session_last_active: 1,
      distinct_id: "user-101",
    });
    await Effect.runPromise(clearDistinctId(dir));
    const written = readTelemetry(dir);
    expect(written.distinct_id).toBeUndefined();
    expect(written.consent).toBe("granted");
  });

  it("falls back to consent=granted when no prior telemetry.json existed", async () => {
    const dir = stateDir();
    await Effect.runPromise(clearDistinctId(dir));
    const written = readTelemetry(dir);
    expect(written.consent).toBe("granted");
    expect(written.distinct_id).toBeUndefined();
  });
});
