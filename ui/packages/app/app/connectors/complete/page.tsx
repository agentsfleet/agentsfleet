import Link from "next/link";
import { Button, Card, CardDescription, CardFooter, CardHeader, PageTitle } from "@agentsfleet/design-system";
import { CaretRightIcon, PlugsConnectedIcon, SquaresFourIcon } from "@phosphor-icons/react/ssr";
import { connectorFailureCopy, connectorReturnPath } from "@/lib/connectors/completion";

export const dynamic = "force-dynamic";

// Outside the dashboard group so a failed callback can explain itself without
// waiting for billing, invites or connector status. No provider query is echoed.
export default async function ConnectorCompletionPage({ searchParams }: {
  searchParams: Promise<{ reason?: string | string[]; return_to?: string | string[] }>;
}) {
  const { reason, return_to: returnTo } = await searchParams;
  const destination = connectorReturnPath(returnTo);
  const { title, description } = connectorFailureCopy(reason);
  return (
    <main aria-labelledby="connection-title" className="grid min-h-dvh place-items-center bg-background p-xl sm:p-2xl">
      <Card className="w-full max-w-auth-card overflow-hidden p-0">
        <div className="app-connection-art" aria-hidden="true">
          <div className="app-connection-diagram">
            <SquaresFourIcon className="app-connection-node" />
            <span className="app-connection-trace" />
            <PlugsConnectedIcon className="app-connection-node" />
          </div>
        </div>
        <CardHeader className="gap-md p-xl pb-0 sm:px-2xl sm:pt-2xl">
          <p className="text-label font-control leading-label text-muted-foreground">Apps &amp; tools</p>
          <PageTitle id="connection-title" className="text-xl font-section leading-display-md tracking-normal">{title}</PageTitle>
          <CardDescription className="text-label leading-label">{description}</CardDescription>
        </CardHeader>
        <CardFooter className="p-xl sm:p-2xl">
          <Button asChild className="min-h-11">
            <Link href={destination ?? "/"} prefetch={false}>
              {destination ? "Back to Apps & tools" : "Back to dashboard"}<CaretRightIcon size={16} aria-hidden="true" />
            </Link>
          </Button>
        </CardFooter>
      </Card>
    </main>
  );
}
