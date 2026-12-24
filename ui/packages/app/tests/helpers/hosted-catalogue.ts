import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import apps from "../../../../../playbooks/operations/apps/apps.json";

// Project the public API shape only. Production reads this list from the daemon.
export const appCatalogue: ConnectorCatalogEntry[] = apps.map(
  ({id, name, description, keywords, retired, resource, token}) => ({
    id, display_name: name, description, keywords, retired,
    configured: true, connected: false, label: null, archetype: "oauth2",
    ...(resource && {mcp: {resource, token}}),
  }),
);

/** The apps reached over an MCP server. */
export const hostedCatalogue = appCatalogue.filter(entry => entry.mcp);
