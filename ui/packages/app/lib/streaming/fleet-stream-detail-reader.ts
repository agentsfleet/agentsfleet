import type { ActionResult } from "@/lib/actions/with-token";
import type { TurnDetail } from "@/lib/api/turns";
import { HTTP_STATUS_UNAUTHORIZED } from "@/lib/api/errors";
import { readTurnDetail } from "@/lib/api/turn-stop";
import { fleetTurnDetailUrl } from "@/lib/api/turns-types";
import { ERROR_CODE } from "@/lib/errors";

// The chat's read of one turn's saved row, over the same-origin route rather
// than a Server Action. Next runs a tab's Server Actions one at a time, so a
// read sent as one waits behind a send in flight, and the next send waits
// behind the read.

const MALFORMED_DETAIL = "malformed turn detail";
const SIGNED_OUT = "Not authenticated";

/** Reads one turn's saved row, in the result shape the registry consumes. It has
 * no clock of its own: a very long reply on a slow link takes as long as it
 * takes, and the read ends with the connection or with its owner. */
export async function readTurnDetailRoute(
  workspaceId: string,
  fleetId: string,
  turnId: string,
  owner: AbortSignal,
): Promise<ActionResult<TurnDetail>> {
  try {
    const res = await fetch(fleetTurnDetailUrl(workspaceId, fleetId, turnId), {
      signal: owner,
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
    const data = readTurnDetail(await res.json());
    return data ? { ok: true, data } : { ok: false, error: MALFORMED_DETAIL };
  } catch (err) {
    // A cancelled read, a dropped connection or an unreadable body: the caller
    // keeps the row as it is and reads again on its own cadence.
    return { ok: false, error: String(err) };
  }
}
