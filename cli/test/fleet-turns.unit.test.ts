// Direct Effect-layer and CLI tests for `fleet turns` and `fleet turns show`.

import { describe, test, expect } from "bun:test";
import { Effect, Layer } from "effect";

import { runCli } from "../src/cli.ts";
import { turnsEffectFromFlags } from "../src/commands/fleet/turns.ts";
import { turnShowEffectFromArgs } from "../src/commands/fleet/turn-show.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { ServerError, ValidationError } from "../src/errors/index.ts";
import { bufferStream, cliEnv } from "./helpers-cli-state.ts";
import { authedScope, FLEET_ID, TURN_ID, WS_ID } from "./helpers-fleet-steer.ts";
import { withMockApi, jsonResponse } from "./helpers-mock-api.ts";
import { failureOf, newCapture, runWith } from "./helpers-memory-layers.ts";

const unusedHttp = Layer.succeed(HttpClient, {
  request: () => Effect.die("should not be called"),
});

const unusedWorkspaces = Layer.succeed(Workspaces, {
  load: Effect.die("should not be called"),
  save: () => Effect.die("should not be called"),
});

const DETAIL_PATH = `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns/${TURN_ID}`;
const LIST_PATH = `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns`;

describe("turnsEffectFromFlags — ValidationError guard", () => {
  test.each([
    { label: "undefined", fleetId: undefined },
    { label: "empty string", fleetId: "" },
  ])("fails with ValidationError when fleetId is $label", async ({ fleetId }) => {
    const exit = await runWith(turnsEffectFromFlags({ fleetId }), {
      http: unusedHttp,
      workspaces: unusedWorkspaces,
      cap: newCapture(),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/fleet_id is required/i);
      expect(err.suggestion).toMatch(/agentsfleet fleet turns/);
    }
  });
});

test("the next-page command keeps the filters and quotes what a shell would read", async () => {
  const cap = newCapture();
  await runWith(turnsEffectFromFlags({ fleetId: FLEET_ID, actor: "github:*", since: "2h", limit: "5" }), {
    http: Layer.succeed(HttpClient, {
      request: <T>() => Effect.succeed({ items: [{ status: TURN_STATUS.PROCESSED }], next_cursor: "next\u001b" } as T),
    }),
    cap,
  });
  // The duration is printed as the instant it named, so the window stays put.
  expect(cap.infos.join("\n")).toMatch(
    new RegExp(`More: agentsfleet fleet turns ${FLEET_ID} --actor='github:\\*' --since=\\d{4}-\\S+Z --limit=5 --cursor=next$`, "m"),
  );
});

