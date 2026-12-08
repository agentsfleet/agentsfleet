import { redirect } from "next/navigation";
import { teamInvitationsPath } from "../../settings/members/copy";

export const dynamic = "force-dynamic";

// Email links retain the linked invitation when they open Team.
export default async function InvitePage({ params }: { params: Promise<{ inviteId: string }> }) {
  const { inviteId } = await params;
  redirect(teamInvitationsPath(inviteId));
}
