import { Suspense, type ReactNode } from "react";
import { SiteFooter } from "./SiteFooter";
import { SiteHeader } from "./SiteNavigation";

export function SiteLayout({
  waitlistUrl,
  children,
}: {
  waitlistUrl: string;
  children: ReactNode;
}) {
  return (
    <Suspense fallback={null}>
      <div className="flex min-h-svh flex-col bg-background font-sans text-body leading-body text-text antialiased [overflow-wrap:anywhere]">
        <a
          className="sr-only z-50 rounded-md bg-cta p-lg text-cta-foreground focus:not-sr-only focus:fixed focus:top-xl focus:left-xl"
          href="#main-content"
        >
          Skip to content
        </a>
        <SiteHeader waitlistUrl={waitlistUrl} />
        <main id="main-content" className="min-w-0 grow" tabIndex={-1}>
          {children}
        </main>
        <SiteFooter waitlistUrl={waitlistUrl} />
      </div>
    </Suspense>
  );
}
