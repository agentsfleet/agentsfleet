import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";

import {
  KIND_PROCESS_EXITED,
  KIND_PROCESS_STARTED,
  KIND_SUBAGENT_MESSAGED,
  KIND_SUBAGENT_SETTLED,
  KIND_SUBAGENT_SPAWNED,
  LifecycleActivityPrinter,
  formatSubagentSummary,
} from "../src/commands/fleet/lifecycle-activity.ts";
import { logsEffectFromFlags } from "../src/commands/fleet/logs.ts";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { KIND_TURN_COMPLETE } from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { wsFleetSubagentsPath } from "../src/lib/api-paths.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { OUTPUT_FORMAT, Output, type OutputFormat } from "../src/services/output.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import {
  FLEET_ID,
  OTHER_TURN_ID,
  SINGLE_MESSAGE,
  TURN_ID,
  WS_ID,
  eventStream,
  makeLayer,
  makeRecorder,
  nullOutput,
  streamFrom,
} from "./helpers-fleet-steer.ts";
import { outputDouble } from "./helpers-output-double.ts";

const LIFECYCLE_FRAMES = [
  // Foreign and turn_id-less frames must be dropped cleanly.
  {
    id: null,
    type: KIND_SUBAGENT_SPAWNED,
    data: { turn_id: OTHER_TURN_ID, parent_lane_id: FLEET_ID, child_lane_id: "foreign", role: "Foreign", workspace_mode: "inherit", status: "idle" },
  },
  {
    id: null,
    type: KIND_PROCESS_STARTED,
    data: { parent_lane_id: FLEET_ID, process_id: "99", status: "running" },
  },
  // Matching frames for the active turn.
  {
    id: null,
    type: KIND_SUBAGENT_SPAWNED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      child_lane_id: "019a42b0-0000-7000-8000-000000000101",
      role: "Refactor A",
      workspace_mode: "share",
      status: "idle",
    },
  },
  // Duplicate frame must deduplicate cleanly.
  {
    id: null,
    type: KIND_SUBAGENT_SPAWNED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      child_lane_id: "019a42b0-0000-7000-8000-000000000101",
      role: "Refactor A",
      workspace_mode: "share",
      status: "idle",
    },
  },
  {
    id: null,
    type: KIND_SUBAGENT_MESSAGED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      child_lane_id: "019a42b0-0000-7000-8000-000000000101",
      role: "Refactor A",
      workspace_mode: "share",
      direction: "parent_to_child",
      status: "woken",
    },
  },
  {
    id: null,
    type: KIND_PROCESS_STARTED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      process_id: "7",
      command: "cargo test",
      daemon: false,
      role: "root",
      workspace_mode: "root",
      status: "running",
    },
  },
  {
    id: null,
    type: KIND_PROCESS_EXITED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      process_id: "7",
      exit_code: 0,
      exit_kind: "exited",
      elapsed_ms: 420,
      daemon: false,
      role: "root",
      workspace_mode: "root",
      status: "exited",
    },
  },
  {
    id: null,
    type: KIND_SUBAGENT_SETTLED,
    data: {
      turn_id: TURN_ID,
      parent_lane_id: FLEET_ID,
      child_lane_id: "019a42b0-0000-7000-8000-000000000101",
      role: "Refactor A",
      workspace_mode: "share",
      status: "completed",
    },
  },
  {
    id: null,
    type: KIND_TURN_COMPLETE,
    data: { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED },
  },
];

const runLogs = async (
  format: OutputFormat,
  subagentPages: Readonly<Record<string, unknown>>,
  turnsPayload: unknown,
  failSubagents = false,
) => {
  const infoLines: string[] = [];
  const sections: string[] = [];
  const jsonPayloads: unknown[] = [];
  const subagentsPath = wsFleetSubagentsPath(WS_ID, FLEET_ID);
  const exit = await Effect.runPromiseExit(
    logsEffectFromFlags({ fleetId: FLEET_ID }).pipe(
      Effect.provide(Layer.succeed(CliConfig, {
        apiUrl: "https://api.test.local",
        dashboardUrl: "https://dash.test.local",
        accessToken: Option.none(),
        jsonMode: format === OUTPUT_FORMAT.json,
        deviceAuth: false,
        telemetryPosthogKey: "phc_test",
        telemetryPosthogHost: "https://us.i.posthog.com",
      })),
      Effect.provide(Layer.succeed(Output, {
        ...outputDouble(),
        format,
        info: (line) => Effect.sync(() => { infoLines.push(line); }),
        printSection: (title) => Effect.sync(() => { sections.push(title); }),
        success: (_msg, data) => Effect.sync(() => {
          if (format === OUTPUT_FORMAT.json) jsonPayloads.push(data);
        }),
      })),
      Effect.provide(Layer.succeed(HttpClient, {
        request: (input) => {
          if (input.path.startsWith(subagentsPath)) {
            return failSubagents
              ? Effect.fail({ _tag: "ServerError" } as never)
              : Effect.succeed(subagentPages[input.path.slice(subagentsPath.length)] as never);
          }
          return Effect.succeed(turnsPayload as never);
        },
      })),
      Effect.provide(Layer.succeed(Workspaces, {
        load: Effect.succeed({ current_workspace_id: WS_ID, items: [] }),
        save: () => Effect.void,
      })),
      Effect.provide(Layer.succeed(Credentials, {
        getAccessToken: Effect.succeed(Option.some(Redacted.make("tok_test"))),
        snapshot: Effect.succeed({
          accessToken: Option.some(Redacted.make("tok_test")),
          refreshToken: Option.none(),
          expiresAt: null,
          issuer: null,
          clientId: null,
          savedAt: null,
          apiUrl: null,
        }),
        saveAccessToken: () => Effect.void,
        clearAccessToken: Effect.void,
      })),
    ),
  );
  return { exit, infoLines, sections, jsonPayloads };
};

