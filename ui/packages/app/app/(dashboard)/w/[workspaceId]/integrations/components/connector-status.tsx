import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog, type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import IntegrationsConnectors, { type ConnectorFetchError } from "./IntegrationsConnectors";

// One workspace-scoped response supplies the cards, status and connection labels.
// When `initialCatalog` is passed from the page's parallel `Promise.allSettled`,
// this avoids a nested SSR waterfall while keeping standalone rendering intact.
export async function ConnectorStatus({
  workspaceId,
  initialCatalog,
  initialCatalogError,
  mcp,
}: {
  workspaceId: string;
  initialCatalog?: ConnectorCatalogEntry[];
  initialCatalogError?: ConnectorFetchError | null;
  mcp?: (hosted: ConnectorCatalogEntry[]) => React.ReactNode;
}) {
  let catalog: ConnectorCatalogEntry[];
  let catalogError: ConnectorFetchError | null = initialCatalogError ?? null;
  if (initialCatalog !== undefined) {
    catalog = initialCatalog;
  } else {
    const token = await requireCredential();
    try {
      catalog = await getConnectorCatalog(workspaceId, token);
    } catch (error) {
      catalog = [];
      catalogError = error instanceof ApiError
        ? { code: error.code, status: error.status }
        : { code: "UZ-UNKNOWN", status: null };
    }
  }
  const hosted = catalog.filter(entry => entry.id.endsWith("-mcp"));
  return <><IntegrationsConnectors workspaceId={workspaceId} catalog={catalog.filter(entry => !entry.id.endsWith("-mcp"))} catalogError={catalogError} />{mcp?.(hosted)}</>;
}
