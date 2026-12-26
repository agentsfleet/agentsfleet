// `agentsfleet fleet logs` — paginated turn print for a specific fleet.
// Accepts `<fleet_id>` positional or `--fleet <id>` flag; `--limit`
// (default 20) and `--cursor` for pagination.

import { Effect, Result } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { isString } from "../../lib/guards.ts";
import { wsFleetSubagentsPath, wsFleetTurnsPath } from "../../lib/api-paths.ts";
import { cliErrorCode } from "../../lib/cli-error-render.ts";
import { parseRequestedLimit, readEveryPage, readLimitedPages } from "../../lib/every-page.ts";
import { nextPageCommand } from "../../lib/next-page.ts";
import { validateRequiredId } from "../../lib/id.ts";
import { formatSubagentSummary } from "./lifecycle-activity.ts";
import { decodeSubagentPage } from "./read.ts";
import { previewText } from "./turns.ts";
import { ui, EMPTY_CELL, instantCell } from "../../output/index.ts";
import {
  ValidationError,
  type CliError,
} from "../../errors/index.ts";

const LOGS_LISTED = "Fleet turn log" as const;
const DEFAULT_LOGS_LIMIT = "20";
// The detail says what is wrong; the suggestion says what to run. Before
// M171 both carried the same sentence, so the rendered failure repeated
// itself and told the operator nothing new on the second line.
const FLEET_REQUIRED = "--fleet <id> is required";
const USAGE =
  "usage: agentsfleet fleet logs --fleet <id> [--limit <n>] [--cursor <token>]";


interface TurnRow {
  readonly created_at?: string | null;
  readonly response_text?: string | null;
  readonly status?: string | null;
  readonly actor?: string | null;
}

interface LogsResponse {
  readonly items?: ReadonlyArray<TurnRow>;
  readonly next_cursor?: string | null;
}

export interface LogsEffectFlags {
  readonly fleetId?: string | undefined;
  readonly cursor?: string | undefined;
  readonly limit?: string | undefined;
}

const requireFleetId = (
  raw: string | undefined,
): Effect.Effect<string, ValidationError> =>
  Effect.gen(function* () {
    if (!raw) {
      return yield* Effect.fail(
        new ValidationError({ detail: FLEET_REQUIRED, suggestion: USAGE }),
      );
    }
    const check = validateRequiredId(raw, "fleet_id");
    if (!check.ok) {
      return yield* Effect.fail(
        new ValidationError({ detail: check.message, suggestion: USAGE }),
      );
    }
    return raw;
  });

export const logsEffectFromFlags = (
  flags: LogsEffectFlags,
): Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output | Workspaces
> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;

    const wsId = yield* requireWorkspaceId;
    const fleetId = yield* requireFleetId(flags.fleetId);

    const limit =
      isString(flags.limit) && flags.limit.length > 0
        ? flags.limit
        : DEFAULT_LOGS_LIMIT;
    const requestedLimit = parseRequestedLimit(limit);

    const token = yield* resolveAuthToken;
    // The turns are what was asked for, so a failed subagent read is said
    // beside them rather than taking them down with it.
    const read = yield* Effect.result(
      readEveryPage("subagent", wsFleetSubagentsPath(wsId, fleetId), token, decodeSubagentPage),
    );
    const subagents = Result.isSuccess(read) ? read.success.items : [];
    const unread = Result.isFailure(read) ? read.failure : undefined;
    const res = yield* readLimitedPages(
      "turn",
      requestedLimit,
      isString(flags.cursor) && flags.cursor.length > 0 ? flags.cursor : undefined,
      (pageLimit, cursor) => {
        const qs = new URLSearchParams();
        qs.set("limit", pageLimit === undefined ? limit : String(pageLimit));
        if (cursor !== undefined) qs.set("cursor", cursor);
        return http.request<LogsResponse>({ path: `${wsFleetTurnsPath(wsId, fleetId)}?${qs.toString()}`, token });
      },
    );

    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(LOGS_LISTED, {
        ...res,
        ...(Result.isSuccess(read) && subagents.length > 0 ? { subagents: read.success.body.items } : {}),
        ...(unread === undefined ? {} : { subagents_error: { code: cliErrorCode(unread), message: unread.detail } }),
      });
      return;
    }

    if (unread !== undefined) yield* output.warn(`Subagents could not be read: ${unread.detail}`);
    const turns = res.items ?? [];
    if (turns.length === 0 && subagents.length === 0) {
      yield* output.info("No turns yet.");
      return;
    }

    if (turns.length > 0) {
      yield* output.printSection("Turn Stream");
      for (const turn of turns) {
        const ts = instantCell(turn.created_at);
        const summary = previewText(turn.response_text) || (turn.status ?? "");
        yield* output.info(
          `  ${ui.dim(ts)}  ${turn.actor ?? EMPTY_CELL}  ${summary}`,
        );
      }
    }

    if (subagents.length > 0) {
      yield* output.printSection("Subagents");
      for (const subagent of subagents) {
        yield* output.info(formatSubagentSummary(subagent));
      }
    }

    if (res.next_cursor) {
      yield* output.info(
        ui.dim(`  More: ${nextPageCommand("agentsfleet fleet logs", {
          "--fleet": fleetId, "--limit": flags.limit, "--cursor": res.next_cursor,
        })}`),
      );
    }
  });
