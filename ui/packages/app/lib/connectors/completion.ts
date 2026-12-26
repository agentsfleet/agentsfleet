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
const RETURN_PATH_PATTERN = /^\/settings\/apps$/;

export function connectorReturnPath(value: string | string[] | undefined): string | null {
  return typeof value === "string" && RETURN_PATH_PATTERN.test(value) ? value : null;
}

export function connectorFailureCopy(reason: string | string[] | undefined) {
  return typeof reason === "string" && Object.hasOwn(CONNECTOR_FAILURE_COPY, reason)
    ? CONNECTOR_FAILURE_COPY[reason as keyof typeof CONNECTOR_FAILURE_COPY]
    : CONNECTOR_FAILURE_COPY.unavailable;
}
