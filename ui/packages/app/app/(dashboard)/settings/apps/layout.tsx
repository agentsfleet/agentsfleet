import { AiSetup } from "@/components/ai-apps/AiSetup";
import type { ReactNode } from "react";
import { PageHeader, PageLayout, PageTitle } from "@agentsfleet/design-system";
import { ArrowDownIcon, MagnifyingGlassIcon, PencilSimpleIcon, PlusIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { ConnectionDirectory } from "./components/AppsCatalogSection";
import { CONNECT_APPS_COPY } from "./copy";

export default function ConnectedAppsLayout({ children }: { children: ReactNode }) {
  return (
    <PageLayout className="gap-2xl">
      <PageHeader description={CONNECT_APPS_COPY.description}>
        <PageTitle className="max-summary:text-heading">{CONNECT_APPS_COPY.title}</PageTitle>
      </PageHeader>
      <AiSetup inline />
      <ConnectionDirectory icons={{
        search: <MagnifyingGlassIcon size={16} className="pointer-events-none absolute left-lg top-1/2 -translate-y-1/2 text-text-dim" aria-hidden="true" />,
        jump: <ArrowDownIcon aria-hidden="true" />,
        add: <PlusIcon aria-hidden="true" />,
        edit: <PencilSimpleIcon aria-hidden="true" />,
        remove: <TrashIcon aria-hidden="true" />,
      }}>
        {children}
      </ConnectionDirectory>
    </PageLayout>
  );
}
