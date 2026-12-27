import { AiSetupProvider } from "@/components/ai-apps/AiSetup";
import { TooltipProvider } from "@agentsfleet/design-system";
import { ShellFrame } from "@/components/layout/ShellFrame";
import { credential } from "@/lib/auth/credential";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";
import { getTenantBillingCached } from "@/lib/api/tenant_billing";
import type { WaitingInvite } from "@/lib/api/invites";
import { listWaitingInvitesCached } from "@/lib/invites";

const NO_WAITING_INVITES: WaitingInvite[] = [];

export default async function DashboardLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  const token = await credential();
  // Start all three reads together. Only workspace membership gates the
  // shell. The two optional indicators stream into their own boundaries.
  const workspaces = token ? dashboardWorkspaces(token) : null;
  const billing = token ? getTenantBillingCached(token).catch(() => null) : null;
  const waitingInvites = token ? listWaitingInvitesCached(token).catch(() => NO_WAITING_INVITES) : NO_WAITING_INVITES;
  const listResult = await workspaces;
  if (listResult?.kind === "rejected") return <RejectedSession sessionId={listResult.sessionId} />;

  // Shell controls derive the active workspace from `/w/<id>/…`; no
  // `activeWorkspaceId` prop or cookie owns navigation state. ShellFrame wraps
  // both workspace-scoped and tenant/platform pages.
  // The dashboard's ONE tooltip provider. `Tooltip` is Radix's Root, which
  // reads provider context unconditionally and THROWS when there is none — so
  // an island rendering a relative `Time` (tooltip on by default) took its
  // whole page down. Mounting it here makes that unrepresentable instead of a
  // rule each new island has to remember.
  //
  // Here and not the root layout: above every route group it also loaded the
  // tooltip runtime into the auth bundles, which render no tooltips at all.
  // Every tooltip in the app is under this segment. A client component in a
  // Server Component layout — `children` still stream through as slots, and
  // `(dashboard)/error.tsx` renders inside this layout, so the error surface
  // is covered too.
  return (
    <TooltipProvider>
      <AiSetupProvider><ShellFrame
        workspaces={listResult?.items ?? []}
        billing={billing}
        waitingInvites={waitingInvites}
      >
        {children}
      </ShellFrame></AiSetupProvider>
    </TooltipProvider>
  );
}
