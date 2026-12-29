"use client";

import type {RecoveryProps} from "../(dashboard)/use-error-retry";
import {BrandMark, DISCORD_URL, PageTitle, Section} from "@agentsfleet/design-system";
import {ArrowUpRightIcon, CloudIcon} from "@phosphor-icons/react/ssr";
import {useErrorRetry} from "../(dashboard)/use-error-retry";

export default function EntryError({error, retry}: RecoveryProps) {
  const {secondsRemaining, progress, slow} = useErrorRetry(retry, error, "entry");
  return (
    <main className="entry-recovery">
      <Section className="block" data-testid="dashboard-error" aria-labelledby="entry-recovery-title">
        <div className="entry-brand"><BrandMark />agentsfleet</div>
        <div className="entry-art" aria-hidden="true">
          <div className="entry-signal">
            <svg viewBox="0 0 72 72" fill="none">
              <circle cx="36" cy="36" r="33" pathLength="1" strokeDasharray="1" strokeDashoffset={progress} />
            </svg>
            <CloudIcon size={28} />
          </div>
        </div>
        <div className="entry-message">
          <PageTitle id="entry-recovery-title">{slow ? "We’re still reconnecting" : "We’re reconnecting"}</PageTitle>
          <p>{slow
            ? "We’ll keep trying while this page is open. Your workspace will open when it’s available."
            : "Your workspace will open automatically when the connection returns."}</p>
          <output role="timer">{secondsRemaining === 0 ? "Checking now…" :
            `Checking again in ${secondsRemaining} ${secondsRemaining === 1 ? "second" : "seconds"}`}</output>
        </div>
      </Section>
      <div className="entry-links">
        {slow && <a href={DISCORD_URL} target="_blank" rel="noopener noreferrer">Discord <ArrowUpRightIcon size={16} aria-hidden="true" /></a>}
        <a href="/orbit.html" target="_blank" rel="noopener noreferrer" aria-label="Play Orbit (opens in a new tab)">
          Play Orbit <ArrowUpRightIcon size={16} aria-hidden="true" />
        </a>
      </div>
    </main>
  );
}
