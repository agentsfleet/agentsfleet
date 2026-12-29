// Send files directly to the daemon. Only text can use the same-origin route
// when the browser has no direct session. Fetch keeps cancellation and
// independent reads available while a steer is in flight.
//
// Every outcome is a `SteerResult`, never a throw: an answer carries its
// status and code, and no answer — a transport failure or an abort — carries
// neither, which is how the caller knows the daemon may hold the message.

import { z } from "zod";
import { directFilesFetch, directRawFetch } from "@/lib/auth/browser-api";
import { HTTP_STATUS_UNAUTHORIZED } from "./errors";
import { directSteerMessagesPath, STEER_DISPOSITION, steerMessagesUrl, type SteerAccepted, type SteerRequest } from "./fleets-types";
import { transientRetryDelayMs, waitForRetry } from "./live-request";
import { ERROR_CODE } from "@/lib/errors";
import { buildMultipartRequest, DIRECT_FILES_UNAVAILABLE } from "./message-files";
import { ProblemSchema } from "./problem";
import { refusalText } from "./refusal";

/** A steer's answer: the daemon's 202, or a refusal's status and code. */
export type SteerResult =
  | { ok: true; data: SteerAccepted }
  | { ok: false; error: string; status?: number; errorCode?: string };

const CONTENT_TYPE_JSON = "application/json";
const NO_ANSWER = "The steer got no answer";
const NO_RECEIPT = "The steer was answered without a receipt";
const SIGNED_OUT = "Not authenticated";

// The dashboard and the daemon deploy separately, and a local `next dev` talks
// to whatever daemon the dev API runs. One that predates `disposition` answers
// a 202 without it, and every such send started a run of its own, so an absent
// field reads as `started` instead of discarding a receipt that proves the
// daemon holds the message.
const AcceptedSchema = z.object({
  status: z.string(),
  turn_id: z.string(),
  replayed: z.boolean(),
  disposition: z
    .enum([STEER_DISPOSITION.STARTED, STEER_DISPOSITION.FOLDED, STEER_DISPOSITION.QUEUED])
    .default(STEER_DISPOSITION.STARTED),
  folded_into_turn_id: z.string().nullish().transform((runTurnId) => runTurnId ?? null),
});

export async function postSteer(
  workspaceId: string,
  target: string | {fleetId: string; replyToFleetId: string; openFleetId: string},
  message: string,
  operationId: string,
  signal: AbortSignal,
  files?: readonly File[],
  uploadIds?: readonly string[],
): Promise<SteerResult> {
  const fleetId = typeof target === "string" ? target : target.fleetId;
  const addressed = typeof target !== "string" && target.replyToFleetId !== fleetId;
  // New files upload to the recipient. A saved upload is private to its original fleet.
  if (typeof target !== "string" && target.openFleetId !== fleetId && uploadIds?.length) {
    return {ok: false, status: 400, error: "Attach the files again to send them to another fleet."};
  }
  const body: SteerRequest = {
    message,
    operation_id: operationId,
    ...(addressed ? {reply_to_fleet_id: target.replyToFleetId} : {}),
    ...(!files?.length && uploadIds?.length ? { upload_ids: [...uploadIds] } : {}),
  };
  const init = { method: "POST", signal, cache: "no-store", redirect: "manual" } as const;
  const path = directSteerMessagesPath(workspaceId, fleetId);
  for (let attempt = 0; ; attempt += 1) {
    let res: Response;
    try {
      const direct = files?.length
        ? await directFilesFetch(path, { ...init, body: buildMultipartRequest(body, files) })
        : await directRawFetch(path, { ...init, body: JSON.stringify(body) });
      if (!direct && files?.length) {
        if (signal.aborted) return { ok: false, error: NO_ANSWER };
        return { ok: false, error: DIRECT_FILES_UNAVAILABLE, status: 400 };
      }
      res = direct ?? await fetch(steerMessagesUrl(workspaceId, fleetId), {
        method: "POST",
        headers: { "Content-Type": CONTENT_TYPE_JSON },
        body: JSON.stringify(body),
        signal,
        cache: "no-store",
        // The session check answers a signed-out request with a redirect to
        // sign-in. Followed, the sign-in page would read as the steer's answer.
        redirect: "manual",
      });
    } catch {
      return { ok: false, error: NO_ANSWER };
    }
    if (res.type === "opaqueredirect") {
      return { ok: false, error: SIGNED_OUT, status: HTTP_STATUS_UNAUTHORIZED, errorCode: ERROR_CODE.AUTH_401 };
    }
    const result = await answerOf(res);
    if (attempt === 0 && !result.ok) {
      const delayMs = transientRetryDelayMs(res, result.errorCode);
      if (delayMs !== null) {
        try { await waitForRetry(delayMs, signal); } catch { return { ok: false, error: NO_ANSWER }; }
        continue;
      }
    }
    return result;
  }
}

// A body cut off by the abort, or one that is not JSON, reads as none.
async function answerOf(res: Response): Promise<SteerResult> {
  const body: unknown = await res.json().catch(() => null);
  if (res.ok) {
    const accepted = AcceptedSchema.safeParse(body);
    // A success with no receipt proves nothing either way: it carries no
    // status, so the send reads as unconfirmed.
    return accepted.success ? { ok: true, data: accepted.data } : { ok: false, error: NO_RECEIPT };
  }
  // The route answers a refusal as the daemon's RFC 7807 problem body does.
  const problem = ProblemSchema.safeParse(body);
  const refusal = problem.success ? problem.data : {};
  return { ok: false, error: refusalText(refusal) ?? res.statusText, status: res.status, errorCode: refusal.error_code };
}
