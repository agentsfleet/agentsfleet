"use client";

import { startTransition, useCallback, useEffect, useId } from "react";
import { useRouter } from "next/navigation";
import { Button, PageLayout, PageTitle, Section } from "@agentsfleet/design-system";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { RetryCountdownRing } from "./RetryCountdownRing";
import { RETRY_DELAYS_MS, useErrorRetry } from "./use-error-retry";

// Dashboard error boundary. A transient failure loading a dashboard surface
// (e.g. the workspace list on the entry redirect) renders an honest retry state
// rather than a misleading empty/create-first screen or a blank page. `reset`
// re-renders the segment, re-running the failed server work.
//
// Two things it does beyond rendering that state:
//
//   1. It RETRIES on its own. The copy calls the failure transient, so waiting
//      for a click before acting on that is a claim the product declines to
//      back. `useErrorRetry` owns the ladder and the backoff.
//   2. It REPORTS. The boundary used to take `error` and drop it, so every
//      dashboard failure was invisible — no log, no count, no way to know a
//      route was broken for someone. Capturing a failure does not imply that
//      a support agent has already started investigating it.

const ERROR_TITLE_RETRYING = "Trying again";
const ERROR_TITLE_SLOW = "Still couldn’t open this page";
const ERROR_DESCRIPTION_RETRYING = "We couldn’t load this page. We’ll retry automatically.";
const ERROR_DESCRIPTION_SLOW = "We’ll keep trying while this page is open.";
const SUPPORT_NOTE = "If this continues, contact support.";
const RETRY_NOW_LABEL = "Retry now";

export default function DashboardError({
  error,
  reset,
}: {
  error: Error & { digest?: string };
  reset: () => void;
}) {
  const router = useRouter();
  const retryRoute = useCallback(() => {
    // Re-fetch the failed Server Component segment alongside resetting the
    // boundary; `reset()` alone replays the cached RSC error payload.
    startTransition(() => {
      router.refresh();
      reset();
    });
  }, [router, reset]);
  const retry = useErrorRetry(retryRoute);
  const { attempt, slow, secondsRemaining } = retry;
  const titleId = useId();
  useDashboardErrorReporting(error, attempt);

  return (
    <PageLayout className="dashboard-recovery-layout">
      <Section aria-labelledby={titleId} data-testid="dashboard-error"
        className="mx-auto block w-full max-w-lg overflow-hidden rounded-lg border border-border bg-card">
        <div className="dashboard-recovery-art" aria-hidden="true">
          <div className="dashboard-recovery-signal">
            <RetryCountdownRing progress={retry.progress} label={`${secondsRemaining}s`} />
          </div>
        </div>
        <div className="dashboard-recovery-body grid justify-items-start gap-sm p-xl sm:p-2xl">
          <PageTitle id={titleId}>{slow ? ERROR_TITLE_SLOW : ERROR_TITLE_RETRYING}</PageTitle>
          <p className="text-body-sm text-muted-foreground">{slow ? ERROR_DESCRIPTION_SLOW : ERROR_DESCRIPTION_RETRYING}</p>
          <output className="font-sans text-label text-info tabular-nums">
            {`Retrying in ${secondsRemaining}s · attempt ${attempt}`}
          </output>
          <Button type="button" className="mt-sm min-h-11" onClick={retry.retryNow} data-testid="dashboard-error-retry">
            {RETRY_NOW_LABEL}
          </Button>
          {slow && <p className="text-label text-muted-foreground">{SUPPORT_NOTE}</p>}
        </div>
      </Section>
    </PageLayout>
  );
}

function useDashboardErrorReporting(
  error: Error & { digest?: string },
  attempt: number,
): void {
  useEffect(() => {
    // One capture per failure, not per countdown tick. `attempt` is fixed for
    // the life of a mount (the ladder position is read once, in a useState
    // initializer), and a remounted boundary carries a NEW Error object — so
    // this fires exactly once per real failure. The last one counted is the
    // first at the slow pace: past it, an open page repeats one outage at least
    // every half minute, and each repeat says nothing new.
    if (attempt > RETRY_DELAYS_MS.length + 1) return;
    captureProductEvent(EVENTS.dashboard_error_shown, {
      error_name: error.name,
      digest: error.digest,
      // Reported 0-based, so a first failure reads as 0.
      attempt: attempt - 1,
    });
  }, [error, attempt]);
}