describe("CLI subagent and process lifecycle rendering", () => {
  test("test_cli_renders_subagent_and_process_frames_tty_and_json", async () => {
    // 1. Steer SSE in TTY mode renders clean lines and drops foreign / turn_id-less frames.
    const ttyRec = makeRecorder();
    const ttyExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(LIFECYCLE_FRAMES),
      }).pipe(Effect.provide(makeLayer(ttyRec, undefined, false))),
    );
    expect(Exit.isSuccess(ttyExit)).toBe(true);
    expect(ttyRec.stdout.some((l) => l.includes("Foreign") || l.includes("99"))).toBe(false);
    expect(ttyRec.stdout.filter((l) => l.includes("[subagent] spawned Refactor A (share) · idle"))).toHaveLength(1);
    expect(ttyRec.stdout).toContain("[subagent] messaged Refactor A (parent_to_child) · woken");
    expect(ttyRec.stdout).toContain("[process] started 7 (cargo test) · running");
    expect(ttyRec.stdout).toContain("[process] exited 7 · exited (exit 0)");
    expect(ttyRec.stdout).toContain("[subagent] settled Refactor A (share) · completed");

    // 2. Steer SSE in --json mode emits verbatim lifecycle frames inside the JSON payload.
    const jsonRec = makeRecorder();
    const jsonExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(LIFECYCLE_FRAMES),
      }).pipe(Effect.provide(makeLayer(jsonRec, undefined, true))),
    );
    expect(Exit.isSuccess(jsonExit)).toBe(true);
    expect(jsonRec.stdout).toHaveLength(1);
    const steerJson = JSON.parse(jsonRec.stdout[0] ?? "{}") as { events?: Array<{ kind: string; turn_id: string }> };
    expect(steerJson.events?.map((e) => e.kind)).toEqual([
      KIND_SUBAGENT_SPAWNED,
      KIND_SUBAGENT_MESSAGED,
      KIND_PROCESS_STARTED,
      KIND_PROCESS_EXITED,
      KIND_SUBAGENT_SETTLED,
    ]);
    expect(steerJson.events?.every((e) => e.turn_id === TURN_ID)).toBe(true);

    // 3. Logs REST renders /turns + /subagents in both TTY and --json modes.
    const subagents = [
      {
        conversation_id: "019a42b0-0000-7000-8000-000000000101",
        role: "Refactor A",
        workspace_mode: "share",
        status: "completed",
      },
      {
        conversation_id: "019a42b0-0000-7000-8000-000000000102",
        role: "Refactor B",
        workspace_mode: "share",
        status: "idle",
      },
    ];
    const pages = {
      "": { items: subagents.slice(0, 1), total: null, next_cursor: "older" },
      "?starting_after=older": { items: subagents.slice(1), total: null, next_cursor: null },
    };
    const turns = {
      items: [{ created_at: "2026-12-08T10:00:00Z", actor: "steer:user", status: "processed", response_text: "Done" }],
      next_cursor: null,
    };
    const ttyLogs = await runLogs(OUTPUT_FORMAT.text, pages, turns);
    expect(Exit.isSuccess(ttyLogs.exit)).toBe(true);
    expect(ttyLogs.sections).toEqual(["Turn Stream", "Subagents"]);
    expect(ttyLogs.infoLines.some((l) => l.includes("Refactor A (share) · completed"))).toBe(true);
    expect(ttyLogs.infoLines.some((l) => l.includes("Refactor B (share) · idle"))).toBe(true);

    const jsonLogs = await runLogs(OUTPUT_FORMAT.json, pages, turns);
    expect(Exit.isSuccess(jsonLogs.exit)).toBe(true);
    expect(jsonLogs.jsonPayloads[0]).toEqual({ ...turns, subagents });

    // Graceful degradation when /subagents is unavailable.
    const degradedLogs = await runLogs(OUTPUT_FORMAT.text, {}, { items: [] }, true);
    expect(Exit.isSuccess(degradedLogs.exit)).toBe(true);
    expect(degradedLogs.infoLines).toContain("No turns yet.");
  });

  test("covers fallback formatting branches and reset in LifecycleActivityPrinter", () => {
    const lines: string[] = [];
    const printer = new LifecycleActivityPrinter((line) => lines.push(line));
    expect(printer.frame("chunk", { text: "ignored" })).toBe(false);
    expect(printer.frame(KIND_PROCESS_STARTED, {})).toBe(true);
    expect(printer.frame(KIND_PROCESS_EXITED, {})).toBe(true);
    expect(printer.frame(KIND_SUBAGENT_MESSAGED, {})).toBe(true);
    expect(lines).toEqual([
      "[process] started unknown · unknown",
      "[process] exited unknown · unknown",
      "[subagent] messaged subagent · unknown",
    ]);
    expect(formatSubagentSummary({})).toBe("  subagent (inherit) · unknown");
    printer.reset();
    expect(printer.events()).toEqual([]);
  });
});
