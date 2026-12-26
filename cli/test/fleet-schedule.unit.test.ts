import { AGE_KEY, ago } from "../src/output/index.ts";
import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer } from "effect";

import {
  scheduleAddEffectFromArgs,
  scheduleListEffectFromArgs,
  scheduleRmEffectFromArgs,
  scheduleStatusEffectFromArgs,
  scheduleUpdateEffectFromArgs,
} from "../src/commands/schedule/schedule.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { ServerError, ValidationError, type CliError } from "../src/errors/index.ts";
import { SCHEDULE_RESPONSE_INVALID } from "../src/commands/schedule/read.ts";
import {
  failureOf,
  newCapture,
  runWith,
  workspacesLayer,
  type CapturedOutput,
} from "./helpers-memory-layers.ts";

const WS_ID = "01900000-0000-7000-8000-000000000001";
const FLEET_ID = "01900000-0000-7000-8000-000000000002";
const SCHEDULE_ID = "01900000-0000-7000-8000-000000000003";

const httpLayer = (
  response: unknown,
  calls: HttpRequestInput[],
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: <T,>(input: HttpRequestInput) => {
      calls.push(input);
      return Effect.succeed(response as T);
    },
  });

const runSchedule = (
  effect: Effect.Effect<void, CliError, Parameters<typeof runWith<void, CliError>>[0] extends Effect.Effect<void, CliError, infer R> ? R : never>,
  response: unknown,
  calls: HttpRequestInput[] = [],
  cap: CapturedOutput = newCapture(),
) =>
  runWith(effect, {
    http: httpLayer(response, calls),
    cap,
    workspaces: workspacesLayer(WS_ID),
  });

test("a missing required schedule value refuses before any request", async () => {
  for (const flags of [{ cron: "", message: "Summarize" }, { cron: "0 9 * * *", message: "" }]) {
    const calls: HttpRequestInput[] = [];
    const failure = failureOf(await runSchedule(scheduleAddEffectFromArgs(FLEET_ID, flags), {}, calls));
    expect(failure).toBeInstanceOf(ValidationError);
    if (!(failure instanceof ValidationError)) throw new Error("missing schedule refusal");
    expect(failure.suggestion).toContain("agentsfleet fleet schedule create");
    expect(calls).toEqual([]);
  }
});

// `created_at` is on the wire (afd_api_wire/src/schedule.rs:52) and the table
// appends an AGO column, so the fixture carries it: without it the row renders
// a column that is always the empty cell, which is what shipped.
// Ninety seconds ago, so the rendered age is a real one. A fixed future
// instant renders the empty cell on purpose — `ago` refuses to invent an age
// for clock disagreement — and that is not what this row is proving.
const SCHEDULE_CREATED_AT = new Date(Date.now() - 90_000).toISOString();

const scheduleRow = {
  schedule_id: SCHEDULE_ID,
  fleet_id: FLEET_ID,
  cron: "0 9 * * *",
  timezone: "Asia/Kolkata",
  message: "summarize",
  source: "api",
  status: "active",
  etag: '"tag-1"',
  description: "At 9:00 AM (Asia/Kolkata)",
  run_state: "scheduled",
  next_run_at: "2026-11-01T03:30:00Z",
  created_at: SCHEDULE_CREATED_AT,
  updated_at: SCHEDULE_CREATED_AT,
};

