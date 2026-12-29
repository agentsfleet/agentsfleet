"use client";

import type { SetupSender } from "@/lib/analytics/setup-alert";
import { useEffect, useEffectEvent, useId, useRef, useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import { BrandMark, Button, DISCORD_URL, PageTitle, Section } from "@agentsfleet/design-system";
import { retryDelayMs } from "@/lib/streaming/fleet-stream-reconnect";
import { useSessionRefresh } from "@/lib/auth/client";

// Clerk writes the tenant claim after signup. A fresh session can see it
// before the normal session renewal, even when the first webhook was late.
export const ACCOUNT_SETUP_POLL_MS = 2_000;

// Five short checks cover the first webhook redelivery after five seconds.
const ACCOUNT_SETUP_REDELIVERY_MS = 10_000;

// not a limit: background retry pace matching AP04
export const ACCOUNT_SETUP_STEADY_POLL_MS = 30_000;

// limit: AP09
export const ACCOUNT_SETUP_SLOW_MS = 90_000;

// The page heading names the screen and never changes; the heading under it
// names what is happening now. The same words in both would have a screen
// reader announce the screen's title again as the state.
const TITLE = "Setting up your workspace";
const STATE_TITLE_WAITING = "Creating your account";
const STATE_TITLE_STALLED = "This is taking longer than usual";
const DESCRIPTION_WAITING = "We’ll open your workspace when it’s ready.";
const DESCRIPTION_STALLED = "We’ll keep checking and open your workspace automatically.";
const DESCRIPTION_REPORTED = "We’ve alerted support. We’ll email you when your workspace is ready.";
const RETRY_LABEL = "Check again";

export function AccountSetup() {
  const { refresh, signedInUserId } = useSessionRefresh();
  return <Setup key={signedInUserId} subject={signedInUserId} refresh={refresh} />;
}

function scheduleChecks(poll: () => void, onDeadline: () => void) {
  const started = Date.now();
  let timer: number;
  let background: number | undefined;
  function tick() {
    poll();
    const initial = Date.now() - started < ACCOUNT_SETUP_REDELIVERY_MS;
    timer = window.setTimeout(tick, initial ? ACCOUNT_SETUP_POLL_MS : ACCOUNT_SETUP_REDELIVERY_MS);
  }
  tick();
  const deadline = window.setTimeout(() => {
    onDeadline();
    window.clearTimeout(timer);
    background = window.setInterval(poll, ACCOUNT_SETUP_STEADY_POLL_MS);
  }, ACCOUNT_SETUP_SLOW_MS);
  return () => {
    window.clearTimeout(deadline);
    window.clearInterval(background);
    window.clearTimeout(timer);
  };
}

function useWorkspaceCheck(refresh: () => Promise<void>) {
  const router = useRouter();
  const [stalled, setStalled] = useState(false);
  const [navigating, startNavigation] = useTransition();
  const renewal = useRef<Promise<void> | null>(null);

  // A delayed Clerk request can span many ticks. Only its owner may act on
  // completion. Keep the deadline independent of both Clerk and navigation.
  async function check() {
    if (navigating) return;
    if (renewal.current) {
      // Clerk can renew the session independently. At the slower pace, check
      // the cookie that is available without queuing another Clerk waiter.
      if (stalled) startNavigation(() => router.refresh());
      return;
    }
    const request = refresh();
    renewal.current = request;
    await request;
    if (renewal.current !== request) return;
    renewal.current = null;
    startNavigation(() => router.refresh());
  }
  const poll = useEffectEvent(() => void check());

  useEffect(() => {
    const stop = scheduleChecks(poll, () => setStalled(true));
    return () => {
      renewal.current = null;
      stop();
    };
  }, []);

  function tryAgain() {
    // A hung SDK call cannot be cancelled. Reloading gives it a new session
    // reader instead of attaching another waiter to the same promise.
    if (renewal.current || navigating) {
      window.location.reload();
      return;
    }
    void check();
  }

  return {stalled, tryAgain};
}

function useSetupReport(subject: string | null) {
  const [reported, setReported] = useState(false);
  useEffect(() => {
    if (!subject) return;
    let stopped = false;
    let timer: number | undefined;
    let retries = 0;
    let send: SetupSender | undefined;
    // Healthy signups do not need the reporting client or its UUID generator.
    const attempt = async () => {
      if (!send) {
        const { setupAlert } = await import("@/lib/analytics/setup-alert");
        if (stopped) return "stop";
        send = setupAlert(subject, ACCOUNT_SETUP_SLOW_MS);
      }
      return send(AbortSignal.timeout(ACCOUNT_SETUP_STEADY_POLL_MS));
    };
    async function report() {
      const result = await attempt().catch(() => 0);
      if (stopped || result === "stop") return;
      if (result === "accepted") {
        setReported(true);
      } else {
        timer = window.setTimeout(() => void report(), Math.max(retryDelayMs(retries++), result));
      }
    }
    void report();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [subject]);

  return reported;
}

function Setup({subject, refresh}: {subject: string | null; refresh: () => Promise<void>}) {
  const titleId = useId();
  const {stalled, tryAgain} = useWorkspaceCheck(refresh);
  const reported = useSetupReport(stalled ? subject : null);

  return (
    <main className="entry-setup">
      <Section className="block" aria-labelledby={titleId}>
        <div className="setup-brand"><BrandMark />agentsfleet</div>
        {!stalled && (
          <div className="setup-sky" aria-hidden="true">
            <span className="setup-star" /><span className="setup-star" />
            <span className="setup-guffy" />
          </div>
        )}
        <div className="setup-message">
          <PageTitle id={titleId}>{TITLE}</PageTitle>
          <p aria-live="polite">{reported ? DESCRIPTION_REPORTED : stalled ? DESCRIPTION_STALLED : DESCRIPTION_WAITING}</p>
          <PageTitle as="h2">
            <output>{stalled ? STATE_TITLE_STALLED : STATE_TITLE_WAITING}</output>
          </PageTitle>
          {stalled && (
            <div className="flex items-center gap-lg">
              <Button type="button" onClick={tryAgain} data-testid="account-setup-retry">
                {RETRY_LABEL}
              </Button>
              <a className="text-label hover:underline" href={DISCORD_URL} target="_blank" rel="noopener noreferrer">Discord</a>
            </div>
          )}
        </div>
      </Section>
    </main>
  );
}
