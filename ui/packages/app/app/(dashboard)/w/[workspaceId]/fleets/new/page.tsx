import { notFound } from "next/navigation";
import { PageLayout } from "@agentsfleet/design-system";
import { requireCredential } from "@/lib/auth/credential";
import { listTenantWorkspacesCached } from "@/lib/workspace";
import NewFleetChat from "@/components/domain/fleet/NewFleetChatDynamic";

export const dynamic = "force-dynamic";

export default async function NewFleetPage({params}: {params: Promise<{workspaceId: string}>}) {
  const {workspaceId} = await params;
  const token = await requireCredential();
  const {items} = await listTenantWorkspacesCached(token);
  if (!items.some(item => item.id === workspaceId)) notFound();
  return <PageLayout fullHeight className="flex min-h-0 flex-1 flex-col">
    <NewFleetChat key={workspaceId} workspace={workspaceId} />
  </PageLayout>;
}
