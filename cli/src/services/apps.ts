export const APP_STATE = {
  connected: "connected",
  notConnected: "not_connected",
  reconnectRequired: "reconnect_required",
  unconfigured: "unconfigured",
} as const;

export type AppState = typeof APP_STATE[keyof typeof APP_STATE];

export interface AppCatalogEntry {
  readonly id?: string;
  readonly archetype?: string;
  readonly display_name?: string;
  readonly configured?: boolean;
  readonly connected?: boolean;
}

export interface AppSummary {
  readonly provider: string;
  readonly display_name: string;
  readonly archetype: string;
  readonly state: AppState;
  readonly hint?: string;
}

const nextAction = (provider: string, state: AppState): string | undefined => {
  switch (state) {
    case APP_STATE.unconfigured:
      return `Ask the platform administrator to configure the ${provider} App keys.`;
    case APP_STATE.notConnected:
      return `Connect ${provider} from Apps & tools (/settings/apps).`;
    case APP_STATE.reconnectRequired:
      return `Reconnect ${provider} from Apps & tools (/settings/apps).`;
    case APP_STATE.connected:
      return undefined;
  }
};

export const summarizeApp = (
  entry: AppCatalogEntry,
): AppSummary => {
  const provider = entry.id ?? "";
  // A retired app reads as unconfigured, and its existing connection still works.
  const state: AppState = entry.connected
    ? APP_STATE.connected
    : entry.configured
      ? APP_STATE.notConnected
      : APP_STATE.unconfigured;
  const hint = nextAction(provider, state);
  return {
    provider,
    display_name: entry.display_name ?? "",
    archetype: entry.archetype ?? "",
    state,
    ...(hint ? { hint } : {}),
  };
};

export const summarizeStatus = (
  entry: AppCatalogEntry,
  status: Readonly<Record<string, unknown>> | null,
): AppSummary & { readonly details: Readonly<Record<string, unknown>> } => {
  const base = summarizeApp(entry);
  if (base.state === APP_STATE.unconfigured) return { ...base, details: {} };
  const rawState = status?.status;
  const state: AppState = rawState === APP_STATE.connected
    ? APP_STATE.connected
    : rawState === APP_STATE.reconnectRequired
      ? APP_STATE.reconnectRequired
      : APP_STATE.notConnected;
  const hint = nextAction(base.provider, state);
  return {
    provider: base.provider,
    display_name: base.display_name,
    archetype: base.archetype,
    state,
    ...(hint ? { hint } : {}),
    details: status ?? {},
  };
};
