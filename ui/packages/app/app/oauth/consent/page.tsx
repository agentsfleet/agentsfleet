"use client";

import { Suspense, useMemo } from "react";
import { useSearchParams } from "next/navigation";
import { useAuth, useClerk, useOAuthConsent, useUser } from "@clerk/nextjs";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  CardContent,
} from "@agentsfleet/design-system";
import { RouteLoading } from "@/components/layout/RouteLoading";
import {
  OAuthApproval,
  OAuthCard,
  OAuthNotice,
  OAuthShell,
  type OAuthScopeItem,
} from "../OAuthShell";

interface ConsentFormProps {
  readonly actionUrl: string;
  readonly applicationName: string;
  readonly identity: string | null;
  readonly userEmail: string | undefined;
  readonly redirectTarget: string | null;
  readonly scopes: readonly OAuthScopeItem[];
  readonly grantedScope: string;
  readonly forwardedParams: readonly (readonly [string, string])[];
}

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

export default function OAuthConsentPage() {
  return (
    <Suspense fallback={<RouteLoading fullScreen />}>
      <OAuthConsentContent />
    </Suspense>
  );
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
    return <OAuthNotice title="Authorization request incomplete" message="Missing OAuth client or redirect details — start again from the app you came from." />;
  }
  if (error) return <ConsentErrorView message={error.message || "Failed to load OAuth consent details."} />;
  if (isLoading || !data || !clerk.loaded) return <RouteLoading fullScreen />;

  const actionUrl = clerk.oauthApplication.buildConsentActionUrl({ clientId });
  if (!isSafeActionUrl(actionUrl)) {
    return <ConsentErrorView message="Invalid authorization consent target URL." />;
  }
  const grantedScope = data.scopes.map((item) => item.scope).join(" ") || requestedScope || DEFAULT_SCOPE;
  const scopes = data.scopes.length > 0 ? data.scopes : [...new Set(grantedScope.trim().split(/\s+/))]
    .filter(Boolean).map(scope => ({scope, description: null}));
  const callback = URL.parse(redirectUri);
  const redirectTarget = callback && LOOPBACK_HOSTS.has(callback.hostname) ? null : data.redirectDomain ?? redirectUri;
  return (
    <ConsentFormView
      actionUrl={actionUrl}
      applicationName={data.oauthApplicationName.trim() || "Unknown app"}
      identity={data.clientRegistration === "preregistered" ? null
        : data.clientRegistration === "metadata_document" && data.clientMetadataHost?.trim()
          ? `Identified by ${data.clientMetadataHost}`
          : "This app chose its own name. We have not checked it."}
      userEmail={user?.primaryEmailAddress?.emailAddress}
      redirectTarget={redirectTarget}
      scopes={scopes}
      grantedScope={grantedScope}
      forwardedParams={forwardedParams}
    />
  );
}

function ConsentFormView({ actionUrl, identity, applicationName, userEmail, redirectTarget, scopes, grantedScope, forwardedParams }: ConsentFormProps) {
  return (
    <OAuthShell>
      <form method="POST" action={actionUrl}>
        {forwardedParams.map(([key, value]) => (
          <input key={key} type="hidden" name={key} value={value} />
        ))}
        <input type="hidden" name="scope" value={grantedScope} />
        <OAuthApproval identity={identity} applicationName={applicationName} userEmail={userEmail} scopes={scopes}
          verification={{kind: "callback", address: redirectTarget}}>
          <Button type="submit" name="consented" value="false" variant="outline">Deny</Button>
          <Button type="submit" name="consented" value="true">Allow</Button>
        </OAuthApproval>
      </form>
    </OAuthShell>
  );
}

function ConsentErrorView({ message }: { readonly message: string }) {
  return (
    <OAuthShell>
      <OAuthCard title="Could not load authorization">
        <CardContent>
          <Alert variant="destructive">
            <AlertTitle>Authorization unavailable</AlertTitle>
            <AlertDescription>{message}</AlertDescription>
          </Alert>
        </CardContent>
      </OAuthCard>
    </OAuthShell>
  );
}

function isSafeActionUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || (parsed.protocol === "http:" && LOOPBACK_HOSTS.has(parsed.hostname));
  } catch {
    return false;
  }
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
