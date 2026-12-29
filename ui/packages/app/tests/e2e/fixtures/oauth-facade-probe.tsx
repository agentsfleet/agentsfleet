import { useState } from "react";
import { Button } from "@agentsfleet/design-system";
import OAuthLayout from "@/app/oauth/layout";
import { OAuthApproval, OAuthShell, OAuthTerminalResult } from "@/app/oauth/OAuthShell";

const scopes = ["openid", "profile", "email", "offline_access"].map(scope => ({scope, description: null}));

export function OAuthFacadeFixture({ kind }: {kind: string | null}) {
  const device = kind === "device";
  const app = kind === "metadata" || kind === "unknown";
  const identity = kind === "metadata" ? "Identified by client.example.test"
    : kind === "unknown" ? "This app chose its own name. We have not checked it." : null;
  const fleetScopes = ["fleet:read", "fleet:write"].map(scope => ({scope, description: null}));
  const [result, setResult] = useState<"approved" | "denied" | null>(null);
  if (result) return <OAuthTerminalResult status={result} />;
  return <OAuthLayout><OAuthShell>
    <OAuthApproval applicationName={app ? "Example" : "agentsfleet CLI"} identity={identity} userEmail="release-verification@example.com" scopes={app ? fleetScopes : scopes}
      verification={device ? {kind: "device", code: "ABCD-EFGH"} : {kind: "callback", address: app ? "https://client.example.test/callback" : null}}>
      <Button variant="outline" onClick={() => setResult("denied")}>Deny</Button>
      <Button onClick={() => setResult("approved")}>Allow</Button>
    </OAuthApproval>
  </OAuthShell></OAuthLayout>;
}
