import { notFound, redirect } from "next/navigation";
import { requireCredential } from "@/lib/auth/credential";
import { defaultFleetPath } from "@/lib/api/fleets";
import { listTenantWorkspacesCached } from "@/lib/workspace";

export const dynamic = "force-dynamic";

export default async function FleetsPage({params}: {params: Promise<{workspaceId: string}>}) {
  const {workspaceId} = await params;
  const token = await requireCredential();
  // The scoped fleet read checks membership. Mount the dashboard only at its destination.
  const path = await defaultFleetPath(workspaceId, token).catch(async (failure: unknown) => {
    // As in the workspace layout, only a confirmed missing workspace renders a 404.
    const owned = await listTenantWorkspacesCached(token).catch(() => null);
    if (owned && !owned.items.some(workspace => workspace.id === workspaceId)) notFound();
    throw failure;
  });
  redirect(path);
}
