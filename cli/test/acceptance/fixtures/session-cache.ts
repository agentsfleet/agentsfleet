/**
 * Ephemeral 0600 session + workspace cache shared across live CLI acceptance
 * child processes during a single `run-lane.ts live` invocation.
 *
 * `global-setup.ts` mints one `regular` and one `admin` Clerk session and
 * fetches their initial workspace payloads once; `run-lane.ts` revokes both
 * sessions and removes the file in its `finally` block.
 */

import { existsSync, readFileSync } from "node:fs";
import fs from "node:fs/promises";
import { Option, Schema } from "effect";

import { revokeSession } from "./clerk-sessions.ts";

const REVOKE_CONCURRENCY = 6;

const CachedWorkspacePayloadSchema = Schema.Struct({
  tenant_id: Schema.String,
  current_workspace_id: Schema.String,
  items: Schema.Array(Schema.Struct({
    workspace_id: Schema.String,
    name: Schema.NullOr(Schema.String),
    created_at: Schema.String,
    joined: Schema.optionalKey(Schema.Boolean),
  })),
});

const CachedSessionSchema = Schema.Struct({
  clerkUserId: Schema.String,
  email: Schema.String,
  sessionId: Schema.String,
  sessionJwt: Schema.String,
  apiUrl: Schema.String,
  workspaces: CachedWorkspacePayloadSchema,
});

const CacheFileSchema = Schema.Record(Schema.String, CachedSessionSchema);

export type CachedWorkspacePayload = typeof CachedWorkspacePayloadSchema.Type;
export type CachedSession = typeof CachedSessionSchema.Type;
export type SessionRevoker = (clerkSecret: string, sessionId: string) => Promise<void>;

export const CLI_SESSION_CACHE_ENV = "AGENTSFLEET_CLI_SESSION_CACHE";

export async function writeSessionCache(
  cachePath: string,
  sessions: ReadonlyArray<CachedSession>,
): Promise<void> {
  const payload: Record<string, CachedSession> = {};
  for (const session of sessions) payload[session.email] = session;
  // `node:fs/promises` writeFile applies `mode: 0o600` atomically on creation; `Bun.write` ignores `mode`.
  await fs.writeFile(cachePath, `${JSON.stringify(payload)}\n`, { mode: 0o600 });
  await fs.chmod(cachePath, 0o600);
}

export function readCachedSession(email: string): CachedSession | null {
  const cache = readCacheMap();
  return cache?.[email] ?? null;
}

export function readCachedWorkspaces(apiUrl: string, token: string): CachedWorkspacePayload | null {
  const cache = readCacheMap();
  if (!cache) return null;
  for (const entry of Object.values(cache)) {
    if (entry.apiUrl === apiUrl && entry.sessionJwt === token) return entry.workspaces;
  }
  return null;
}

export async function revokeAndRemoveSessionCache(
  clerkSecret: string | undefined,
  cachePath: string,
  revoke: SessionRevoker = revokeSession,
): Promise<void> {
  try {
    const cache = readCacheMapFrom(cachePath);
    if (cache && clerkSecret) {
      const entries = Object.values(cache);
      for (let offset = 0; offset < entries.length; offset += REVOKE_CONCURRENCY) {
        const batch = entries.slice(offset, offset + REVOKE_CONCURRENCY);
        await Promise.allSettled(
          batch.map((entry) => revoke(clerkSecret, entry.sessionId)),
        );
      }
    }
  } finally {
    await fs.rm(cachePath, { force: true }).catch(() => undefined);
  }
}

function readCacheMap(): Readonly<Record<string, CachedSession>> | null {
  const cachePath = process.env[CLI_SESSION_CACHE_ENV];
  if (!cachePath) return null;
  return readCacheMapFrom(cachePath);
}

function readCacheMapFrom(cachePath: string): Readonly<Record<string, CachedSession>> | null {
  if (!existsSync(cachePath)) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(cachePath, "utf8"));
  } catch {
    return null;
  }
  const decoded = Schema.decodeUnknownOption(CacheFileSchema)(parsed);
  return Option.isSome(decoded) ? decoded.value : null;
}