describe("schedule create/list/update/delete/show effects", () => {
  test("add posts cron body and renders a human success line", async () => {
    const cap = newCapture();
    const calls: HttpRequestInput[] = [];
    const exit = await runSchedule(
      scheduleAddEffectFromArgs(FLEET_ID, {
        cron: "0 9 * * *",
        timezone: "Asia/Kolkata",
        message: "summarize",
      }),
      scheduleRow,
      calls,
      cap,
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/schedules`);
    expect(calls[0]?.body).toEqual({
      cron: "0 9 * * *",
      timezone: "Asia/Kolkata",
      message: "summarize",
    });
    expect(cap.successes[0]).toContain(`created ${SCHEDULE_ID}`);
  });

  test("list renders table for terminal output and JSON for redirected output", async () => {
    const cap = newCapture();
    const envelope = { items: [scheduleRow], total: null, next_cursor: null };
    const tableExit = await runSchedule(scheduleListEffectFromArgs(FLEET_ID, {}), envelope, [], cap);
    expect(Exit.isSuccess(tableExit)).toBe(true);
    expect(cap.tables[0]?.rows[0]?.schedule_id).toBe(SCHEDULE_ID);
    // The age column has to be filled, not merely present. Every schedule
    // rendered `—` because the row mapping dropped the timestamp the appended
    // column reads.
    expect(cap.tables[0]?.columns.at(-1)?.key).toBe(AGE_KEY);
    expect(cap.tables[0]?.rows[0]?.[AGE_KEY]).toBe(ago(SCHEDULE_CREATED_AT));
    expect(cap.tables[0]?.rows[0]?.[AGE_KEY]).toMatch(/^\d+[smhdy]$/);

    const piped = newCapture();
    const jsonExit = await runSchedule(
      scheduleListEffectFromArgs(FLEET_ID, { stdoutIsTty: false }),
      envelope,
      [],
      piped,
    );
    expect(Exit.isSuccess(jsonExit)).toBe(true);
    expect(piped.jsons).toEqual([{ schedules: [scheduleRow] }]);
  });

  test("update reads the tag, then patches an independent schedule's fields", async () => {
    const calls: HttpRequestInput[] = [];
    const ok = await runSchedule(
      scheduleUpdateEffectFromArgs(FLEET_ID, SCHEDULE_ID, { message: "again", status: "paused" }),
      scheduleRow,
      calls,
    );
    expect(Exit.isSuccess(ok)).toBe(true);
    const path = `/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/schedules/${SCHEDULE_ID}`;
    expect(calls.map((c) => [c.method, c.path])).toEqual([[undefined, path], ["PATCH", path]]);
    expect(calls[1]?.headers).toEqual({ "If-Match": '"tag-1"' });
    expect(calls[1]?.body).toEqual({ message: "again", status: "paused" });

    const resumed: HttpRequestInput[] = [];
    const resume = await runSchedule(
      scheduleUpdateEffectFromArgs(FLEET_ID, SCHEDULE_ID, { status: "active" }),
      scheduleRow,
      resumed,
    );
    expect(Exit.isSuccess(resume)).toBe(true);
    expect(resumed[1]?.body).toEqual({ status: "active" });
  });

  test("update refuses before any write when nothing changes or the row has no tag", async () => {
    const none: HttpRequestInput[] = [];
    const empty = failureOf(
      await runSchedule(scheduleUpdateEffectFromArgs(FLEET_ID, SCHEDULE_ID, {}), scheduleRow, none),
    );
    expect(empty).toBeInstanceOf(ValidationError);
    if (!(empty instanceof ValidationError)) throw new Error("missing empty-update refusal");
    expect(empty.detail).toBe("no schedule fields provided");
    expect(empty.suggestion).toContain("agentsfleet fleet schedule update");
    expect(none).toEqual([]);

    const untagged: HttpRequestInput[] = [];
    const { etag: _dropped, ...row } = scheduleRow;
    const refused = failureOf(
      await runSchedule(scheduleUpdateEffectFromArgs(FLEET_ID, SCHEDULE_ID, { status: "paused" }), row, untagged),
    );
    expect(refused).toBeInstanceOf(ServerError);
    if (!(refused instanceof ServerError)) throw new Error("missing untagged-row refusal");
    expect(refused.code).toBe(SCHEDULE_RESPONSE_INVALID);
    expect(untagged.map((c) => c.method)).toEqual([undefined]);
  });

  test("rm and status hit the expected schedule item routes", async () => {
    const rmCalls: HttpRequestInput[] = [];
    const rmExit = await runSchedule(
      scheduleRmEffectFromArgs(FLEET_ID, SCHEDULE_ID, { stdoutIsTty: false }),
      {},
      rmCalls,
    );
    expect(Exit.isSuccess(rmExit)).toBe(true);
    expect(rmCalls[0]?.method).toBe("DELETE");
    expect(rmCalls[0]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/schedules/${SCHEDULE_ID}`);

    const statusCalls: HttpRequestInput[] = [];
    const statusExit = await runSchedule(
      scheduleStatusEffectFromArgs(FLEET_ID, SCHEDULE_ID, {}),
      scheduleRow,
      statusCalls,
    );
    expect(Exit.isSuccess(statusExit)).toBe(true);
    expect(statusCalls[0]?.method).toBeUndefined();
    expect(statusCalls[0]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/schedules/${SCHEDULE_ID}`);
  });
});

describe("each schedule refusal suggests a verb the parser accepts", () => {
  // The rename moved the verbs and left these usage lines behind once, so a
  // bad input answered with `usage: agentsfleet fleet schedule rm ...`. A missing
  // fleet id is what earns the usage line, and the parser answers for it
  // before a handler runs, so the handler's own suggestion is driven here.
  const MISSING_ID = undefined;
  const RETIRED = ["add", "rm", "status"] as const;
  const cases = [
    ["create", scheduleAddEffectFromArgs(MISSING_ID, { cron: "0 9 * * *", message: "summarize" })],
    ["list", scheduleListEffectFromArgs(MISSING_ID, {})],
    ["update", scheduleUpdateEffectFromArgs(MISSING_ID, SCHEDULE_ID, { message: "again" })],
    ["delete", scheduleRmEffectFromArgs(MISSING_ID, SCHEDULE_ID, {})],
    ["show", scheduleStatusEffectFromArgs(MISSING_ID, SCHEDULE_ID, {})],
  ] as const;

  test.each(cases)("%s names its own spelling", async (verb, effect) => {
    const calls: HttpRequestInput[] = [];
    const failure = failureOf(await runSchedule(effect, scheduleRow, calls));
    const suggestion = failure?.suggestion ?? "";

    expect(calls).toEqual([]);
    expect(suggestion).toContain(`agentsfleet fleet schedule ${verb} `);
    for (const retired of RETIRED) expect(suggestion).not.toContain(`agentsfleet fleet schedule ${retired} `);
  });
});
