import { EmptyState, PageHeader, PageLayout, PageTitle } from "@agentsfleet/design-system";
import { KeyIcon } from "@phosphor-icons/react/ssr";
import { requireCredential } from "@/lib/auth/credential";
import { SECRET_KIND } from "@/lib/api/secrets-types";
import { PROVIDER_MODE } from "@/lib/types";
import { getConnectorCatalogCached, getTenantProviderCached, listSecretsCached } from "./lib/reads";
import SecretsList from "./components/SecretsList";
import AddSecretDialog from "./components/AddSecretDialog";
import { SECRETS_PAGE_TITLE } from "./copy";
import { SecretsDescription } from "./components/SecretsDescription";

export const dynamic = "force-dynamic";

export default async function SecretsPage({
  params,
}: {
  params: Promise<{ workspaceId: string }>;
}) {
  const { workspaceId } = await params;
  const token = await requireCredential();

  const secretsRead = listSecretsCached(workspaceId, token);
  const [{secrets}, providerResult, catalog] = await Promise.all([
    secretsRead,
    getTenantProviderCached(token),
    // The catalogue only names a connection's app, so it is read when there is one.
    secretsRead.then(({secrets}) => secrets.some(secret => secret.kind === SECRET_KIND.connection)
      ? getConnectorCatalogCached(token, workspaceId).catch(() => [])
      : []),
  ]);
  // The secret backing the active self-managed provider can't be deleted from
  // here — deleting it would strand the workspace's live model setup.
  const protectedSecretName =
    providerResult.mode === PROVIDER_MODE.self_managed
        ? providerResult.secret_ref
        : null;
  // A connected connector's grant secret is named for its catalog id, and
  // deleting that secret disconnects it — so the dialog must say so.
  const connections = Object.fromEntries(
    catalog.filter((entry) => entry.connected).map((entry) => [entry.id, entry.display_name]),
  );

  return (
    <PageLayout className="gap-2xl">
      <PageHeader description={<SecretsDescription />} actions={<AddSecretDialog workspaceId={workspaceId} />}>
        <PageTitle>{SECRETS_PAGE_TITLE}</PageTitle>
      </PageHeader>

      {/* Only the server says there are no secrets. The list hides a row it is
          deleting before the answer arrives, and shows an empty table until then. */}
      {secrets.length === 0 ? <EmptyState
        icon={<KeyIcon size={28} />}
        title="Keep your credentials in one place"
        description="Create a secret for the services your fleets need. Saved values are encrypted and stay hidden; you can replace them whenever needed."
      /> : <SecretsList
        workspaceId={workspaceId}
        secrets={secrets}
        protectedSecretName={protectedSecretName}
        connections={connections}
      />}
    </PageLayout>
  );
}
