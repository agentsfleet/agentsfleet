import { notFound } from "next/navigation";
import { PageLayout } from "@agentsfleet/design-system";
import { requireCredential } from "@/lib/auth/credential";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";
import NewFleetChat from "@/components/domain/fleet/NewFleetChatDynamic";

export const dynamic = "force-dynamic";

export default async function NewFleetPage({params}: {params: Promise<{workspaceId: string}>}) {
  const {workspaceId} = await params;
  const token = await requireCredential();
  const list = await dashboardWorkspaces(token);
  if (list.kind === "rejected") return <RejectedSession sessionId={list.sessionId} />;
  if (list.kind === "unavailable") throw list.failure;
  const membership = list.items.find(item => item.id === workspaceId);
  if (!membership) notFound();
  return <PageLayout fullHeight className="flex min-h-0 flex-1 flex-col">
    <NewFleetChat account={membership.account.tenant_id} key={workspaceId} workspace={workspaceId} />
  </PageLayout>;
}
