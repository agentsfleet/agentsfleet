// The people in your account, and invites to other accounts.
//
// `list`, `show`, `invite` and `delete` act on your own account, as every
// `/v1/tenants/me` route does; `accept` is the one leaf that joins someone
// else's.

import { Command } from "effect/cli";
import { guardedHandler } from "./guarded-handler.ts";
import {
  memberDeleteEffect,
  memberListEffect,
  memberShowEffect,
} from "../../commands/member/member.ts";
import { inviteAcceptEffect, inviteCreateEffect } from "../../commands/member/invite.ts";
import { emailArgument, inviteArgument, memberArgument, VERB } from "./flags.ts";

const memberListCommand = Command.make(VERB.list, {}).pipe(
  Command.withDescription("List the people in your account"),
  guardedHandler(() => memberListEffect),
);

const memberShowCommand = Command.make(VERB.show, { member: memberArgument }).pipe(
  Command.withDescription("Show one person in your account"),
  guardedHandler(({ member }) => memberShowEffect(member)),
);

const memberInviteCommand = Command.make("invite", { email: emailArgument }).pipe(
  Command.withDescription("Invite someone to your account by email"),
  guardedHandler(({ email }) => inviteCreateEffect(email)),
);

const memberDeleteCommand = Command.make(VERB.delete, { member: memberArgument }).pipe(
  Command.withDescription("Remove someone from your account (their own account stays)"),
  guardedHandler(({ member }) => memberDeleteEffect(member)),
);

const memberAcceptCommand = Command.make("accept", { invite: inviteArgument }).pipe(
  Command.withDescription("Accept an invite to someone else's account"),
  guardedHandler(({ invite }) => inviteAcceptEffect(invite)),
);

export const membersCommand = () => Command.make("members").pipe(
  Command.withDescription("Manage who is in your account, and accept invites to others"),
  Command.withSubcommands([
    memberListCommand,
    memberShowCommand,
    memberInviteCommand,
    memberDeleteCommand,
    memberAcceptCommand,
  ]),
);
