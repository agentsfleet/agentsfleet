import { PageHeader, PageLayout, PageTitle } from "@agentsfleet/design-system";
import { requireCredential } from "@/lib/auth/credential";
import { connectorLabels } from "@/lib/connectors/labels";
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
    // Deletion also recognizes legacy connector grants by name, regardless of kind.
    secretsRead.then(({secrets}) => secrets.some(secret =>
      secret.kind === SECRET_KIND.connection || connectorLabels.has(secret.name))
      ? getConnectorCatalogCached(workspaceId, token).catch(() => [])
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

        <SecretsList
            workspaceId={workspaceId}
            secrets={secrets}
            protectedSecretName={protectedSecretName}
            connections={connections}
        />
    </PageLayout>
  );
}
