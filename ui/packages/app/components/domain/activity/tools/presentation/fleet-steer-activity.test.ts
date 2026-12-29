import { expect, it } from "vitest";
import { CELL_STATE } from "../copy/tool-call-copy";
import { receiptActivity } from "./tool-call-activity";
import { TOOL_NAME } from "./tool-call-shape";

const SUCCESS = CELL_STATE.SUCCEEDED;

it.each([
  ["request", "Delivered to fleet B as event 1.", "Sent fleet message"],
  ["acknowledgment", "Acknowledgment only.", "Acknowledged without waking fleet"],
  ["result", "No new information. No message sent or run started.", "Skipped repeated exchange"],
  ["question", "Fleet B already has event 1.", "Handled fleet message"],
])("describes the actual %s receipt", (intent, outputHead, label) => {
  expect(receiptActivity(TOOL_NAME.FLEET_STEER, {intent}, SUCCESS, {status: SUCCESS, outputHead}).label).toBe(label);
});
