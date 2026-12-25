import { previousReportingMonthEnd } from "@agentsfleet/design-system";

type Month = {value: string; instant: string; through?: string};

/**
 * Every month from the account's first to this one, newest first, and the
 * month on screen when a link names an earlier one. Reporting months follow the
 * API calendar; labels never regroup monetary buckets.
 */
export function reportingMonths(now: Date, from: string, since = from): Month[] {
  const current = monthIndex(now.toISOString());
  const first = Math.min(monthIndex(since), monthIndex(from), current);
  return Array.from({length: current - first + 1}, (_, index) => monthChoice(current - index, current));
}

function monthIndex(value: string): number {
  return Number(value.slice(0, 4)) * 12 + Number(value.slice(5, 7)) - 1;
}

function monthValue(serial: number): string {
  return `${String(Math.floor(serial / 12)).padStart(4, "0")}-${String(serial % 12 + 1).padStart(2, "0")}`;
}

function monthChoice(serial: number, current: number): Month {
  const value = monthValue(serial);
  return {value, instant: `${value}-15T12:00:00Z`, ...(serial === current ? {} : {
    through: previousReportingMonthEnd(`${monthValue(serial + 1)}-15T12:00:00Z`),
  })};
}
