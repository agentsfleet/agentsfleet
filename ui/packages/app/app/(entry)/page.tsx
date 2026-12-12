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

// Resolve the destination outside the dashboard layout. A returning visitor only
// mounts the shell at their final URL. The empty and setup states still need it.
export default async function DashboardIndexPage() {
  const token = await requireCredential();

  // Only a successful empty list offers workspace creation. Ordinary failures
  // reach the retry boundary, and signup can wait for its tenant claim.
  let first;
  try {
    first = await firstTenantWorkspace(token);
  } catch (failure) {
    const refusal = await workspaceRefusal(failure);
    if (refusal?.kind === "opening") return <DashboardLayout><AccountSetup /></DashboardLayout>;
    if (refusal) return <RejectedSession sessionId={refusal.sessionId} />;
    throw failure;
  }
  if (first) redirect(await defaultFleetPath(first.id, token));

  return <DashboardLayout><NoWorkspaceEmptyState /></DashboardLayout>;
}
