// `agentsfleet fleet turns <fleet_id>` — newest-first paginated history print.
// Filters: --actor (glob), --since (Go-style duration or RFC 3339),
// --cursor (opaque base64url from a prior `next_cursor`), --limit.
// Default: one line per turn with ts + actor + status + preview.
// `--json` (or global jsonMode) emits the raw envelope for piping.

import { Effect } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { isNumber, isString } from "../../lib/guards.ts";
import { wsFleetTurnsPath } from "../../lib/api-paths.ts";
import { nextPageCommand } from "../../lib/next-page.ts";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { ui, type UiTheme, EMPTY_CELL, instantCell } from "../../output/index.ts";
import {
  ValidationError,
  type CliError,
} from "../../errors/index.ts";

const TURNS_LISTED = "Fleet turns" as const;
const PREVIEW_MAX = 80;


interface TurnRow {
  readonly created_at?: string | null;
  readonly response_text?: string | null;
  readonly status?: string | null;
  readonly actor?: string | null;
}

interface TurnsResponse {
  readonly items?: ReadonlyArray<TurnRow>;
  readonly next_cursor?: string | null;
}

export interface TurnsEffectFlags {
  readonly fleetId?: string | undefined;
  readonly actor?: string | undefined;
  readonly since?: string | undefined;
  readonly cursor?: string | undefined;
  readonly limit?: string | undefined;
  readonly json?: boolean | undefined;
}

const buildQuery = (flags: TurnsEffectFlags): string => {
  const qs = new URLSearchParams();
  // No --limit: the server's own default page size applies.
  if (isString(flags.limit) || isNumber(flags.limit)) qs.set("limit", String(flags.limit));
  if (isString(flags.actor) && flags.actor.length > 0) qs.set("actor", flags.actor);
  if (isString(flags.since) && flags.since.length > 0) qs.set("since", flags.since);
  if (isString(flags.cursor) && flags.cursor.length > 0) qs.set("cursor", flags.cursor);
  return qs.toString();
};

const renderStatus = (status: string | null | undefined, theme: UiTheme): string => {
  if (!status) return theme.dim(EMPTY_CELL);
  if (status === TURN_STATUS.PROCESSED) return theme.ok(status);
  if (status === TURN_STATUS.FLEET_ERROR) return theme.err(status);
  if (
    status === TURN_STATUS.GATE_BLOCKED ||
    status === TURN_STATUS.WAITING ||
    status === TURN_STATUS.SLEEPING
  ) {
    return theme.warn(status);
  }
  return theme.dim(status);
};

/** A reply on one line, ending in "…" when it goes on. */
export const previewText = (text: string | null | undefined): string => {
  if (!isString(text) || text.length === 0) return "";
  const oneline = text.replace(/\s+/g, " ").trim();
  return oneline.length > PREVIEW_MAX ? `${oneline.slice(0, PREVIEW_MAX - 3)}…` : oneline;
};

const formatRow = (turn: TurnRow): string => {
  const ts = instantCell(turn.created_at);
  const status = renderStatus(turn.status, ui);
  const actor = turn.actor || "—";
  const preview = previewText(turn.response_text);
  return `  ${ui.dim(ts)}  ${actor}  ${status}  ${preview}`;
};

export const turnsEffectFromFlags = (
  flags: TurnsEffectFlags,
): Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output | Workspaces
> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;

    if (!flags.fleetId) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "fleet_id is required",
          suggestion:
            "usage: agentsfleet fleet turns <fleet_id> [--actor=glob] [--since=2h] [--cursor=...] [--limit=N] [--json]",
        }),
      );
    }

    const wsId = yield* requireWorkspaceId;
    const token = yield* resolveAuthToken;
    const path = `${wsFleetTurnsPath(wsId, flags.fleetId)}?${buildQuery(flags)}`;
    const res = yield* http.request<TurnsResponse>({ path, token });

    // `--json` on this command forces the register regardless of the global
    // flag, so the per-command arm stays beside the service's own.
    if (output.format !== OUTPUT_FORMAT.text || flags.json === true) {
      yield* output.success(TURNS_LISTED, { ...res });
      return;
    }

    const items = res.items ?? [];
    if (items.length === 0) {
      yield* output.info("No turns yet.");
      return;
    }

    yield* output.printSection("Turns");
    for (const turn of items) {
      yield* output.info(formatRow(turn));
    }
    if (res.next_cursor) {
      yield* output.info(
        ui.dim(`  More: ${nextPageCommand(`agentsfleet fleet turns ${flags.fleetId}`, {
          "--actor": flags.actor, "--since": flags.since, "--limit": flags.limit, "--cursor": res.next_cursor,
        })}`),
      );
    }
  });
