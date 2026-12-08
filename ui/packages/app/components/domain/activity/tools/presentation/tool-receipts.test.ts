import { expect, it } from "vitest";
import { httpReceipt, sessionReceipt, scheduleReceipt } from "./tool-receipts";

const running = "Process running with session ID 67";

it("keeps the process output while moving its recorded session to the receipt", () => {
  expect(sessionReceipt({status: "succeeded", outputHead: `Starting\n${running}`, outputLineCount: 2})).toEqual({
    id: "67", output: {status: "succeeded", outputHead: "Starting", outputLineCount: 1},
  });
  expect(sessionReceipt({status: "succeeded", outputHead: "Starting", outputTail: `Still working\n${running}`})).toEqual({
    id: "67", output: {status: "succeeded", outputHead: "Starting", outputTail: "Still working", outputLineCount: undefined},
  });
  expect(sessionReceipt({status: "succeeded", outputHead: running, outputLineCount: 0})?.output.outputLineCount).toBe(0);
});

it("never claims a process is open from an arbitrary line or a command exit", () => {
  expect(sessionReceipt(undefined)).toBeUndefined();
  expect(sessionReceipt({status: "failed", outputHead: running})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded", outputHead: running, exitCode: 0})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded", outputHead: `${running}\nAnother line`})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded"})).toBeUndefined();
});

it("prefers the actual HTTP status receipt over a repeated status line in the output", () => {
  expect(httpReceipt({outputHead: "[upstream_status] Status: 403 Forbidden\n\nResponse Body:\nDenied", outputLineCount: 4})).toEqual({
    status: "HTTP 403", output: {outputHead: "\nResponse Body:\nDenied", outputLineCount: 3},
  });
  expect(httpReceipt({outputHead: "anonymous\nStatus: 200", outputLineCount: 2})).toBeUndefined();
  expect(httpReceipt({})).toBeUndefined();
  expect(httpReceipt(undefined)).toBeUndefined();
});

it("preserves unrecognized and clipped schedule output as literal evidence", () => {
  for (const outputHead of ["{bad", "{}"]) expect(scheduleReceipt("cron_add", {status: "succeeded", outputHead})).toBeUndefined();
  expect(scheduleReceipt("cron_update", {status: "failed", outputHead: "{}"})).toBeUndefined();
});
