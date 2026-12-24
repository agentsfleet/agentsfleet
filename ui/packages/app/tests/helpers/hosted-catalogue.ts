import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import notion from "../../../../../connectors/notion-mcp.json";
import sentry from "../../../../../connectors/sentry-mcp.json";
import hubspot from "../../../../../connectors/hubspot-mcp.json";
import apollo from "../../../../../connectors/apollo-mcp.json";
import clay from "../../../../../connectors/clay-mcp.json";
import attio from "../../../../../connectors/attio-mcp.json";
import buffer from "../../../../../connectors/buffer-mcp.json";
import x from "../../../../../connectors/x-mcp.json";

// Project the public API shape only. Production reads this list from the daemon.
export const hostedCatalogue: ConnectorCatalogEntry[] = [notion, sentry, hubspot, apollo, clay, attio, buffer, x].map(
  ({id, name, resource, description, token, keywords, retired}) => ({
    id, display_name: name, configured: true, connected: false, label: null, archetype: "oauth2",
    mcp: {resource, description, token, keywords, retired},
  }),
);
