import { useState } from "react";
import { Button } from "@agentsfleet/design-system";
import { OAuthApproval, OAuthShell, OAuthTerminalResult } from "@/app/oauth/OAuthShell";

const scopes = ["openid", "profile", "email", "offline_access"].map(scope => ({scope, description: null}));

export function OAuthFacadeFixture({ device }: {device: boolean}) {
  const [result, setResult] = useState<"approved" | "denied" | null>(null);
  if (result) return <OAuthTerminalResult status={result} />;
  return <OAuthShell>
    <OAuthApproval applicationName="agentsfleet CLI" userEmail="release-verification@example.com" scopes={scopes}
      verification={device ? {kind: "device", code: "ABCD-EFGH"} : {kind: "callback", address: null}}>
      <Button variant="outline" onClick={() => setResult("denied")}>Deny</Button>
      <Button onClick={() => setResult("approved")}>Allow</Button>
    </OAuthApproval>
  </OAuthShell>;
}
