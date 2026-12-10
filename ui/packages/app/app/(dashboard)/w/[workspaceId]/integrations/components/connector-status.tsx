import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog, type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import IntegrationsConnectors, { type ConnectorFetchError } from "./IntegrationsConnectors";

// One workspace-scoped response supplies the cards, status and connection labels.
export async function ConnectorStatus({ workspaceId, mcp }: { workspaceId: string; mcp?: (hosted: ConnectorCatalogEntry[]) => React.ReactNode }) {
  const token = await requireCredential();
  let catalog: ConnectorCatalogEntry[];
  let catalogError: ConnectorFetchError | null = null;
  try {
    catalog = await getConnectorCatalog(workspaceId, token);
  } catch (error) {
    catalog = [];
    catalogError = error instanceof ApiError
      ? { code: error.code, status: error.status }
      : { code: "UZ-UNKNOWN", status: null };
  }
  const hosted = catalog.filter(entry => entry.id.endsWith("-mcp"));
  return <><IntegrationsConnectors workspaceId={workspaceId} catalog={catalog.filter(entry => !entry.id.endsWith("-mcp"))} catalogError={catalogError} />
    {mcp?.(hosted)}</>;
}
