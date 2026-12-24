import { EmptyState } from "@agentsfleet/design-system";
import { PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { RetryConnectors } from "./IntegrationsConnectors";

// The code and status a failed catalog read carried. `status` is null when the
// failure had no HTTP answer, and then no status is shown.
export type ConnectorFetchError = { code: string; status: number | null };

/**
 * The registry always lists its native apps, so an empty list means the read
 * failed. Rendered on the server: the browser loads only the retry button.
 */
export function ConnectorsUnavailable({ error }: { error: ConnectorFetchError | null }) {
  const detail = error ? ` (${error.code}${error.status === null ? "" : ` · ${error.status}`})` : "";
  return <EmptyState
    data-testid="connectors-empty"
    icon={<PlugsConnectedIcon size={32} />}
    title="Couldn't load connectors"
    description={`Something went wrong fetching the connector list${detail} — refresh to try again.`}
    action={<RetryConnectors />}
  />;
}
