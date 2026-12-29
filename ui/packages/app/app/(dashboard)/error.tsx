"use client";

import type { RecoveryProps } from "./use-error-retry";
import { useId } from "react";
import { Button, DISCORD_URL, PageLayout, PageTitle, Section } from "@agentsfleet/design-system";
import { RetryCountdownRing } from "./RetryCountdownRing";
import { useErrorRetry } from "./use-error-retry";

const ERROR_TITLE_RETRYING = "Trying again";
const ERROR_TITLE_SLOW = "Still couldn’t open this page";
const ERROR_DESCRIPTION_RETRYING = "We couldn’t load this page. We’ll retry automatically.";
const ERROR_DESCRIPTION_SLOW = "We’ll keep trying while this page is open.";
const RETRY_NOW_LABEL = "Retry now";

export default function DashboardError({error, retry: retrySegment}: RecoveryProps) {
  const retry = useErrorRetry(retrySegment, error, "dashboard");
  const { slow, secondsRemaining } = retry;
  const checking = secondsRemaining === 0;
  const titleId = useId();

  return (
    <PageLayout className="dashboard-recovery-layout">
      <Section aria-labelledby={titleId} data-testid="dashboard-error"
        className="mx-auto block w-full max-w-lg overflow-hidden rounded-lg border border-border bg-card">
        <div className="dashboard-recovery-art" aria-hidden="true">
          <div className="dashboard-recovery-signal">
            <RetryCountdownRing progress={retry.progress} label={checking ? "…" : `${secondsRemaining}s`} />
          </div>
        </div>
        <div className="dashboard-recovery-body grid justify-items-start gap-sm p-xl sm:p-2xl">
          <PageTitle id={titleId}>{slow ? ERROR_TITLE_SLOW : ERROR_TITLE_RETRYING}</PageTitle>
          <p className="text-body-sm text-muted-foreground">{slow ? ERROR_DESCRIPTION_SLOW : ERROR_DESCRIPTION_RETRYING}</p>
          <output className="font-sans text-label text-info tabular-nums">
            {checking ? "Checking now…" : `Retrying in ${secondsRemaining}s · attempt ${retry.attempt}`}
          </output>
          <div className="flex items-center gap-lg">
            <Button type="button" className="mt-sm min-h-11" onClick={retry.retryNow} disabled={checking} data-testid="dashboard-error-retry">
              {RETRY_NOW_LABEL}
            </Button>
            {slow && <a className="text-label hover:underline" href={DISCORD_URL} target="_blank" rel="noopener noreferrer">Discord</a>}
          </div>
        </div>
      </Section>
    </PageLayout>
  );
}
