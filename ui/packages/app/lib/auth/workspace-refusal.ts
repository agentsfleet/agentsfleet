import { ApiError, HTTP_STATUS_UNAUTHORIZED } from "@/lib/api/errors";
import { ERROR_CODE } from "@/lib/errors";
import { listTenantWorkspacesCached } from "@/lib/workspace";
import { claims } from "./credential";

/** The tenant claim's name, and the object the provider nests it under. */
const CLAIM_TENANT_ID = "tenant_id";
const CLAIM_METADATA = "metadata";

/** Only a refusal of the caller's own workspace list can end a browser session.
 * A new signup can reach the list before its tenant claim arrives. */
export async function workspaceRefusal(failure: unknown) {
  if (!(failure instanceof ApiError)) return null;
  const rejected = failure.status === HTTP_STATUS_UNAUTHORIZED && failure.code === ERROR_CODE.AUTH_UNAUTHORIZED;
  const missingScope = failure.status === 403 && failure.code === ERROR_CODE.INSUFFICIENT_SCOPE;
  if (!rejected && !missingScope) return null;
  const session = await claims();
  if (session === null) return null;
  // Match the daemon's top-level claim precedence over the template's metadata.
  const metadata = session[CLAIM_METADATA];
  const nested =
    typeof metadata === "object" && metadata !== null
      ? (metadata as Record<string, unknown>)[CLAIM_TENANT_ID]
      : undefined;
  const tenant = session[CLAIM_TENANT_ID] ?? nested;
  if (typeof tenant !== "string" || tenant === "") return { kind: "opening" } as const;
  if (!rejected || typeof session.sid !== "string" || !session.sid) return null;
  return { kind: "rejected", sessionId: session.sid } as const;
}

// Next can reuse a mounted layout during navigation. Each page reading the
// shared list must handle a rejected session, even when the shell stays put.
export async function dashboardWorkspaces(token: string) {
  try {
    const { items } = await listTenantWorkspacesCached(token);
    return { kind: "ready", items } as const;
  } catch (failure) {
    const refusal = await workspaceRefusal(failure);
    if (refusal?.kind === "rejected") return refusal;
    return { kind: "unavailable", items: null, failure } as const;
  }
}
