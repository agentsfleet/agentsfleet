// `agentsfleet fleet turns <fleet_id>` — newest-first paginated history print.
// Filters: --actor (glob), --since (Go-style duration or RFC 3339),
// --cursor (opaque base64url from a prior `next_cursor`), --limit.
// The API takes a window or a cursor, never both, and a cursor carries no
// window. So a page read from a cursor is cut to the window here.
// Default: one line per turn with ts + actor + status + preview.
// `--json` emits the raw envelope for piping.

import { Clock, Effect } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { requireWorkspaceId, resolveAuthToken } from "../workspace/guards.ts";
import { isNumber, isString } from "../../lib/guards.ts";
import { wsFleetTurnsPath } from "../../lib/api-paths.ts";
import { parseRequestedLimit, readLimitedPages } from "../../lib/every-page.ts";
import { eventTime } from "../../lib/event-time.ts";
import { instantMs } from "../../lib/instant.ts";
import { nextPageCommand } from "../../lib/next-page.ts";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { checkTurnPage, type TurnPage, type TurnRow } from "./read.ts";
import { effortNotice } from "./effort.ts";
import { ui, type UiTheme, EMPTY_CELL, instantCell } from "../../output/index.ts";
import {
  ValidationError,
  type CliError,
} from "../../errors/index.ts";

const TURNS_LISTED = "Fleet turns" as const;
const PREVIEW_MAX = 80;

export interface TurnsEffectFlags {
  readonly fleetId?: string | undefined;
  readonly actor?: string | undefined;
  readonly since?: string | undefined;
  readonly cursor?: string | undefined;
  readonly limit?: string | undefined;
}

const buildQuery = (flags: TurnsEffectFlags): string => {
  const qs = new URLSearchParams();
  // No --limit: the server's own default page size applies.
  if (isString(flags.limit) || isNumber(flags.limit)) qs.set("limit", String(flags.limit));
  if (isString(flags.actor) && flags.actor.length > 0) qs.set("actor", flags.actor);
  if (flags.cursor) qs.set("cursor", flags.cursor);
  else if (flags.since) qs.set("since", flags.since);
  return qs.toString();
};

/** Turns come newest first, so the first one before the window ends the walk. */
const cutToWindow = (res: TurnPage, since: string): TurnPage => {
  const from = Date.parse(since);
  const items = res.items ?? [];
  const within = items.filter((turn) => (instantMs(turn.created_at) ?? from) >= from);
  return within.length === items.length ? res : { ...res, items: within, next_cursor: null };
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
const previewText = (text: string | null | undefined): string => {
  if (!isString(text) || text.length === 0) return "";
  const oneline = text.replace(/\s+/g, " ").trim();
  return oneline.length > PREVIEW_MAX ? `${oneline.slice(0, PREVIEW_MAX - 3)}…` : oneline;
};

export const turnPreview = (turn: TurnRow, empty = ""): string => {
  const text = previewText(turn.response_text) || empty;
  const notice = effortNotice(turn.effort_fallback);
  return notice ? `${text}  ${notice}` : text;
};

const formatRow = (turn: TurnRow): string => {
  const ts = instantCell(turn.created_at);
  const status = renderStatus(turn.status, ui);
  const actor = turn.actor || "—";
  const preview = turnPreview(turn);
  return `  ${ui.dim(ts)}  ${actor}  ${status}  ${preview}`;
};

const moreLine = (flags: TurnsEffectFlags, since: string | undefined, cursor: string): string =>
  ui.dim(`  More: ${nextPageCommand(`agentsfleet fleet turns ${flags.fleetId}`, {
    "--actor": flags.actor, "--since": since, "--limit": flags.limit, "--cursor": cursor,
  })}`);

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

    const fleetId = flags.fleetId;
    if (!fleetId) {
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
    // The flag's parser has read it already. A duration becomes its instant, so
    // the window stays where the first page had it.
    const since = flags.since ? eventTime(flags.since, yield* Clock.currentTimeMillis, true) : undefined;
    const requestedLimit = parseRequestedLimit(flags.limit);
    const res = yield* readLimitedPages(
      "turn",
      requestedLimit,
      flags.cursor,
      (pageLimit, cursor) => {
        const query = buildQuery({
          ...flags,
          limit: pageLimit === undefined ? flags.limit : String(pageLimit),
          cursor,
        });
        return http
          .request<unknown>({ path: `${wsFleetTurnsPath(wsId, fleetId)}?${query}`, token })
          .pipe(
            Effect.flatMap(checkTurnPage),
            Effect.map((page) => (cursor && since ? cutToWindow(page, since) : page)),
          );
      },
    );

    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(TURNS_LISTED, { ...res });
      return;
    }

    const items = res.items ?? [];
    if (items.length === 0) {
      yield* output.info(flags.cursor ? "No more turns." : "No turns yet.");
      return;
    }

    yield* output.printSection("Turns");
    for (const turn of items) {
      yield* output.info(formatRow(turn));
    }
    if (res.next_cursor) yield* output.info(moreLine(flags, since, res.next_cursor));
  });
