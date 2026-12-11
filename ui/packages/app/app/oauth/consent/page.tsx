"use client";

import { Suspense, useMemo } from "react";
import { useSearchParams } from "next/navigation";
import { useAuth, useClerk, useOAuthConsent, useUser } from "@clerk/nextjs";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  PageTitle,
} from "@agentsfleet/design-system";
import { RouteLoading } from "@/components/layout/RouteLoading";
import {
  OAuthBrandHeader,
  OAuthNotice,
  OAuthScopeList,
  OAuthShell,
} from "../oauth-shell";

const ALLOWED_FORWARDED_PARAMS = new Set([
  "client_id",
  "redirect_uri",
  "response_type",
  "state",
  "nonce",
  "code_challenge",
  "code_challenge_method",
  "prompt",
  "login_hint",
  "resource",
]);
const DEFAULT_SCOPE = "openid";
const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"]);

function isSafeActionUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || (parsed.protocol === "http:" && LOOPBACK_HOSTS.has(parsed.hostname));
  } catch {
    return false;
  }
}

interface ConsentFormProps {
  readonly actionUrl: string;
  readonly applicationName: string;
  readonly userEmail: string | undefined;
  readonly redirectTarget: string;
  readonly scopes: readonly { readonly scope: string; readonly description: string | null }[];
  readonly grantedScope: string;
  readonly forwardedParams: readonly (readonly [string, string])[];
}

function ConsentErrorView({ message }: { readonly message: string }) {
  return (
    <OAuthShell>
      <Card>
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Could not load authorization</PageTitle>
        </CardHeader>
        <CardContent>
          <Alert variant="destructive">
            <AlertTitle>Authorization unavailable</AlertTitle>
            <AlertDescription>{message}</AlertDescription>
          </Alert>
        </CardContent>
      </Card>
    </OAuthShell>
  );
}

function ConsentFormView({ actionUrl, applicationName, userEmail, redirectTarget, scopes, grantedScope, forwardedParams }: ConsentFormProps) {
  return (
    <OAuthShell>
      <form method="POST" action={actionUrl}>
        {forwardedParams.map(([key, value]) => (
          <input key={key} type="hidden" name={key} value={value} />
        ))}
        <input type="hidden" name="scope" value={grantedScope} />
        <Card className="mx-auto max-w-auth-card">
          <CardHeader className="gap-md">
            <OAuthBrandHeader />
            <PageTitle>Authorize {applicationName}</PageTitle>
            <CardDescription>
              {userEmail ? `Signed in as ${userEmail}. Continue only if you started this sign-in.` : "Continue only if you started this sign-in."}
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-md">
            <OAuthScopeList scopes={scopes} />
            <p className="text-body-sm text-muted-foreground">
              Authorizing redirects back to <span className="font-mono text-foreground">{redirectTarget}</span>.
            </p>
          </CardContent>
          <CardFooter className="grid grid-cols-2 gap-sm">
            <Button type="submit" name="consented" value="false" variant="outline">Deny</Button>
            <Button type="submit" name="consented" value="true">Allow</Button>
          </CardFooter>
        </Card>
      </form>
    </OAuthShell>
  );
}

function buildForwardedParams(searchParams: URLSearchParams): [string, string][] {
  const seen = new Set<string>();
  const pairs: [string, string][] = [];
  for (const [key, value] of searchParams.entries()) {
    if (ALLOWED_FORWARDED_PARAMS.has(key) && !seen.has(key)) {
      seen.add(key);
      pairs.push([key, value]);
    }
  }
  return pairs;
}

function OAuthConsentContent() {
  const searchParams = useSearchParams();
  const { isLoaded, isSignedIn } = useAuth();
  const { user } = useUser();
  const clerk = useClerk();
  const clientId = searchParams.get("client_id") ?? "";
  const requestedScope = searchParams.get("scope") ?? undefined;
  const redirectUri = searchParams.get("redirect_uri") ?? "";
  const forwardedParams = useMemo(() => buildForwardedParams(searchParams), [searchParams]);
  const { data, isLoading, error } = useOAuthConsent({
    oauthClientId: clientId,
    scope: requestedScope,
    redirectUri: redirectUri || undefined,
    enabled: Boolean(isLoaded && isSignedIn && clientId && redirectUri),
  });

  if (!isLoaded) return <RouteLoading fullScreen />;
  if (!isSignedIn) {
    return <OAuthNotice title="Sign in to continue" message="You need to be signed in to authorize this application." />;
  }
  if (!clientId || !redirectUri) {
    return <OAuthNotice title="Authorization request incomplete" message="Missing OAuth client or redirect details — start over from your terminal." />;
  }
  if (error) return <ConsentErrorView message={error.message || "Failed to load OAuth consent details."} />;
  if (isLoading || !data || !clerk.loaded) return <RouteLoading fullScreen />;

  const actionUrl = clerk.oauthApplication.buildConsentActionUrl({ clientId });
  if (!isSafeActionUrl(actionUrl)) {
    return <ConsentErrorView message="Invalid authorization consent target URL." />;
  }
  const grantedScope = data.scopes.map((item) => item.scope).join(" ") || requestedScope || DEFAULT_SCOPE;
  return (
    <ConsentFormView
      actionUrl={actionUrl}
      applicationName={data.oauthApplicationName || "agentsfleet CLI"}
      userEmail={user?.primaryEmailAddress?.emailAddress}
      redirectTarget={data.redirectDomain ?? redirectUri}
      scopes={data.scopes}
      grantedScope={grantedScope}
      forwardedParams={forwardedParams}
    />
  );
}

export default function OAuthConsentPage() {
  return (
    <Suspense fallback={<RouteLoading fullScreen />}>
      <OAuthConsentContent />
    </Suspense>
  );
}
