"use client";

import {useEffect, useState} from "react";
import {Button, Time, sameCalendarDay, nextLocalMidnight} from "@agentsfleet/design-system";
import type {Schedule} from "@/lib/api/schedule-types";
import {SCHEDULE_RUN_STATE} from "@/lib/api/schedule-types";
import {scheduleStateText} from "@/lib/api/schedule-status";

// setTimeout holds its delay in a signed 32-bit integer; a longer one fires at once.
// not a limit: the longest wait a browser timer holds; a longer one is set again
const MAX_TIMER_MS = 2_147_483_647;
const WAKEUP_PREFIX = "text-foreground @max-[8.75rem]:sr-only";

export function WakeupState({schedule, onRefresh}: {schedule: Schedule; onRefresh: () => void}) {
  if (schedule.status === "paused") return <span className="block truncate text-eyebrow leading-eyebrow text-muted-foreground">
    <span className={WAKEUP_PREFIX}>Wake-up · </span><span>{scheduleStateText(schedule)}</span>
  </span>;
  if (schedule.status !== "active") return <span className="text-eyebrow text-muted-foreground">{scheduleStateText(schedule)}</span>;
  if (schedule.run_state !== SCHEDULE_RUN_STATE.scheduled || !schedule.next_run_at)
    return <span className="text-eyebrow text-muted-foreground">Next wake-up unavailable.</span>;
  return <NextWakeup instant={schedule.next_run_at} onRefresh={onRefresh} />;
}

function NextWakeup({instant, onRefresh}: {instant: string; onRefresh: () => void}) {
  const [clock, setClock] = useState<number | null>(null);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    const check = () => {
      const now = Date.now();
      const remaining = Date.parse(instant) - now;
      setClock(now);
      if (remaining > 0) timer = setTimeout(check, Math.min(remaining, nextLocalMidnight(now) - now, MAX_TIMER_MS));
    };
    check();
    return () => clearTimeout(timer);
  }, [instant]);
  const elapsed = clock !== null && Date.parse(instant) <= clock;
  const today = clock !== null && sameCalendarDay(instant, new Date(clock));
  return elapsed ? <div className="text-eyebrow text-muted-foreground">
    <p>Next wake-up needs an update.</p><Button variant="link" size="eyebrow" onClick={onRefresh}>Refresh schedule</Button>
  </div> : <span className="block text-eyebrow leading-eyebrow text-foreground">
    <span className={today ? WAKEUP_PREFIX : "@max-[11.5rem]:sr-only"}>Next wake-up · </span>
    <Time value={instant} format={today ? "minute" : "compact"} tooltip />
  </span>;
}
