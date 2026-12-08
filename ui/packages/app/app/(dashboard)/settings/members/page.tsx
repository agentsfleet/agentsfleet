import { redirect } from "next/navigation";
import { requireCredential } from "@/lib/auth/credential";
import { SIGN_IN_PATH } from "@/lib/auth/sign-in-redirect";
import { ApiError, HTTP_STATUS_UNAUTHORIZED } from "@/lib/api/errors";
import { listInvites, type InviteSummary, type WaitingInvite } from "@/lib/api/invites";
import { listWaitingInvitesCached } from "@/lib/invites";
import { listMembers, readCurrentUserId, type MemberSummary } from "@/lib/api/tenant-members";
import { MembersView } from "./components/MembersView";

export const dynamic = "force-dynamic";

// The caller's own account: every person owns the one signup made them, so
// this page is always theirs to manage. Both lists are one page each.
export default async function MembersPage({searchParams}: {searchParams: Promise<{invite?: string | string[]}>}) {
  const {invite} = await searchParams;
  const [members, invites, viewerUserId, waiting] = await loadTeam(await requireCredential());
  return <MembersView initialMembers={members} initialInvites={invites} viewerUserId={viewerUserId}
    waiting={waiting} linkedInvite={typeof invite === "string" ? invite : undefined} />;
}

async function loadTeam(token: string): Promise<[MemberSummary[], InviteSummary[], string, WaitingInvite[]]> {
  try {
    return await Promise.all([listMembers(token), listInvites(token), readCurrentUserId(token), listWaitingInvitesCached(token)]);
  } catch (e) {
    if (e instanceof ApiError && e.status === HTTP_STATUS_UNAUTHORIZED) redirect(SIGN_IN_PATH);
    throw e;
  }
}
