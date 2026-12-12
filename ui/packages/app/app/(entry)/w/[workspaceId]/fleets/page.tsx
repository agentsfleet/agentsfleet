import { notFound, redirect } from "next/navigation";
import { requireCredential } from "@/lib/auth/credential";
import { defaultFleetPath } from "@/lib/api/fleets";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";

export const dynamic = "force-dynamic";

export default async function FleetsPage({params}: {params: Promise<{workspaceId: string}>}) {
  const {workspaceId} = await params;
  const token = await requireCredential();
  // The scoped fleet read checks membership. Mount the dashboard only at its destination.
  let path;
  try {
    path = await defaultFleetPath(workspaceId, token);
  } catch (failure) {
    // As in the workspace layout, only a confirmed missing workspace renders a 404.
    const owned = await dashboardWorkspaces(token);
    if (owned.kind === "rejected") return <RejectedSession sessionId={owned.sessionId} />;
    if (owned.items && !owned.items.some(workspace => workspace.id === workspaceId)) notFound();
    throw failure;
  }
  redirect(path);
}
