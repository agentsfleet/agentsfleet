// Inviting someone into the caller's own account, and accepting an invite
// into someone else's.

import { Effect } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { resolveAuthToken } from "../workspace/guards.ts";
import { hydrateWorkspacesAfterLogin } from "../auth/login-helpers.ts";
import { TENANT_INVITES_PATH, inviteAcceptPath } from "../../lib/api-paths.ts";
import { isValidId } from "../../lib/id.ts";
import { ValidationError, type CliError } from "../../errors/index.ts";
import { decodeAcceptedInvite, decodeCreatedInvite, decodeOrFail } from "./response-decoders.ts";

const INVITE_CREATED = "Invite created" as const;
const INVITE_ACCEPTED = "Invite accepted" as const;
// The one path an invite link carries: `{dashboard}/invites/{id}`.
const INVITE_SEGMENT = "invites" as const;
const VALUE_MISSING = "-" as const;

export const inviteCreateEffect = (
  raw: string | undefined,
): Effect.Effect<void, CliError, CliConfig | Credentials | HttpClient | Output> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const email = raw?.trim() ?? "";
    if (email === "") {
      return yield* Effect.fail(
        new ValidationError({
          detail: "members invite needs an email address",
          suggestion: "pass the address to invite, such as `agentsfleet members invite ana@example.com`",
        }),
      );
    }
    const body = yield* http.request<unknown>({
      path: TENANT_INVITES_PATH,
      method: "POST",
      body: { email },
      token,
    });
    const invite = yield* decodeOrFail(body, decodeCreatedInvite, "invite");
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(INVITE_CREATED, { ...invite });
      return;
    }
    yield* output.success(`Invited ${invite.email} to your account`);
    yield* output.printTable(
      [
        { key: "label", label: "" },
        { key: "value", label: "" },
      ],
      [
        { label: "INVITE ID", value: invite.id },
        { label: "LINK", value: invite.link },
        { label: "EXPIRES", value: invite.expires_at },
        { label: "EMAIL", value: invite.email_status },
      ],
    );
  });

export const inviteAcceptEffect = (
  raw: string | undefined,
): Effect.Effect<void, CliError, CliConfig | Credentials | HttpClient | Output | Workspaces> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const inviteId = parseInvite(raw ?? "");
    if (inviteId === null) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "an invite is its ID or the invite link",
          suggestion:
            "pass the link from the invite, such as `agentsfleet members accept https://app.agentsfleet.net/invites/<invite_id>`",
        }),
      );
    }
    const body = yield* http.request<unknown>({
      path: inviteAcceptPath(inviteId),
      method: "POST",
      token,
    });
    const accepted = yield* decodeOrFail(body, decodeAcceptedInvite, "accepted invite");
    // The joined account's workspaces are on the server now; refresh the
    // local list so `workspace use` finds them without another login. A
    // repeated accept answers the same workspaces, so it repeats the refresh.
    yield* hydrateWorkspacesAfterLogin(token, `run \`agentsfleet members accept ${inviteId}\` again`);

    const workspaceIds = accepted.workspace_ids;
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(INVITE_ACCEPTED, { ...accepted });
      return;
    }
    yield* output.success(`Joined. Workspaces: ${workspaceIds.join(", ") || VALUE_MISSING}`);
    const [first] = workspaceIds;
    if (first !== undefined) yield* output.info(`Next: agentsfleet workspace use ${first}`);
  });

/**
 * The invite ID `raw` names: an ID itself, or a link with any host whose path
 * is `/invites/<id>`, trailing slash, query and fragment ignored. Anything
 * else is `null`, so no request is sent for it.
 */
const parseInvite = (raw: string): string | null => {
  const wanted = raw.trim();
  if (isValidId(wanted)) return wanted;
  let url: URL;
  try {
    url = new URL(wanted);
  } catch {
    return null;
  }
  const segments = url.pathname.split("/").filter((segment) => segment !== "");
  const [first, id] = segments;
  return segments.length === 2 && first === INVITE_SEGMENT && isValidId(id) ? id : null;
};
