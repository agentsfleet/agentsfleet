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
const CURSOR_REPEATED = Object.freeze({
  fleet: "FLEET_LIST_CURSOR_REPEATED",
  schedule: "SCHEDULE_LIST_CURSOR_REPEATED",
  subagent: "SUBAGENT_LIST_CURSOR_REPEATED",
});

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
    rows.push(...(body["items"] as ReadonlyArray<unknown>));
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
