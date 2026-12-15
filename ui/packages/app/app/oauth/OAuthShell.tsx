"use client";

import type { ReactNode } from "react";
import {
  BrandMark,
  Card,
  CardDescription,
  CardHeader,
  PageTitle,
} from "@agentsfleet/design-system";

export interface OAuthScopeItem {
  readonly scope: string;
  readonly description: string | null;
}

export function OAuthShell({ children }: { readonly children: ReactNode }) {
  return (
    <main className="ph-no-capture ph-no-record min-h-screen flex items-center justify-center bg-background p-2xl">
      <div className="w-full max-w-md">{children}</div>
    </main>
  );
}

export function OAuthBrandHeader() {
  return (
    <div className="flex items-center justify-center gap-sm text-body-lg font-medium">
      <BrandMark className="size-7" />
      <span className="text-brand-wordmark">agentsfleet</span>
    </div>
  );
}

export function OAuthNotice({
  title,
  message,
}: {
  readonly title: string;
  readonly message: string;
}) {
  return (
    <OAuthShell>
      <Card>
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>{title}</PageTitle>
          <CardDescription>{message}</CardDescription>
        </CardHeader>
      </Card>
    </OAuthShell>
  );
}

export function OAuthScopeList({
  scopes,
}: {
  readonly scopes: readonly OAuthScopeItem[];
}) {
  if (scopes.length === 0) return null;
  return (
    <div className="space-y-xs rounded-md border border-border bg-muted/30 p-md">
      <p className="text-eyebrow font-medium text-muted-foreground">
        Requested access
      </p>
      <ul className="space-y-xs text-body-sm">
        {scopes.map((item) => (
          <li key={item.scope} className="flex flex-col">
            <span className="font-medium text-foreground">
              {item.description || item.scope}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
