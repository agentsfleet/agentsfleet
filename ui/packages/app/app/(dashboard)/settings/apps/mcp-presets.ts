import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpSettings } from "@/lib/api/mcp-servers";

export function tokenPresets(hosted: readonly ConnectorCatalogEntry[]) {
  return hosted.flatMap(({display_name: name, id, retired, mcp}) => mcp?.token && !retired
    ? [{id, name, url: mcp.resource, ...mcp.token}] : []);
}

export type Preset = ReturnType<typeof tokenPresets>[number];

export type McpFormSettings = Omit<McpSettings, "token">;

export function presetSettings(preset: Preset): McpFormSettings {
  return {
    display_name: preset.name,
    endpoint_url: preset.url,
    enabled: true,
    auth_kind: preset.header ? "header_secret" : "bearer_secret",
    auth_header: preset.header ?? null,
  };
}
