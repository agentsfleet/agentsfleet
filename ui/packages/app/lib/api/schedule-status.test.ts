import { expect, it } from "vitest";
import { SCHEDULE } from "@/tests/helpers/fleet-fixtures";
import { nextFleetWakeup, scheduleStateText } from "./schedule-status";

it("finds the earliest wake-up among active scheduled rows only", () => {
  const later = {...SCHEDULE, schedule_id: "later", next_run_at: "2026-11-06T03:30:00Z"};
  const earlier = {...SCHEDULE, schedule_id: "earlier", next_run_at: "2026-11-04T03:30:00Z"};
  expect(nextFleetWakeup([later, earlier, later])).toBe(earlier.next_run_at);
  expect(nextFleetWakeup([SCHEDULE, later])).toBe(SCHEDULE.next_run_at);
  expect(nextFleetWakeup([{...SCHEDULE, status: "paused"}, {...SCHEDULE, run_state: "paused"}, {...SCHEDULE, next_run_at: null}])).toBeNull();
  expect(nextFleetWakeup([])).toBeNull();
});

it("formats every lifecycle status cleanly", () => {
  expect(scheduleStateText({status: "active"})).toBe("Active");
  expect(scheduleStateText({status: "paused"})).toBe("Paused");
  expect(scheduleStateText({status: "deleting"})).toBe("Removal requested");
  expect(scheduleStateText({status: "removed"})).toBe("Removed");
  expect(scheduleStateText({status: "expired"})).toBe("Expired without firing");
  expect(scheduleStateText({status: "other"})).toBe("Status unavailable");
});
