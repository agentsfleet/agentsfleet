import { redirect } from "next/navigation";
import { teamInvitationsPath } from "../settings/members/copy";

export const dynamic = "force-dynamic";

export default function InvitesPage() {
  redirect(teamInvitationsPath());
}
