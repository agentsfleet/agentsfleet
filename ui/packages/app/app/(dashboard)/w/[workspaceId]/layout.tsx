import { requireCredential } from "@/lib/auth/credential";
import { notFound } from "next/navigation";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";

// Ownership guard for the workspace-scoped subtree. The URL `workspaceId` is a
// UX selector, so a hand-edited/shared/stale id that the tenant doesn't own
// renders `notFound()` here rather than another workspace's data. This is
// defence-in-depth on top of the real security boundary: every backend call
// under this route re-authorizes with `ownsWithinTenant` server-side (the URL
// id is NEVER an authorization input). No data client runs before this check.
export default async function WorkspaceLayout({
  children,
  params,
}: {
  children: React.ReactNode;
  params: Promise<{ workspaceId: string }>;
}) {
  const { workspaceId } = await params;
  const token = await requireCredential();

  // Only a successful list can establish that this workspace is missing.
  // A transient failure leaves authorization to the backend.
  const list = await dashboardWorkspaces(token);
  if (list.kind === "rejected") return <RejectedSession sessionId={list.sessionId} />;
  if (list.items && !list.items.some(workspace => workspace.id === workspaceId)) notFound();

  return <>{children}</>;
}
