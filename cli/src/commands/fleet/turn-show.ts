// `agentsfleet fleet turns show <fleet_id> <turn_id>` — full turn detail, tool
// calls, reply text, and failure reason. `--json` emits the raw server object.

import type { CliError } from "../../errors/index.ts";
import { Effect, Schema } from "effect";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { ServerError, ValidationError } from "../../errors/index.ts";
import { wsFleetTurnPath } from "../../lib/api-paths.ts";
import { isNumber, isRecord, isString } from "../../lib/guards.ts";
import { EMPTY_CELL, instantCell, ui } from "../../output/index.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { effortNotice } from "./effort.ts";
import { replyText } from "./reply-text.ts";
import { activityText } from "./task-activity.ts";
import { ToolActivityPrinter } from "./tool-activity.ts";

const TurnDetailSchema = Schema.Struct({
  turn_id: Schema.optional(Schema.NullOr(Schema.String)),
  fleet_id: Schema.optional(Schema.NullOr(Schema.String)),
  actor: Schema.optional(Schema.NullOr(Schema.String)),
  event_type: Schema.optional(Schema.NullOr(Schema.String)),
  status: Schema.optional(Schema.NullOr(Schema.String)),
  created_at: Schema.optional(Schema.NullOr(Schema.String)),
  updated_at: Schema.optional(Schema.NullOr(Schema.String)),
  wall_ms: Schema.optional(Schema.NullOr(Schema.Number)),
  tokens: Schema.optional(Schema.NullOr(Schema.Number)),
  cost_nanos: Schema.optional(Schema.NullOr(Schema.String)),
  resumes_turn_id: Schema.optional(Schema.NullOr(Schema.String)),
  continued_by_turn_id: Schema.optional(Schema.NullOr(Schema.String)),
  response_text: Schema.optional(Schema.NullOr(Schema.String)),
  effort_fallback: Schema.optional(Schema.Unknown),
  failure_label: Schema.optional(Schema.NullOr(Schema.String)),
  failure_detail: Schema.optional(Schema.NullOr(Schema.String)),
  tool_calls: Schema.optional(Schema.Unknown),
});

type TurnDetailResponse = typeof TurnDetailSchema.Type;

const TURN_SHOWN = "Fleet turn" as const;
const TURN_DETAIL_INVALID = "TURN_DETAIL_INVALID" as const;
const BAD_GATEWAY = 502;

export const turnShowEffectFromArgs = (
  fleetId: string | undefined,
  turnId: string | undefined,
): Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output | Workspaces
> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;

    if (!fleetId || !turnId) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "fleet_id and turn_id are required",
          suggestion: "usage: agentsfleet fleet turns show <fleet_id> <turn_id> [--json]",
        }),
      );
    }

    const wsId = yield* requireWorkspaceId;
    const token = yield* resolveAuthToken;
    const raw = yield* http.request<unknown>({
      path: wsFleetTurnPath(wsId, fleetId, turnId),
      token,
    });
    const detail = yield* decodeTurnDetail(raw);

    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(TURN_SHOWN, isRecord(raw) ? { ...raw } : { ...detail });
      return;
    }

    yield* renderTurnMetadata(detail, turnId);
    yield* renderTurnBody(detail);
  });

const decodeTurnDetail = (value: unknown): Effect.Effect<TurnDetailResponse, ServerError> =>
  Schema.decodeUnknownEffect(TurnDetailSchema)(value).pipe(
    Effect.mapError(
      () =>
        new ServerError({
          detail: "The turn detail response did not match the supported API shape",
          suggestion: "update the CLI and verify that it targets the matching daemon build",
          code: TURN_DETAIL_INVALID,
          status: BAD_GATEWAY,
          requestId: null,
        }),
    ),
  );

const renderStatus = (status: string | null | undefined): string => {
  if (!status) return ui.dim(EMPTY_CELL);
  if (status === TURN_STATUS.PROCESSED) return ui.ok(status);
  if (status === TURN_STATUS.FLEET_ERROR) return ui.err(status);
  if (
    status === TURN_STATUS.GATE_BLOCKED ||
    status === TURN_STATUS.WAITING ||
    status === TURN_STATUS.SLEEPING
  ) {
    return ui.warn(status);
  }
  return ui.dim(status);
};

const renderTurnMetadata = (
  res: TurnDetailResponse,
  fallbackTurnId: string,
): Effect.Effect<void, never, Output> =>
  Effect.gen(function* () {
    const output = yield* Output;
    yield* output.printSection(`Turn ${activityText(res.turn_id ?? fallbackTurnId)}`);
    yield* output.info(`  Status:   ${renderStatus(res.status)}`);
    const actor = isString(res.actor) && res.actor.length > 0 ? activityText(res.actor) : EMPTY_CELL;
    yield* output.info(`  Actor:    ${actor}`);
    if (isString(res.event_type) && res.event_type.length > 0) {
      yield* output.info(`  Type:     ${activityText(res.event_type)}`);
    }
    yield* output.info(`  Created:  ${instantCell(res.created_at)}`);
    if (isNumber(res.wall_ms)) {
      yield* output.info(`  Wall:     ${res.wall_ms}ms`);
    }
    if (isNumber(res.tokens)) {
      yield* output.info(`  Tokens:   ${res.tokens}`);
    }
    if (isString(res.resumes_turn_id) && res.resumes_turn_id.length > 0) {
      yield* output.info(`  Resumes:  ${activityText(res.resumes_turn_id)}`);
    }
    if (isString(res.continued_by_turn_id) && res.continued_by_turn_id.length > 0) {
      yield* output.info(`  Continued: ${activityText(res.continued_by_turn_id)}`);
    }
  });

const renderTurnBody = (res: TurnDetailResponse): Effect.Effect<void, never, Output> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const toolLines: string[] = [];
    const tools = new ToolActivityPrinter(
      (line) => { toolLines.push(line); },
      output.screen?.style,
    );
    tools.history(res.tool_calls);
    if (toolLines.length > 0) {
      yield* output.printSection("Tools");
      for (const line of toolLines) {
        yield* output.info(`  ${line}`);
      }
    }
    const notice = effortNotice(res.effort_fallback);
    if (notice) yield* output.info(notice);
    if (isString(res.response_text) && res.response_text.length > 0) {
      yield* output.printSection("Reply");
      yield* output.info(replyText(res.response_text, output.screen));
    }
    const failureLabel =
      isString(res.failure_label) && res.failure_label.length > 0 ? res.failure_label : null;
    const failureDetail =
      isString(res.failure_detail) && res.failure_detail.length > 0 ? res.failure_detail : null;
    if (failureLabel !== null || failureDetail !== null) {
      yield* output.printSection("Failure");
      const label = failureLabel !== null ? activityText(failureLabel) : "error";
      const detail = failureDetail !== null ? `: ${activityText(failureDetail)}` : "";
      yield* output.info(`  ${ui.err(label)}${detail}`);
    }
  });
