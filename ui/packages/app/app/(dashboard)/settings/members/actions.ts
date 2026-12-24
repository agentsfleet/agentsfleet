"use server";

import { withToken, type ActionResult } from "@/lib/actions/with-token";
import { revalidatePath } from "next/cache";
import { acceptInvite, createInvite, listInvites, revokeInvite, sendInviteEmail, type InviteSummary, type AcceptedInvite } from "@/lib/api/invites";
import { listMembers, removeMember, type MemberSummary } from "@/lib/api/tenant-members";

export type Team = { members: MemberSummary[]; invites: InviteSummary[] };

export async function loadTeamAction(list?: keyof Team): Promise<ActionResult<Partial<Team>>> {
  return withToken(async (token) => {
    if (list === "invites") return {invites: await listInvites(token)};
    if (list === "members") return {members: await listMembers(token)};
    const [members, invites] = await Promise.all([listMembers(token), listInvites(token)]);
    return { members, invites };
  });
}

export async function createInviteAction(email: string): Promise<ActionResult<InviteSummary>> {
  return withToken((token) => createInvite(token, email));
}

export async function acceptInviteAction(inviteId: string): Promise<ActionResult<AcceptedInvite>> {
  const result = await withToken(token => acceptInvite(token, inviteId));
  if (result.ok) revalidatePath("/", "layout");
  return result;
}

export async function revokeInviteAction(inviteId: string): Promise<ActionResult<void>> {
  return withToken((token) => revokeInvite(token, inviteId));
}

export async function sendInviteEmailAction(inviteId: string): Promise<ActionResult<void>> {
  return withToken((token) => sendInviteEmail(token, inviteId));
}

export async function removeMemberAction(userId: string): Promise<ActionResult<void>> {
  return withToken((token) => removeMember(token, userId));
}
