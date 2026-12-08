import type { ActionResult } from "@/lib/actions/with-token";
import type { TurnDetail } from "@/lib/api/turns";
import { HTTP_STATUS_UNAUTHORIZED } from "@/lib/api/errors";
import { fleetTurnDetailUrl } from "@/lib/api/turns-types";
import { ERROR_CODE } from "@/lib/errors";

// The chat's read of one turn's saved row, over the same-origin route rather
// than a Server Action. Next runs a tab's Server Actions one at a time, so a
// read sent as one waits behind a send in flight, and the next send waits
// behind the read.

// Kept: the registry joins a turn's pending read, so one hung read would stop that turn ever settling.
export const TURN_DETAIL_TIMEOUT_MS = 10_000;

const MALFORMED_DETAIL = "malformed turn detail";
const SIGNED_OUT = "Not authenticated";

/** Reads one turn's saved row, in the result shape the registry consumes. */
export async function readTurnDetailRoute(
  workspaceId: string,
  fleetId: string,
  turnId: string,
  owner?: AbortSignal,
): Promise<ActionResult<TurnDetail>> {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), TURN_DETAIL_TIMEOUT_MS);
  try {
    const res = await fetch(fleetTurnDetailUrl(workspaceId, fleetId, turnId), {
      signal: owner ? AbortSignal.any([controller.signal, owner]) : controller.signal,
      // The session check answers a signed-out read with a redirect to
      // sign-in. Followed, the sign-in page fails to parse with no status, and
      // recovery would poll it at the transient cadence forever; as a 401 it
      // backs off like any stale session.
      redirect: "manual",
    });
    if (res.type === "opaqueredirect") {
      return { ok: false, error: SIGNED_OUT, status: HTTP_STATUS_UNAUTHORIZED, errorCode: ERROR_CODE.AUTH_401 };
    }
    if (!res.ok) return { ok: false, error: `HTTP ${res.status}`, status: res.status };
    const body: unknown = await res.json();
    return isTurnDetail(body) ? { ok: true, data: body } : { ok: false, error: MALFORMED_DETAIL };
  } catch (err) {
    // A timeout, a dropped connection or an unreadable body: the caller keeps
    // the row as it is and reads again on its own cadence.
    return { ok: false, error: String(err) };
  } finally {
    clearTimeout(timeout);
  }
}

// The two fields the registry settles a row by. The rest of the row is the
// daemon's to shape; a body without these is not a row at all.
function isTurnDetail(body: unknown): body is TurnDetail {
  return typeof body === "object" && body !== null
    && "turn_id" in body && typeof body.turn_id === "string"
    && "status" in body && typeof body.status === "string";
}
