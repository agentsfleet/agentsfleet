"use client";

import type { ReactNode } from "react";
import { useId, useState } from "react";
import {
  BrowserIcon,
  CaretDownIcon,
  ChatCircleTextIcon,
  ClockClockwiseIcon,
  EnvelopeSimpleIcon,
  FingerprintIcon,
  InfoIcon,
  KeyIcon,
  PaperPlaneTiltIcon,
  TerminalWindowIcon,
  UserIcon,
} from "@phosphor-icons/react/ssr";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  BrandMark,
  Button,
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

type Connection = "terminal" | "browser";

const PERMISSIONS: ReadonlyMap<string, {icon: typeof KeyIcon; text: string}> = new Map([
  ["openid", {icon: FingerprintIcon, text: "Confirm your identity"}],
  ["profile", {icon: UserIcon, text: "Read your basic profile, including your name"}],
  ["email", {icon: EnvelopeSimpleIcon, text: "See your email address and verification status"}],
  ["fleet:read", {icon: ChatCircleTextIcon, text: "See your fleets and their conversations"}],
  ["fleet:write", {icon: PaperPlaneTiltIcon, text: "Send messages to your fleets as you. A fleet can act with the apps and secrets it already has"}],
  ["offline_access", {icon: ClockClockwiseIcon, text: "Stay signed in until you disconnect"}],
]);

export function OAuthShell({ children }: { readonly children: ReactNode }) {
  return (
    <main className="ph-no-capture ph-no-record grid min-h-dvh place-items-center bg-background px-lg py-xl sm:p-2xl">
      <div className="w-full max-w-md">{children}</div>
    </main>
  );
}

const focusNoticeHeading = (heading: HTMLHeadingElement | null) => heading?.focus();

export function OAuthCard({ title, description, focusTitle = false, connection, children }: {
  readonly title: string;
  readonly description?: ReactNode;
  readonly focusTitle?: boolean;
  readonly connection?: Connection;
  readonly children?: ReactNode;
}) {
  return (
    <Card className="p-xl sm:p-2xl">
      <CardHeader className="gap-sm pb-xl text-center">
        {connection ? <OAuthConnectionArt kind={connection} /> : (
          <div className="mb-md flex items-center justify-center gap-sm text-body-lg font-medium">
            <BrandMark className="size-7" />
            <span className="text-brand-wordmark">agentsfleet</span>
          </div>
        )}
        <PageTitle className="wrap-anywhere text-xl font-section leading-display-md tracking-normal" ref={focusTitle ? focusNoticeHeading : undefined} tabIndex={focusTitle ? -1 : undefined}>{title}</PageTitle>
        {description && <CardDescription className="wrap-anywhere">{description}</CardDescription>}
      </CardHeader>
      {children}
    </Card>
  );
}

function OAuthConnectionArt({ kind }: { readonly kind: Connection }) {
  const AppIcon = kind === "browser" ? BrowserIcon : TerminalWindowIcon;
  return <div className="cli-connection-art mb-lg" data-testid="cli-connection-art" aria-hidden="true">
    <BrandMark />
    <span className="cli-connection-link" />
    <AppIcon />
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
  readonly connection?: Connection;
}) {
  return (
    <OAuthShell>
      <OAuthCard title={title} description={message} focusTitle={focusTitle} connection={connection} />
    </OAuthShell>
  );
}

export function OAuthTerminalResult({ status }: {readonly status: "approved" | "denied"}) {
  return status === "approved"
    ? <OAuthNotice title="Authorization granted" message="Return to your terminal to continue. You can close this tab." focusTitle connection="terminal" />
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
  const remote = verification.kind === "callback" && verification.address !== null;
  return (
    <OAuthCard title={`Authorize ${applicationName}`} connection={remote ? "browser" : "terminal"} description={<>
      {identity && <p className="mb-sm font-medium text-foreground">{identity}</p>}
      {userEmail && <p className="text-description leading-label">Signed in as <strong className="inline-block max-w-full font-medium text-foreground">{userEmail}</strong></p>}
    </>}>
      <CardContent className="space-y-xl">
        {verification.kind === "device" && (
          <div className="space-y-sm rounded-sm bg-muted/50 p-lg text-center">
            <p className="text-eyebrow font-medium leading-eyebrow text-muted-foreground">Device code</p>
            <code className="inline-block max-w-full overflow-x-auto whitespace-nowrap rounded-sm bg-muted px-sm py-xs font-mono text-body-lg tracking-wider">{verification.code}</code>
            <p className="text-body-sm text-muted-foreground">Make sure this matches the code in your terminal.</p>
          </div>
        )}
        <OAuthScopeList scopes={scopes} />
        {verification.kind === "callback" && (
          <div className="flex items-start gap-md rounded-sm bg-muted/60 p-lg text-body-sm text-muted-foreground">
            <InfoIcon aria-hidden="true" className="mt-xs shrink-0" size={16} />
            <div className="min-w-0 space-y-xs">
              <p>{verification.address ? "Access goes to this address." : "Access goes to a program on this computer."}</p>
              {verification.address && <code className="block wrap-anywhere font-mono text-eyebrow text-foreground">{verification.address}</code>}
              <p>If you didn’t start this sign-in, choose Deny.</p>
            </div>
          </div>
        )}
        {errorText && <Alert variant="destructive">
          <AlertTitle>Verification failed</AlertTitle>
          <AlertDescription>{errorText}</AlertDescription>
        </Alert>}
      </CardContent>
      <CardFooter className="grid grid-cols-2 gap-lg pt-xl [&_button]:min-h-11">{children}</CardFooter>
    </OAuthCard>
  );
}

function OAuthScopeList({ scopes }: { readonly scopes: readonly OAuthScopeItem[] }) {
  const label = useId();
  const list = useId();
  const [showScopes, setShowScopes] = useState(false);
  // Clerk grants offline access even when the consent payload omits it.
  const displayed = [...scopes.filter(item => item.scope !== "offline_access"), {scope: "offline_access", description: null}];
  return (
    <section aria-labelledby={label} className="border-t border-border pt-sm">
      <div className="flex items-center justify-between gap-sm">
        <h2 id={label} className="text-eyebrow font-medium leading-eyebrow text-muted-foreground">Requested access</h2>
        <Button type="button" variant="ghost" size="compact" aria-controls={list} aria-expanded={showScopes}
          className="min-h-11 gap-sm text-eyebrow font-medium text-pulse" onClick={() => setShowScopes(value => !value)}>
          {showScopes ? "Hide scopes" : "Show scopes"}
          <CaretDownIcon aria-hidden="true" size={14} className={showScopes ? "rotate-180" : undefined} />
        </Button>
      </div>
      <ul id={list} className="space-y-lg text-description leading-label">
        {displayed.map(({scope, description}) => {
          const permission = PERMISSIONS.get(scope);
          const Glyph = permission?.icon ?? KeyIcon;
          const summary = permission?.text ?? description;
          return <li key={scope} className="flex items-start gap-lg">
            <Glyph aria-hidden="true" size={18} className="mt-xs shrink-0 text-pulse" />
            <div className="min-w-0 wrap-anywhere">
              {summary && <p>{summary}</p>}
              <code hidden={Boolean(permission) && !showScopes} className="font-mono text-eyebrow text-muted-foreground">{scope}</code>
            </div>
          </li>;
        })}
      </ul>
    </section>
  );
}
