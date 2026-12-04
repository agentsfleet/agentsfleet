// The member and invite responses, read from `unknown` so a malformed body
// fails as `UnexpectedError` rather than printing fields that are not there.

import { Effect } from "effect";
import { isRecord, isString } from "../../lib/guards.ts";
import { isInstant } from "../../lib/instant.ts";
import { UnexpectedError } from "../../errors/index.ts";

/** One member as the members page lists them. */
export interface MemberRow {
  readonly user_id: string;
  readonly email: string;
  readonly display_name: string | null;
  readonly role: string;
  readonly joined_at: string;
}

export interface MemberPage {
  readonly items: ReadonlyArray<MemberRow>;
  /** The server's count of every member; `null` when it sent none. */
  readonly total: number | null;
}

export interface CreatedInvite {
  readonly id: string;
  readonly email: string;
  readonly role: string;
  readonly link: string;
  readonly expires_at: string;
  readonly created_at: string;
  readonly email_status: string;
  /** When the mail relay accepted the invite; `null` until it has. */
  readonly email_sent_at: string | null;
}

export interface AcceptedInvite {
  readonly tenant_id: string;
  readonly workspace_ids: ReadonlyArray<string>;
}

const RETRY = "retry, and report it if it persists" as const;

/** Decodes `value` with `decode`, failing as `UnexpectedError` naming `what`. */
export const decodeOrFail = <A>(
  value: unknown,
  decode: (value: unknown) => A | null,
  what: string,
): Effect.Effect<A, UnexpectedError> => {
  const decoded = decode(value);
  return decoded === null
    ? Effect.fail(new UnexpectedError({ detail: `the server's ${what} is malformed`, suggestion: RETRY }))
    : Effect.succeed(decoded);
};

export const decodeMemberPage = (value: unknown): MemberPage | null => {
  if (!isRecord(value) || !Array.isArray(value.items)) return null;
  const items: MemberRow[] = [];
  for (const raw of value.items) {
    const member = decodeMember(raw);
    if (member === null) return null;
    items.push(member);
  }
  return { items, total: typeof value.total === "number" ? value.total : null };
};

export const decodeCreatedInvite = (value: unknown): CreatedInvite | null => {
  if (!isRecord(value)) return null;
  const { id, email, role, link, expires_at, created_at, email_status } = value;
  const sentAt = value.email_sent_at ?? null;
  if (
    !isFilled(id) ||
    !isString(email) ||
    !isString(role) ||
    !isFilled(link) ||
    !isInstant(expires_at) ||
    !isInstant(created_at) ||
    !isString(email_status) ||
    (sentAt !== null && !isInstant(sentAt))
  ) {
    return null;
  }
  return { id, email, role, link, expires_at, created_at, email_status, email_sent_at: sentAt };
};

export const decodeAcceptedInvite = (value: unknown): AcceptedInvite | null => {
  if (!isRecord(value) || !isFilled(value.tenant_id) || !Array.isArray(value.workspace_ids)) {
    return null;
  }
  const workspaceIds: unknown[] = value.workspace_ids;
  if (!workspaceIds.every(isFilled)) return null;
  return { tenant_id: value.tenant_id, workspace_ids: workspaceIds };
};

const isFilled = (value: unknown): value is string => isString(value) && value.trim() !== "";

const decodeMember = (value: unknown): MemberRow | null => {
  if (!isRecord(value)) return null;
  const { user_id, email, display_name, role, joined_at } = value;
  if (
    !isFilled(user_id) ||
    !isString(email) ||
    (display_name !== null && !isString(display_name)) ||
    !isString(role) ||
    !isInstant(joined_at)
  ) {
    return null;
  }
  return { user_id, email, display_name, role, joined_at };
};
