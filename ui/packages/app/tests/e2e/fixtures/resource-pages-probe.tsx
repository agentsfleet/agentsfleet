import { appCatalogue, hostedCatalogue } from "@/tests/helpers/hosted-catalogue";
import { visualSecretName } from "./visual-fixture-data";
import type { ReactNode } from "react";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { useState } from "react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { PathnameContext, SearchParamsContext } from "next/dist/shared/lib/hooks-client-context.shared-runtime";
import { Button, PageHeader, PageLayout, PageTitle, TooltipProvider } from "@agentsfleet/design-system";
import { ShellFrame } from "@/components/layout/ShellFrame";
import { NewFleetChat } from "@/components/domain/fleet/NewFleetChat";
import { UsageLayout } from "@/app/(dashboard)/settings/billing/components/UsageLayout";
import SecretsList from "@/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsList";
import AddSecretDialog from "@/app/(dashboard)/w/[workspaceId]/secrets/components/AddSecretDialog";
import { SecretsDescription } from "@/app/(dashboard)/w/[workspaceId]/secrets/components/SecretsDescription";
import IntegrationsConnectors from "@/app/(dashboard)/w/[workspaceId]/integrations/components/IntegrationsConnectors";
import { ConnectorsUnavailable } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/ConnectorsUnavailable";
import ConnectedAppsLayout from "@/app/(dashboard)/w/[workspaceId]/integrations/layout";
import { McpServersSection } from "@/app/(dashboard)/w/[workspaceId]/integrations/components/McpServersSection";
import type { McpServer } from "@/lib/api/mcp-servers";
import { sampleMcpServer } from "./mcp-browser-actions";
import { BillingReportView } from "@/app/(dashboard)/settings/billing/components/BillingReportView";
import { ModelLabelsProvider } from "@/components/domain/models/ModelLabels";
import { BILLING_MODEL, BILLING_MODEL_NAME, billingReport } from "@/tests/helpers/billing-report";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";
import {VisualLifecycleNotice} from "./visual-lifecycle-notice";
import { WORKSPACE } from "@/tests/helpers/fleet-fixtures";

const router = {bfcacheId: "resource-pages-review", back() {}, forward() {}, refresh() {}, push() {},
  replace(href: string) {window.history.replaceState(window.history.state, "", href);}, async prefetch() {}};
const PAGES = [
  {key: "usage", path: "/settings/billing", label: "Usage"},
  {key: "secrets", path: `/w/${WORKSPACE}/secrets`, label: "Secrets"},
  {key: "integrations", path: `/w/${WORKSPACE}/integrations`, label: "Apps & tools"},
  {key: "new", path: `/w/${WORKSPACE}/fleets/new`, label: "New fleet"},
] as const;
const published = (id: string, state: Pick<ConnectorCatalogEntry, "connected" | "label">) =>
  appCatalogue.filter(app => app.id === id).map(app => ({...app, ...state}));
const CONNECTORS: ConnectorCatalogEntry[] = [
  ...published("github", {connected: true, label: "Release workspace"}),
  ...published("slack", {connected: false, label: null}),
];

const DIRECTORY: ConnectorCatalogEntry[] = [
  ...Object.entries({github: "agentsfleet", slack: "agentsfleet", zoho: "https://www.zohoapis.com", jira: "agentsfleet", linear: "Linear", pushover: null})
    .flatMap(([id, label]) => published(id, {connected: true, label})),
  // Made-up apps bring the list to a length worth filtering.
  ...["X", "LinkedIn", "Reddit", "Bluesky", "Telegram"].map(name => ({
    id: name.toLowerCase(), display_name: name, description: "Sample app", keywords: [], retired: false,
    configured: true, connected: false, label: null,
  })),
];

