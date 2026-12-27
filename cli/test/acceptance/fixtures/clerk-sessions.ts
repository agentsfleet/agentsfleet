/**
 * Clerk session lifecycle for the acceptance fixtures. Sessions `mintTokens`
 * opens are revoked at teardown; sessions a browser handoff opens are revoked
 * when the handoff ends, so no fixture session outlives its run on the tenant.
 */

import { Option, Schema } from "effect";

import { ClerkRequestError, clerkRequest } from "./clerk-request.ts";

type OperationResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: unknown };

const CLERK_NOT_FOUND_STATUS = 404;
const CLERK_RESOURCE_NOT_FOUND = "resource_not_found";
const ACTIVE_SESSION_STATUS = "active";
const SESSION_LIST_LIMIT = "10";
const SessionSchema = Schema.Struct({ id: Schema.String });
const SessionListSchema = Schema.Array(SessionSchema);

/** The sessions a run opens for itself, each revoked at teardown by `revokeAll`. */
export class MintedSessions {
  readonly #secretBySession = new Map<string, string>();

  async create(clerkSecret: string, clerkUserId: string): Promise<string> {
    const sessionId = sessionIdOf(await clerkRequest(clerkSecret, "POST", "/sessions", { user_id: clerkUserId }));
    this.#secretBySession.set(sessionId, clerkSecret);
    return sessionId;
  }

  async revoke(sessionId: string): Promise<void> {
    const clerkSecret = this.#secretBySession.get(sessionId);
    if (clerkSecret === undefined) throw new Error(`session ${sessionId} was not minted by this registry`);
    await revokeSession(clerkSecret, sessionId);
    this.#secretBySession.delete(sessionId);
  }

  async revokeAll(): Promise<void> {
    await Promise.all([...this.#secretBySession.keys()].map((sessionId) => this.revoke(sessionId)));
  }
}

/** The run's registry: `mintTokens` fills it and the live lane's teardown drains it. */
export const mintedSessions = new MintedSessions();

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

/**
 * Revokes every session `operation` opens on the browser client `clientId`, however
 * it ends. A successful operation signed in on that client, so a sweep that then
 * finds no new session was looking at the wrong client and fails.
 */
export async function withClientSessionSweep<T>(
  clerkSecret: string,
  clientId: string,
  operation: () => Promise<T>,
): Promise<T> {
  const previousIds = await listClientSessionIds(clerkSecret, clientId);
  let succeeded = false;
  return withCleanup(
    async () => {
      const value = await operation();
      succeeded = true;
      return value;
    },
    async () => {
      const revoked = await revokeNewSessions(clerkSecret, clientId, previousIds);
      if (succeeded && revoked === 0) throw new Error(`the session sweep found no session opened on client ${clientId}`);
    },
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

export async function revokeSession(clerkSecret: string, sessionId: string): Promise<void> {
  try {
    await clerkRequest(clerkSecret, "POST", `/sessions/${sessionId}/revoke`);
  } catch (err: unknown) {
    // Only Clerk's own "no such session" means it is already gone; a 404 on a wrong path still fails.
    if (!(err instanceof ClerkRequestError && err.status === CLERK_NOT_FOUND_STATUS
      && err.codes.includes(CLERK_RESOURCE_NOT_FOUND))) throw err;
  }
}

function sessionIdOf(session: unknown): string {
  const decoded = Schema.decodeUnknownOption(SessionSchema)(session);
  if (Option.isNone(decoded)) throw new Error("Clerk returned a session without an id");
  return decoded.value.id;
}

async function listClientSessionIds(clerkSecret: string, clientId: string): Promise<Set<string>> {
  const query = new URLSearchParams({ client_id: clientId, status: ACTIVE_SESSION_STATUS, limit: SESSION_LIST_LIMIT });
  const sessions = Schema.decodeUnknownOption(SessionListSchema)(
    await clerkRequest(clerkSecret, "GET", `/sessions?${query.toString()}`));
  if (Option.isNone(sessions)) throw new Error("Clerk's session list is not an array of sessions");
  return new Set(sessions.value.map((session) => session.id));
}

/** Revokes the client's sessions that `previousIds` lacks and answers how many there were. */
async function revokeNewSessions(clerkSecret: string, clientId: string, previousIds: ReadonlySet<string>): Promise<number> {
  const currentIds = await listClientSessionIds(clerkSecret, clientId);
  const newIds = [...currentIds].filter((id) => !previousIds.has(id));
  await Promise.all(newIds.map((id) => revokeSession(clerkSecret, id)));
  return newIds.length;
}

/** Runs `operation`, then `cleanup` however it ended; both failures surface together. */
async function withCleanup<T>(
  operation: () => Promise<T>,
  cleanup: () => Promise<unknown>,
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
