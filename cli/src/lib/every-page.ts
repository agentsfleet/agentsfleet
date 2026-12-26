// A list the command line shows whole, read page by page.

import { Effect } from "effect";
import type { Redacted } from "effect/Redacted";
import { ServerError, type CliError } from "../errors/index.ts";
import { HttpClient } from "../services/http-client.ts";
import { QUERY_STARTING_AFTER } from "./api-paths.ts";

interface Page<Row> {
  readonly items: ReadonlyArray<Row>;
  readonly next_cursor?: string | null;
}

/** Every row twice: checked in `items`, and as the server sent it in `body.items`. */
interface EveryPage<Row> {
  readonly body: Record<string, unknown> & { readonly items: ReadonlyArray<unknown> };
  readonly items: ReadonlyArray<Row>;
}

const BAD_GATEWAY = 502;
// limit: DM05
export const SERVER_PAGE_MAX = 100;
const CURSOR_REPEATED = Object.freeze({
  fleet: "FLEET_LIST_CURSOR_REPEATED",
  schedule: "SCHEDULE_LIST_CURSOR_REPEATED",
  subagent: "SUBAGENT_LIST_CURSOR_REPEATED",
});

/**
 * Fetches one page when `requestedLimit` fits within the server's per-page
 * ceiling (or is omitted), or walks consecutive cursors up to `requestedLimit`
 * rows when a person asks for more than one page (`--limit 250`).
 */
export const readLimitedPages = <
  Env extends object,
  R,
>(
  what: string,
  requestedLimit: number | undefined,
  initialCursor: string | undefined,
  fetchPage: (pageLimit: number | undefined, cursor: string | undefined) => Effect.Effect<Env, CliError, R>,
  itemsKey?: (keyof Env & string) | undefined,
): Effect.Effect<Env, CliError, R> => Effect.gen(function* () {
  if (requestedLimit === undefined || requestedLimit <= SERVER_PAGE_MAX) {
    return yield* fetchPage(requestedLimit, initialCursor);
  }
  const fieldKey: string = itemsKey ?? "items";
  const rows: unknown[] = [];
  const followed = new Set<string>(initialCursor ? [initialCursor] : []);
  let cursor = initialCursor;
  for (;;) {
    const pageLimit = Math.min(requestedLimit - rows.length, SERVER_PAGE_MAX);
    const env = yield* fetchPage(pageLimit, cursor);
    const raw = readRecordField(env, fieldKey);
    const added = Array.isArray(raw) ? raw.length : 0;
    if (Array.isArray(raw)) rows.push(...raw);
    const nextRaw = readRecordField(env, "next_cursor");
    const next = typeof nextRaw === "string" && nextRaw.length > 0 ? nextRaw : null;
    if (rows.length >= requestedLimit || next === null || added === 0) {
      return { ...env, [fieldKey]: rows, next_cursor: next };
    }
    if (followed.has(next)) {
      return yield* Effect.fail(new ServerError({
        detail: `the ${what} list repeated a page cursor`,
        suggestion: "retry; if it persists, report the server's repeating next_cursor",
        code: "LIST_CURSOR_REPEATED", status: BAD_GATEWAY, requestId: null,
      }));
    }
    followed.add(next);
    cursor = next;
  }
});

/** Parses an optional numeric `--limit` string into a positive integer when finite. */
export const parseRequestedLimit = (raw: string | number | undefined): number | undefined => {
  if (raw === undefined) return undefined;
  if (typeof raw === "number") return Number.isSafeInteger(raw) && raw > 0 ? raw : undefined;
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return undefined;
  const parsed = Number.parseInt(trimmed, 10);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
};

/**
 * Every row of the list at `path`, following `next_cursor` until the server
 * reports no next page. A cursor already followed fails the walk, because
 * following it again would replay the same pages forever.
 */
export const readEveryPage = <Row>(
  what: keyof typeof CURSOR_REPEATED,
  path: string,
  token: Redacted<string>,
  decode: (body: unknown) => Effect.Effect<Page<Row>, ServerError>,
): Effect.Effect<EveryPage<Row>, CliError, HttpClient> => Effect.gen(function* () {
  const http = yield* HttpClient;
  const rows: unknown[] = [];
  const items: Row[] = [];
  const followed = new Set<string>();
  let next = "";
  for (;;) {
    const query = next && `?${new URLSearchParams({ [QUERY_STARTING_AFTER]: next }).toString()}`;
    const body = yield* http.request<Record<string, unknown>>({ path: `${path}${query}`, token });
    const page = yield* decode(body);
    const rawItems = body["items"];
    rows.push(...(Array.isArray(rawItems) ? rawItems : page.items));
    items.push(...page.items);
    if (!page.next_cursor) return { body: { ...body, items: rows }, items };
    next = page.next_cursor;
    if (followed.has(next)) {
      return yield* Effect.fail(new ServerError({
        detail: `the ${what} list repeated a page cursor`,
        suggestion: "retry; if it persists, report the server's repeating next_cursor",
        code: CURSOR_REPEATED[what], status: BAD_GATEWAY, requestId: null,
      }));
    }
    followed.add(next);
  }
});

function readRecordField(env: object, key: string): unknown {
  return new Map<string, unknown>(Object.entries(env)).get(key);
}
