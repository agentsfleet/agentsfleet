import { requireCredential } from "@/lib/auth/credential";
import { workspaceRefusal } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";
import { redirect } from "next/navigation";
import { firstTenantWorkspace } from "@/lib/api/workspaces";
import { defaultFleetPath } from "@/lib/api/fleets";
import DashboardLayout from "../(dashboard)/layout";
import NoWorkspaceEmptyState from "@/components/layout/NoWorkspaceEmptyState";
import { AccountSetup } from "./AccountSetup";

export const dynamic = "force-dynamic";

// limit: AP10
const ENTRY_READ_TIMEOUT_MS = 30_000;

// Resolve the destination outside the dashboard layout. A returning visitor only
// mounts the shell at their final URL. Only the empty state needs the shell to create a workspace.
export default async function DashboardIndexPage() {
  const token = await requireCredential();
  // One deadline covers every page of the workspace list and the destination.
  // A timeout reaches the retry boundary, never the create-workspace prompt.
  const signal = AbortSignal.timeout(ENTRY_READ_TIMEOUT_MS);

  // Only a successful empty list offers workspace creation. Ordinary failures
  // reach the retry boundary, and signup can wait for its tenant claim.
  let first;
  try {
    first = await firstTenantWorkspace(token, signal);
  } catch (failure) {
    const refusal = await workspaceRefusal(failure);
    if (refusal?.kind === "opening") return <AccountSetup />;
    if (refusal) return <RejectedSession sessionId={refusal.sessionId} />;
    throw failure;
  }
  if (first) redirect(await defaultFleetPath(first.id, token, signal));

  return <DashboardLayout><NoWorkspaceEmptyState /></DashboardLayout>;
}
