import { RouteLoading } from "@/components/layout/RouteLoading";
import { Suspense } from "react";
import { PageLayout } from "@agentsfleet/design-system";
import { credential, requireCredential } from "@/lib/auth/credential";
import { listTenantModelEntriesCached } from "./lib/reads";
import { ModelCatalogueProvider } from "./components/ModelCatalogueProvider";
import ModelsRegistryTable from "./components/ModelsRegistryTable";
import { libraryErrorFromCause, type LibraryError } from "@/lib/api/library-types";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";

export const dynamic = "force-dynamic";

/**
 * An ordinary visit reads the FIRST registry page and nothing
 * else — no global model catalogue, no secret list.
 *
 * The secret list used to load here in parallel on every visit, to seed a
 * picker most visits never open. It now loads on the path that needs it,
 * through the refetch seam `ModelsRegistryTable` already owned.
 */
export default async function ModelsKeysPage({
  params,
}: {
  params: Promise<{ workspaceId: string }>;
}) {
  const { workspaceId } = await params;
  await requireCredential();

  return (
    <Suspense fallback={<RouteLoading />}>
      <PageLayout>
        <ModelsRegistryData workspaceId={workspaceId} />
      </PageLayout>
    </Suspense>
  );
}

/**
 * Async data region: reads the first registry page. Exported so it renders and
 * tests in isolation, matching `ApprovalsData`.
 *
 * The read never REJECTS. Suspense here buys latency, not error handling — a
 * rejected promise would throw in render and need an ErrorBoundary, trading
 * the failed-versus-empty distinction for an undifferentiated fallback.
 */
export async function ModelsRegistryData({ workspaceId }: { workspaceId: string }) {
  const token = await credential();
  if (!token) return null;

  // A failed read is NOT an empty registry. The previous `.catch(() => EMPTY)`
  // rendered "you have no models" at a user whose models were merely
  // unreachable, offering them no way to tell the difference and no way back.
  // The typed error reaches the table, which distinguishes it from empty and
  // offers retry.
  let page = null;
  let error: LibraryError | null = null;
  const [entriesResult, list] = await Promise.all([
    listTenantModelEntriesCached(token).then(
      (value) => ({ ok: true as const, value }),
      (cause: unknown) => ({ ok: false as const, cause }),
    ),
    // Reuse the shell's per-request read for display labels only. Every write
    // uses the workspace persisted on the model, regardless of these labels.
    dashboardWorkspaces(token),
  ]);
  if (entriesResult.ok) page = entriesResult.value;
  else error = libraryErrorFromCause(entriesResult.cause);
  if (list.kind === "rejected") return <RejectedSession sessionId={list.sessionId} />;
  const workspaces = list.items?.map(({id, name}) => ({id, name})) ?? [];

  return (
    <ModelCatalogueProvider>
      <ModelsRegistryTable workspaceId={workspaceId} workspaces={workspaces} initialPage={page} initialError={error} />
    </ModelCatalogueProvider>
  );
}