/** Production components and page composition; explicit samples, no live writes. */
export function ResourcePagesFixture() {
  const [selected, setSelected] = useState<typeof PAGES[number]>(() => PAGES.find(page => page.key === new URLSearchParams(location.search).get("resource")) ?? PAGES[0]);
  const workspaces = [{id: WORKSPACE, name: "Release workspace", created_at: "2026-01-01T00:00:00Z", ...OWN_ACCOUNT}];
  return <AppRouterContext value={router}><PathnameContext value={selected.path}><SearchParamsContext value={new URLSearchParams()}><TooltipProvider>
    <style>{".app-shell{top:46px;height:calc(100dvh - 46px)}"}</style>
    <div data-review-pages className="fixed inset-x-0 top-0 z-50 flex h-11.5 items-center gap-sm overflow-x-auto whitespace-nowrap bg-surface-deep px-lg [&>button]:shrink-0">
      <span className="mr-auto text-eyebrow text-muted-foreground">Component review · Sample data · No live writes</span>
      {PAGES.map(page => <Button key={page.key} size="sm" variant="ghost" onClick={() => setSelected(page)}>{page.label}</Button>)}
    </div>
    <ShellFrame workspaces={workspaces}>{new URLSearchParams(location.search).get("notice") === "deleted" ? <VisualLifecycleNotice outcome="deleted" /> : null}<ResourcePage kind={selected.key} /></ShellFrame>
  </TooltipProvider></SearchParamsContext></PathnameContext></AppRouterContext>;
}

function ResourcePage({kind}: {kind: typeof PAGES[number]["key"]}) {
  if (kind === "new") return <PageLayout fullHeight className="flex min-h-0 flex-1 flex-col"><NewFleetChat workspace={WORKSPACE} /></PageLayout>;
  if (kind === "usage") return <ModelLabelsProvider labels={{[BILLING_MODEL]: BILLING_MODEL_NAME}}><UsageLayout>
    <BillingReportView report={billingReport({from_at: "2026-11-01T00:00:00Z", through_at: "2026-11-12T11:44:00Z"})} />
  </UsageLayout></ModelLabelsProvider>;
  if (kind === "integrations") return <ConnectedAppsFixture />;
  return <Resource title="Secrets" description={<SecretsDescription />} actions={<AddSecretDialog workspaceId={WORKSPACE} />}>
    <SecretsList workspaceId={WORKSPACE} secrets={[{name: visualSecretName(), kind: "custom_secret", created_at: "2026-11-11T10:00:00Z"}]} />
  </Resource>;
}

function ConnectedAppsFixture() {
  const query = new URLSearchParams(location.search);
  const catalogue = query.get("catalogue");
  const [servers, setServers] = useState<McpServer[] | null>(() => {
    if (query.get("mcp") === "unavailable") return null;
    if (query.get("hosted") === "connected") return [sampleMcpServer, {...sampleMcpServer,
      id: "0199a801-1000-7000-8000-000000000016", slug: "notion-mcp", display_name: "Notion", auth_kind: "bearer_secret", secret_name: "notion-mcp", enabled: true}];
    return query.get("mcp") === "empty" ? [] : [sampleMcpServer];
  });
  const hosted: ConnectorCatalogEntry[] = query.has("hosted") || query.has("mockMcpToken")
    ? hostedCatalogue.map(entry => ({...entry, connected: entry.id === "notion-mcp" && query.get("hosted") === "connected"})) : [];
  const native = catalogue === "full" ? appCatalogue.filter(entry => !entry.mcp).map(entry => ({
    ...entry,
    display_name: entry.id === "jira" ? "Jira Service Management for Customer Operations" : entry.display_name,
    description: entry.id === "jira" ? "Follow issues across regional support teams and answer questions in long-running customer handoffs." : entry.description,
    connected: entry.id === "github" || entry.id === "linear",
    label: entry.id === "github" ? "Release workspace" : null,
    retired: entry.id === "linear",
    configured: entry.id !== "jira" && entry.id !== "linear",
  })) : catalogue === "empty" || catalogue === "unavailable" ? [] : query.has("directory") ? DIRECTORY : CONNECTORS;
  const refresh = () => {
    if (query.has("mcpTransport")) {
      void fetch(`/fixture/mcp/${WORKSPACE}`).then(response => response.json()).then(setServers);
    }
  };
  return <ConnectedAppsLayout><div className="grid gap-xl">
    <IntegrationsConnectors workspaceId={WORKSPACE} catalog={native} unavailable={catalogue === "unavailable"
      ? <ConnectorsUnavailable error={{code: "UZ-TEST-001", status: 503}} /> : undefined} />
    <AppRouterContext value={{...router, refresh}}>
      <McpServersSection workspace={WORKSPACE} servers={servers} hosted={hosted} />
    </AppRouterContext>
  </div></ConnectedAppsLayout>;
}

function Resource({title, description, children, actions}: {title: string; description?: ReactNode; children: ReactNode; actions?: ReactNode}) {
  return <PageLayout className="gap-2xl"><PageHeader description={description} actions={actions}><PageTitle>{title}</PageTitle></PageHeader>{children}</PageLayout>;
}

