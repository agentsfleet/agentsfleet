// The people in the caller's own account: list, show and delete.
//
// Every route here is `/v1/tenants/me/…`, which the daemon resolves to the
// caller's own account, so a member of someone else's account manages their
// own account's members here, never the account they joined.

import { Effect } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { resolveAuthToken } from "../workspace/guards.ts";
import { TENANT_MEMBERS_PATH, tenantMemberPath } from "../../lib/api-paths.ts";
import { isValidId } from "../../lib/id.ts";
import { ValidationError, type CliError } from "../../errors/index.ts";
import { decodeMemberPage, decodeOrFail, type MemberPage, type MemberRow } from "./response-decoders.ts";

type MemberServices = CliConfig | Credentials | HttpClient | Output;

const MEMBERS_LISTED = "Members" as const;
const MEMBER_SHOWN = "Member" as const;
const LIST_HINT = "run `agentsfleet members list` to see who is in your account" as const;
const NAME_MISSING = "-" as const;

// The member list carries an email for a name and the joined time for an age.
const LIST_TABLE_SPEC = {
  name: { key: "email", label: "EMAIL" },
  id: { key: "user_id" },
  domain: [
    { key: "display_name", label: "NAME" },
    { key: "role", label: "ROLE" },
  ],
  ageKey: "joined_at",
} as const;

export const memberListEffect: Effect.Effect<void, CliError, MemberServices> = Effect.gen(
  function* () {
    const output = yield* Output;
    const page = yield* fetchMembers;
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(MEMBERS_LISTED, {
        items: page.items,
        total: page.total ?? page.items.length,
        next_cursor: null,
      });
      return;
    }
    if (page.items.length === 0) {
      yield* output.info("no members found");
      return;
    }
    yield* output.printEntityTable(LIST_TABLE_SPEC, page.items.map(listTableRow));
  },
);

export const memberShowEffect = (
  raw: string | undefined,
): Effect.Effect<void, CliError, MemberServices> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const member = yield* resolveMember(raw);
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(MEMBER_SHOWN, { ...member });
      return;
    }
    yield* output.printTable(
      [
        { key: "label", label: "" },
        { key: "value", label: "" },
      ],
      [
        { label: "EMAIL", value: member.email },
        { label: "NAME", value: member.display_name ?? NAME_MISSING },
        { label: "ROLE", value: member.role },
        { label: "USER ID", value: member.user_id },
        { label: "JOINED", value: member.joined_at },
      ],
    );
  });

export const memberDeleteEffect = (
  raw: string | undefined,
): Effect.Effect<void, CliError, MemberServices> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const member = yield* resolveMember(raw);
    yield* http.request<unknown>({
      path: tenantMemberPath(member.user_id),
      method: "DELETE",
      token,
    });
    yield* output.success(
      `${member.email} removed from your account. Their own account is untouched.`,
      { deleted: true, user_id: member.user_id },
    );
  });

const listTableRow = (member: MemberRow) => ({
  ...member,
  display_name: member.display_name ?? NAME_MISSING,
});

/** An address as the daemon stores it: trimmed and lowercased. */
const foldEmail = (raw: string): string => raw.trim().toLowerCase();

/** The member `raw` names, by user ID or by email, when one does. */
const findMember = (members: ReadonlyArray<MemberRow>, raw: string): MemberRow | undefined => {
  const wanted = raw.trim();
  if (isValidId(wanted)) return members.find((member) => member.user_id === wanted);
  const email = foldEmail(wanted);
  return members.find((member) => foldEmail(member.email) === email);
};

/** Every member of the caller's own account; the route answers one page. */
const fetchMembers: Effect.Effect<MemberPage, CliError, MemberServices> = Effect.gen(function* () {
  const http = yield* HttpClient;
  const token = yield* resolveAuthToken;
  const raw = yield* http.request<unknown>({ path: TENANT_MEMBERS_PATH, token });
  return yield* decodeOrFail(raw, decodeMemberPage, "member list");
});

/**
 * The member `raw` names, read from the list first.
 *
 * Always read first, even for a user ID: removing someone who is not a
 * member answers 204, so an unchecked typo would report a removal that never
 * happened.
 */
const resolveMember = (raw: string | undefined): Effect.Effect<MemberRow, CliError, MemberServices> =>
  Effect.gen(function* () {
    const wanted = raw?.trim() ?? "";
    if (wanted === "") {
      return yield* Effect.fail(
        new ValidationError({
          detail: "name a member by user ID or email",
          suggestion: LIST_HINT,
        }),
      );
    }
    const member = findMember((yield* fetchMembers).items, wanted);
    if (member === undefined) {
      return yield* Effect.fail(
        new ValidationError({
          detail: `no one in your account matches ${wanted}`,
          suggestion: LIST_HINT,
        }),
      );
    }
    return member;
  });
