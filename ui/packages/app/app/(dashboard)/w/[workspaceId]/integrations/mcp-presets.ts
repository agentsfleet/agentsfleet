import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpSettings } from "@/lib/api/mcp-servers";

export function tokenPresets(hosted: readonly ConnectorCatalogEntry[]) {
  return hosted.flatMap(({display_name: name, id, mcp}) => mcp?.token && !mcp.retired
    ? [{id, name, url: mcp.resource, keywords: mcp.keywords, ...mcp.token}] : []);
}

export type Preset = ReturnType<typeof tokenPresets>[number];

export function presetSettings(preset: Preset): McpSettings {
  return {display_name: preset.name, endpoint_url: preset.url, enabled: false,
    auth_kind: preset.header ? "header_secret" : "bearer_secret", auth_header: preset.header ?? null, secret_name: null};
}
