/**
 * Clerk session lifecycle for the acceptance fixtures. Sessions `mintTokens`
 * opens are revoked at teardown; sessions a browser handoff opens are revoked
 * when the handoff ends, so no fixture session outlives its run on the tenant.
 */

import { ClerkRequestError, clerkRequest } from "./clerk-request.ts";

type OperationResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: unknown };

const CLERK_NOT_FOUND_STATUS = 404;
const CLERK_RESOURCE_NOT_FOUND = "resource_not_found";
const ACTIVE_SESSION_STATUS = "active";
const SESSION_LIST_LIMIT = "10";
const mintedSessions = new Map<string, string>();

/** Opens a session for `clerkUserId`; `revokeMintedSessions` revokes it at teardown. */
export async function createSession(clerkSecret: string, clerkUserId: string): Promise<string> {
  const sessionId = sessionIdOf(await clerkRequest(clerkSecret, "POST", "/sessions", { user_id: clerkUserId }));
  mintedSessions.set(sessionId, clerkSecret);
  return sessionId;
}

export async function revokeSession(clerkSecret: string, sessionId: string): Promise<void> {
  try {
    await clerkRequest(clerkSecret, "POST", `/sessions/${sessionId}/revoke`);
  } catch (err: unknown) {
    // Only Clerk's own "no such session" means it is already gone; a 404 on a wrong path still fails.
    if (!(err instanceof ClerkRequestError && err.status === CLERK_NOT_FOUND_STATUS
      && err.codes.includes(CLERK_RESOURCE_NOT_FOUND))) throw err;
  }
  mintedSessions.delete(sessionId);
}

export async function revokeMintedSessions(): Promise<void> {
  const sessions = [...mintedSessions.entries()];
  await Promise.all(sessions.map(([sessionId, clerkSecret]) =>
    revokeSession(clerkSecret, sessionId)
  ));
}

/** Revokes the sessions `operation` opens on the browser client `clientId` when it fails. */
export async function withClientSessionSweepOnFailure<T>(
  clerkSecret: string,
  clientId: string,
  operation: () => Promise<T>,
): Promise<T> {
  const previousIds = await listClientSessionIds(clerkSecret, clientId);
  try {
    return await operation();
  } catch (error: unknown) {
    try {
      await revokeNewSessions(clerkSecret, clientId, previousIds);
    } catch (cleanupError: unknown) {
      throw new AggregateError([error, cleanupError], "browser handoff and session sweep both failed");
    }
    throw error;
  }
}

/** Revokes every session `operation` opens on the browser client `clientId`, however it ends. */
export async function withClientSessionSweep<T>(
  clerkSecret: string,
  clientId: string,
  operation: () => Promise<T>,
): Promise<T> {
  const previousIds = await listClientSessionIds(clerkSecret, clientId);
  return withCleanup(
    operation,
    () => revokeNewSessions(clerkSecret, clientId, previousIds),
    "browser handoff and session sweep both failed",
  );
}

export async function withSessionRevocation<T>(
  clerkSecret: string,
  sessionId: string,
  operation: () => Promise<T>,
): Promise<T> {
  return withCleanup(
    operation,
    () => revokeSession(clerkSecret, sessionId),
    "browser handoff and session revocation both failed",
  );
}

function sessionIdOf(session: unknown): string {
  if (typeof session === "object" && session !== null && "id" in session && typeof session.id === "string") {
    return session.id;
  }
  throw new Error("Clerk returned a session without an id");
}

async function listClientSessionIds(clerkSecret: string, clientId: string): Promise<Set<string>> {
  const query = new URLSearchParams({ client_id: clientId, status: ACTIVE_SESSION_STATUS, limit: SESSION_LIST_LIMIT });
  const sessions = await clerkRequest(clerkSecret, "GET", `/sessions?${query.toString()}`);
  if (!Array.isArray(sessions)) throw new Error("Clerk session list returned a non-array");
  return new Set(sessions.map(sessionIdOf));
}

async function revokeNewSessions(clerkSecret: string, clientId: string, previousIds: ReadonlySet<string>): Promise<void> {
  const currentIds = await listClientSessionIds(clerkSecret, clientId);
  await Promise.all([...currentIds].filter((id) => !previousIds.has(id))
    .map((id) => revokeSession(clerkSecret, id)));
}

/** Runs `operation`, then `cleanup` however it ended; both failures surface together. */
async function withCleanup<T>(
  operation: () => Promise<T>,
  cleanup: () => Promise<void>,
  bothFailed: string,
): Promise<T> {
  let result: OperationResult<T>;
  try {
    result = { ok: true, value: await operation() };
  } catch (error: unknown) {
    result = { ok: false, error };
  }
  try {
    await cleanup();
  } catch (cleanupError: unknown) {
    if (!result.ok) throw new AggregateError([result.error, cleanupError], bothFailed);
    throw cleanupError;
  }
  if (!result.ok) throw result.error;
  return result.value;
}