describe("turnShowEffectFromArgs and CLI fleet turns show routing", () => {
  test("fails with ValidationError and structured guidance when fleetId or turnId is missing", async () => {
    for (const [fleetId, turnId] of [[undefined, TURN_ID], [FLEET_ID, undefined], ["", TURN_ID]] as const) {
      const exit = await runWith(turnShowEffectFromArgs(fleetId, turnId), {
        http: unusedHttp,
        workspaces: unusedWorkspaces,
        cap: newCapture(),
      });
      const err = failureOf(exit);
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toBe("fleet_id and turn_id are required");
        expect(err.suggestion).toContain("agentsfleet fleet turns show <fleet_id> <turn_id>");
      }
    }
  });

  test("rejects malformed turn detail payloads with TURN_DETAIL_INVALID ServerError", async () => {
    const badHttp = Layer.succeed(HttpClient, {
      request: <T>() => Effect.succeed({ turn_id: 12345 } as T),
    });
    const exit = await runWith(turnShowEffectFromArgs(FLEET_ID, TURN_ID), {
      http: badHttp,
      cap: newCapture(),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ServerError);
    if (err instanceof ServerError) {
      expect(err.code).toBe("TURN_DETAIL_INVALID");
      expect(err.status).toBe(502);
      expect(err.detail).toContain("turn detail response");
      expect(err.suggestion).toContain("update the CLI");
    }
  });

  test("fleet turns show renders metadata, tool calls, and reply in text mode", async () => {
    const detail = {
      turn_id: TURN_ID,
      fleet_id: FLEET_ID,
      actor: "steer:user_1",
      event_type: "chat",
      status: TURN_STATUS.PROCESSED,
      created_at: "2026-12-21T08:00:00Z",
      wall_ms: 412,
      tokens: 180,
      cost_nanos: "12000",
      resumes_turn_id: "019febb0-272b-78aa-aa3a-03f92e543099",
      response_text: "All checks green.",
      effort_fallback: { requested: "max" },
      tool_calls: { calls: [{ call_id: "c1", name: "run_command", status: "succeeded", duration_ms: 42 }] },
    };
    await authedScope(async () => {
      await withMockApi({ [DETAIL_PATH]: () => jsonResponse(200, detail) }, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(["fleet", "turns", "show", FLEET_ID, TURN_ID], {
          stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        const rendered = out.read();
        expect(rendered).toContain(TURN_ID);
        expect(rendered).toContain("All checks green.");
        expect(rendered).toContain("Max is unavailable. Used model default.");
        expect(rendered.indexOf("Max is unavailable.")).toBeLessThan(rendered.indexOf("All checks green."));
        expect(rendered).toContain("412ms");
        expect(rendered).toContain("180");
        expect(rendered).toContain("Tools");
        expect(rendered).toContain("run_command");
      });
    });
  });

  test("fleet turns show emits validated raw envelope in --json and fleet turns accepts --fleet", async () => {
    const detail = { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "All checks green.",
      effort_fallback: { requested: "medium", default_level: "high" } };
    await authedScope(async () => {
      await withMockApi(
        {
          [DETAIL_PATH]: () => jsonResponse(200, detail),
          [LIST_PATH]: () =>
            jsonResponse(200, {
              items: [{ ...detail, status: TURN_STATUS.WAITING, actor: "steer:user_1", created_at: "2026-12-21T08:00:00Z", response_text: "Approve?" }],
            }),
        },
        async (apiUrl) => {
          const jsonOut = bufferStream();
          const jsonCode = await runCli(["fleet", "turns", "show", FLEET_ID, TURN_ID, "--json"], {
            stdout: jsonOut.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
          });
          expect(jsonCode).toBe(0);
          expect(JSON.parse(jsonOut.read())).toEqual(detail);

          const flagListOut = bufferStream();
          const flagListCode = await runCli(["fleet", "turns", "--fleet", FLEET_ID], {
            stdout: flagListOut.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
          });
          expect(flagListCode).toBe(0);
          expect(flagListOut.read()).toContain("waiting");
          expect(flagListOut.read()).toContain("Medium is unavailable. Used model default (High).");
        },
      );
    });
  });

  test.each([
    {
      label: "fleet_error with failure label and detail",
      payload: { turn_id: TURN_ID, status: TURN_STATUS.FLEET_ERROR, actor: "steer:u", created_at: "2026-12-21T08:00:00Z", failure_label: "run_expired", failure_detail: "runner lost heartbeat" },
      expectText: ["run_expired", "runner lost heartbeat"],
    },
    {
      label: "waiting with detail only",
      payload: { turn_id: TURN_ID, status: TURN_STATUS.WAITING, actor: "steer:u", created_at: "2026-12-21T08:00:00Z", failure_detail: "detail without label" },
      expectText: [TURN_STATUS.WAITING, "error", "detail without label"],
    },
    {
      label: "cancelled without actor",
      payload: { turn_id: TURN_ID, status: TURN_STATUS.CANCELLED, actor: null, created_at: "2026-12-21T08:00:00Z" },
      expectText: [TURN_STATUS.CANCELLED],
    },
    {
      label: "null status and timestamp",
      payload: { turn_id: TURN_ID, status: null, actor: null, created_at: null },
      expectText: [TURN_ID],
    },
  ])("renders turn detail for $label", async ({ payload, expectText }) => {
    await authedScope(async () => {
      await withMockApi({ [DETAIL_PATH]: () => jsonResponse(200, payload) }, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(["fleet", "turns", "show", FLEET_ID, TURN_ID], {
          stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        const text = out.read();
        for (const expected of expectText) {
          expect(text).toContain(expected);
        }
      });
    });
  });

  test("sanitizes terminal escape sequences and skips empty failure fields", async () => {
    await authedScope(async () => {
      const payload = {
        turn_id: TURN_ID,
        status: TURN_STATUS.PROCESSED,
        actor: "steer:\u001b[31muser\u001b[0m",
        event_type: "chat\u202e_msg",
        continued_by_turn_id: "01910000-0000-7000-8000-00000000c0de",
        response_text: "safe \u001b]52;c;ZGF0YQ==\u0007reply",
        failure_label: "",
        failure_detail: "",
      };
      await withMockApi({ [DETAIL_PATH]: () => jsonResponse(200, payload) }, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(["fleet", "turns", "show", FLEET_ID, TURN_ID], {
          stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("safe reply");
        expect(text).toContain("steer:user");
        expect(text).toContain("chat_msg");
        expect(text).toContain("Continued: 01910000-0000-7000-8000-00000000c0de");
        expect(text).not.toContain("\u001b]52;");
        expect(text).not.toContain("\u202e");
        expect(text).not.toContain("Failure");
      });
    });
  });
});
