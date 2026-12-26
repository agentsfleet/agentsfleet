import { z } from "zod";

// A return hint chooses navigation only. The backend still authorizes the
// workspace from signed state; neither this cookie nor the query grants access.
export const CONNECTOR_RETURN_COOKIE = "connector_return_";
export const CONNECTOR_COMPLETION_PATH = "/connectors/complete";
export const CONNECTOR_FAILURE_COPY = {
  denied: {
    title: "App access wasn’t granted",
    description: "To connect the app, start again from Apps & tools and approve access when prompted.",
  },
  session: {
    title: "Sign in to connect the app",
    description: "Your session ended. Sign in again, then start a new connection in Apps & tools.",
  },
  expired: {
    title: "Connection link is no longer valid",
    description: "Start a new connection from Apps & tools to get a fresh link.",
  },
  unavailable: {
    title: "Couldn’t confirm the connection",
    description: "Check the app’s status in Apps & tools. If it’s disconnected, start a new connection.",
  },
} as const;

export const APPS_SETTINGS_PATH = "/settings/apps";
const UUID_V7_SCHEMA = z.uuidv7();
const RETURN_PATH_PATTERN = /^\/settings\/apps(?:\?workspace_id=([0-9a-f-]+))?$/i;

export function appsSettingsHref(workspace?: string | null, hash?: string): string {
  const query = workspace && UUID_V7_SCHEMA.safeParse(workspace).success
    ? `?workspace_id=${encodeURIComponent(workspace)}`
    : "";
  return `${APPS_SETTINGS_PATH}${query}${hash ? `#${encodeURIComponent(hash)}` : ""}`;
}

export function connectorReturnPath(value: string | string[] | undefined): string | null {
  if (typeof value !== "string") return null;
  const match = RETURN_PATH_PATTERN.exec(value);
  if (!match) return null;
  const workspaceId = match[1];
  if (workspaceId !== undefined && !UUID_V7_SCHEMA.safeParse(workspaceId).success) return null;
  return value;
}

export function connectorFailureCopy(reason: string | string[] | undefined) {
  return typeof reason === "string" && Object.hasOwn(CONNECTOR_FAILURE_COPY, reason)
    ? CONNECTOR_FAILURE_COPY[reason as keyof typeof CONNECTOR_FAILURE_COPY]
    : CONNECTOR_FAILURE_COPY.unavailable;
}
