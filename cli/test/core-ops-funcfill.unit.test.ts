// Effect-shaped doctor handler coverage. Mirrors billing-effect /
// tenant-effect: per-test in-memory layers, assert on Exit + captured
// JSON report.
//
// Target: the runBindingCheck token-resolution-failure branch in
// src/commands/fleet/core-ops.ts — a workspace IS selected (so the binding
// check runs) but resolveAuthToken fails inside it, so the check folds
// to ok=false WITHOUT issuing the agents GET. That branch is otherwise
// unexercised because every other doctor test supplies a token.

import { describe, test, expect } from "bun:test";
import { Exit, Option } from "effect";
import { doctorEffect } from "../src/commands/fleet/core-ops.ts";
import { DOCTOR_CHECK } from "../src/constants/doctor-checks.ts";
import {
  configLayer,
  httpLayerReturning,
  newCapture,
  runWith,
  workspacesLayer,
} from "./helpers-memory-layers.ts";

const WS_ID = "0195b4ba-8d3a-7f13-8abc-000000000099";
const HEALTHZ_PATH = "/healthz";

interface DoctorReport {
  ok: boolean;
  api_url: string;
  checks: Array<{ name: string; ok: boolean; detail: string }>;
}

// No stored token (default credentialsLayer) + config.accessToken=none →
// resolveAuthToken fails with ConfigError, which runBindingCheck folds to ok=false.
const runDoctor = async (jsonMode: boolean, status = "ok") => {
  const cap = newCapture();
  const httpCalls: string[] = [];
  const exit = await runWith(doctorEffect, {
    jsonMode,
    config: configLayer(jsonMode, { accessToken: Option.none() }),
    http: httpLayerReturning({ status }, httpCalls),
    cap,
    workspaces: workspacesLayer(WS_ID),
  });
  return { exit, cap, httpCalls };
};

describe("doctorEffect — binding check token-failure branch", () => {
  test("an unexpected health response is reported as unhealthy with its payload", async () => {
    const { exit, cap } = await runDoctor(true, "degraded");
    const report = cap.jsons[0] as DoctorReport;
    expect(Exit.isSuccess(exit) ? exit.value : -1).toBe(1);
    expect(report.checks.find((check) => check.name === DOCTOR_CHECK.SERVER_REACHABLE))
      .toEqual({ name: DOCTOR_CHECK.SERVER_REACHABLE, ok: false, detail: 'unexpected payload: {"status":"degraded"}' });
  });

  test("workspace selected but no token: binding folds to ok=false without a GET, exit 1", async () => {
    const { exit, cap, httpCalls } = await runDoctor(true);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(Exit.isSuccess(exit) ? exit.value : -1).toBe(1);

    // Discriminator: only the authless healthz path was hit; the binding
    // GET (which needs a token) never fired because the token branch failed.
    expect(httpCalls).toEqual([HEALTHZ_PATH]);

    const report = cap.jsons[0] as DoctorReport;
    const binding = report.checks.find(
      (c) => c.name === DOCTOR_CHECK.WORKSPACE_BINDING_VALID,
    );
    expect(binding?.ok).toBe(false);
    // renderErrorDetail(ConfigError) surfaces the "not authenticated" detail,
    // prefixed by the workspace id.
    expect(binding?.detail).toMatch(new RegExp(`^${WS_ID}: `));
    expect(binding?.detail).toMatch(/not authenticated/);
    expect(report.ok).toBe(false);
  });

  test("human-mode renders the [FAIL] binding line for the token-failure branch", async () => {
    const { exit, cap } = await runDoctor(false);
    expect(Exit.isSuccess(exit) ? exit.value : -1).toBe(1);
    const joined = cap.infos.join("\n");
    expect(joined).toContain("✕ Could not list fleets in this workspace");
    expect(joined).toContain("not authenticated");
  });
});
