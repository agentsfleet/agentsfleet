import Link from "next/link";
import { Button, Card, CardDescription, CardFooter, CardHeader, PageTitle } from "@agentsfleet/design-system";
import { connectorFailureCopy, connectorReturnPath } from "@/lib/connectors/completion";

export const dynamic = "force-dynamic";

// Outside the dashboard group so a failed callback can explain itself without
// waiting for billing, invites or connector status. No provider query is echoed.
export default async function ConnectorCompletionPage({ searchParams }: {
  searchParams: Promise<{ reason?: string; return_to?: string }>;
}) {
  const query = await searchParams;
  const destination = connectorReturnPath(query.return_to);
  return (
    <main aria-labelledby="connection-title" className="grid min-h-dvh place-items-center px-xl py-3xl">
      <Card className="w-full max-w-auth-card">
        <CardHeader>
          <PageTitle id="connection-title">Connection could not finish</PageTitle>
          <CardDescription><output>{connectorFailureCopy(query.reason)}</output></CardDescription>
        </CardHeader>
        <CardFooter><Button asChild><Link href={destination ?? "/"}>{destination ? "Back to Connect apps" : "Back to dashboard"}</Link></Button></CardFooter>
      </Card>
    </main>
  );
}
