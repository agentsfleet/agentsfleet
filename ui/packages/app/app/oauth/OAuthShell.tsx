"use client";

import type { ReactNode } from "react";
import { useId } from "react";
import { BrowserIcon, TerminalWindowIcon } from "@phosphor-icons/react/ssr";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  BrandMark,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  PageTitle,
} from "@agentsfleet/design-system";

export interface OAuthScopeItem {
  readonly scope: string;
  readonly description: string | null;
}

export type OAuthVerification =
  | { readonly kind: "device"; readonly code: string }
  | { readonly kind: "callback"; readonly address: string | null };

const SCOPE_DESCRIPTIONS: ReadonlyMap<string, string> = new Map([
  ["openid", "Verify your identity"],
  ["profile", "Read your basic profile, including your display name"],
  ["email", "Read your email address and its verification status"],
  ["fleet:read", "See your fleets and their conversations"],
  ["fleet:write", "Send messages to your fleets as you. A fleet can act with the apps and secrets it already has"],
  ["offline_access", "Stay signed in until you disconnect"],
]);

export function OAuthShell({ children }: { readonly children: ReactNode }) {
  return (
    <main className="ph-no-capture ph-no-record grid min-h-dvh place-items-center bg-background px-lg py-xl sm:p-2xl">
      <div className="w-full max-w-md">{children}</div>
    </main>
  );
}

const focusNoticeHeading = (heading: HTMLHeadingElement | null) => heading?.focus();

export function OAuthCard({ title, description, focusTitle = false, connection = false, children }: {
  readonly title: string;
  readonly description?: ReactNode;
  readonly focusTitle?: boolean;
  readonly connection?: boolean;
  readonly children?: ReactNode;
}) {
  return (
    <Card className="p-lg sm:p-2xl">
      <CardHeader className="gap-md pb-lg">
        {connection && <OAuthConnectionArt />}
        <div className="mb-xs flex items-center justify-center gap-sm text-body-lg font-medium">
          <BrandMark className="size-7" />
          <span className="text-brand-wordmark">agentsfleet</span>
        </div>
        <PageTitle className="wrap-anywhere text-xl font-section leading-display-md tracking-normal" ref={focusTitle ? focusNoticeHeading : undefined} tabIndex={focusTitle ? -1 : undefined}>{title}</PageTitle>
        {description && <CardDescription className="wrap-anywhere">{description}</CardDescription>}
      </CardHeader>
      {children}
    </Card>
  );
}

function OAuthConnectionArt() {
  return <div className="cli-connection-art" data-testid="cli-connection-art" aria-hidden="true">
    <TerminalWindowIcon />
    <span className="cli-connection-link" />
    <span className="cli-connection-mascot" />
    <span className="cli-connection-link" />
    <BrowserIcon />
  </div>;
}

export function OAuthNotice({
  title,
  message,
  focusTitle,
  connection,
}: {
  readonly title: string;
  readonly message: string;
  readonly focusTitle?: boolean;
  readonly connection?: boolean;
}) {
  return (
    <OAuthShell>
      <OAuthCard title={title} description={message} focusTitle={focusTitle} connection={connection} />
    </OAuthShell>
  );
}

export function OAuthTerminalResult({ status }: {readonly status: "approved" | "denied"}) {
  return status === "approved"
    ? <OAuthNotice title="Authorization granted" message="Return to your terminal to continue. You can close this tab." focusTitle connection />
    : <OAuthNotice title="Authorization denied" message="You can close this tab and return to your terminal." focusTitle />;
}

export function OAuthApproval({ applicationName, identity, userEmail, scopes, verification, errorText, children }: {
  readonly applicationName: string;
  readonly identity?: string | null;
  readonly userEmail: string | undefined;
  readonly scopes: readonly OAuthScopeItem[];
  readonly verification: OAuthVerification;
  readonly errorText?: string | null;
  readonly children: ReactNode;
}) {
  return (
    <OAuthCard title={`Authorize ${applicationName}`} connection description={<>
      {identity && <span className="block font-medium text-foreground">{identity}</span>}
      {userEmail
      ? <span className="text-description leading-label">Signed in as <strong className="font-medium text-foreground">{userEmail}</strong></span>
      : "Continue only if you started this sign-in."}</>}>
      <CardContent className="space-y-lg">
        {verification.kind === "device" && (
          <div className="space-y-xs border-b border-border pb-lg">
            <p className="text-eyebrow font-medium leading-eyebrow text-muted-foreground">Device code</p>
            <code className="inline-block max-w-full overflow-x-auto whitespace-nowrap rounded-sm bg-muted px-sm py-xs font-mono text-body-lg tracking-wider">{verification.code}</code>
            <p className="text-body-sm text-muted-foreground">Make sure this matches the code in your terminal.</p>
          </div>
        )}
        <OAuthScopeList scopes={scopes} />
        {verification.kind === "callback" && (
          <div className="space-y-xs text-body-sm text-muted-foreground">
            {userEmail && <p>Continue only if you started this sign-in.</p>}
            <p>{verification.address ? "Access goes to this address." : "Access goes to a program on this computer."}</p>
            {verification.address && <code className="block wrap-anywhere font-mono text-foreground">{verification.address}</code>}
          </div>
        )}
        {errorText && <Alert variant="destructive">
          <AlertTitle>Verification failed</AlertTitle>
          <AlertDescription>{errorText}</AlertDescription>
        </Alert>}
      </CardContent>
      <CardFooter className="grid grid-cols-2 gap-sm pt-lg [&_button]:min-h-11">{children}</CardFooter>
    </OAuthCard>
  );
}

function OAuthScopeList({ scopes }: { readonly scopes: readonly OAuthScopeItem[] }) {
  const label = useId();
  // Clerk grants offline access even when the consent payload omits it.
  const displayed = [...scopes.filter(item => item.scope !== "offline_access"), {scope: "offline_access", description: null}];
  return (
    <section aria-labelledby={label} className="rounded-md border border-border bg-muted/30 px-md pt-md">
      <h2 id={label} className="text-eyebrow font-medium leading-eyebrow text-muted-foreground">Requested access</h2>
      <ul className="list-disc divide-y divide-border text-body-sm marker:text-transparent">
        {displayed.map(({scope, description}) => {
          const summary = SCOPE_DESCRIPTIONS.get(scope) ?? description;
          return <li key={scope} className="space-y-xs py-sm">
            <code className="block wrap-anywhere font-mono font-medium text-foreground">{scope}</code>
            {summary && <p className="wrap-anywhere text-muted-foreground">{summary}</p>}
          </li>;
        })}
      </ul>
    </section>
  );
}
