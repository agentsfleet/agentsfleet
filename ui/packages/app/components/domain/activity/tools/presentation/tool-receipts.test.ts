import { expect, it } from "vitest";
import { httpReceipt, printedLines, processStatus, scheduleReceipt, sessionReceipt, withPrintedLines } from "./tool-receipts";
import { daemonLeftRunning, leftRunning } from "@/tests/helpers/background-process";

const running = leftRunning(67);

it("keeps the process output while moving its recorded session to the receipt", () => {
  expect(sessionReceipt({status: "succeeded", outputHead: `Starting\n${running}`, outputLineCount: 2})).toEqual({
    id: "67", output: {status: "succeeded", outputHead: "Starting", outputLineCount: 1},
  });
  expect(sessionReceipt({status: "succeeded", outputHead: "Starting", outputTail: `Still working\n${running}`})).toEqual({
    id: "67", output: {status: "succeeded", outputHead: "Starting", outputTail: "Still working", outputLineCount: undefined},
  });
  expect(sessionReceipt({status: "succeeded", outputHead: running, outputLineCount: 0})?.output.outputLineCount).toBe(0);
  expect(sessionReceipt({status: "succeeded", outputHead: `Ready\n${daemonLeftRunning(67)}`})).toMatchObject({id: "67", output: {outputHead: "Ready"}});
});

it("drops the part of the line that a clipped head stopped in", () => {
  const printed = "x".repeat(1000);
  const answer = `${printed}\n${leftRunning(67)}`;
  const clipped = sessionReceipt({status: "succeeded", outputHead: `${answer.slice(0, 1020)}…`, outputTail: `…${answer.slice(-1020)}`});
  expect(clipped?.output.outputHead).toBe(printed);
  expect(clipped?.output.outputTail).not.toContain("Process running");
  expect(sessionReceipt({status: "succeeded", outputTail: `Ready\n${leftRunning(67)}`})?.output).toMatchObject({outputHead: "", outputTail: "Ready"});
});

// `manage_process` answers a status in this order of fields.
const polled = (output_tail: string, extra?: object) =>
  JSON.stringify({process_id: 67, status: "running", daemon: false, elapsed_ms: 900, command_line: "bun run dev", output_tail, ...extra});

it("reads which process a status speaks of, whole or clipped, and nothing from another answer", () => {
  for (const outputHead of [polled("Ready"), polled("x".repeat(5000)).slice(0, 1024)])
    expect(processStatus({outputHead})).toEqual({id: "67", status: "running"});
  for (const outputHead of [undefined, "Killed process 67", '{"processes":[]}', 'echo {"process_id":67,"status":"running"'])
    expect(processStatus({outputHead})).toBeUndefined();
  expect(processStatus(undefined)).toBeUndefined();
});

it("shows a whole status as the lines the process printed, and a clipped one as recorded", () => {
  const printed = 'Ready\n"quoted" \\ 100%\tdone\u001b[0m\u0085\nLast';
  const whole = {status: "succeeded" as const, outputHead: polled(printed, {hint: "Stop polling."}), outputLineCount: 1};
  expect(withPrintedLines("manage_process", whole)).toEqual({...whole, outputHead: printed, outputLineCount: undefined});
  const answer = polled("line\n".repeat(900));
  const clipped = {status: "succeeded" as const, outputHead: answer.slice(0, 1024), outputTail: answer.slice(-1024), outputLineCount: 1};
  expect(withPrintedLines("manage_process", clipped)).toBe(clipped);
  expect(withPrintedLines("run_command", whole)).toBe(whole);
  expect(withPrintedLines("manage_process", undefined)).toBeUndefined();
  expect(printedLines("manage_process", '{"processes":[]}')).toBeUndefined();
});

it("never claims a process is open from an arbitrary line or a command exit", () => {
  expect(sessionReceipt(undefined)).toBeUndefined();
  expect(sessionReceipt({status: "failed", outputHead: running})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded", outputHead: running, exitCode: 0})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded", outputHead: `${running}\nAnother line`})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded"})).toBeUndefined();
  expect(sessionReceipt({status: "succeeded", outputHead: "Process running with session ID 67"})).toBeUndefined();
});

it("prefers the actual HTTP status receipt over a repeated status line in the output", () => {
  expect(httpReceipt({outputHead: "[upstream_status] Status: 403 Forbidden\n\nResponse Body:\nDenied", outputLineCount: 4})).toEqual({
    status: "HTTP 403", output: {outputHead: "\nResponse Body:\nDenied", outputLineCount: 3},
  });
  expect(httpReceipt({outputHead: "anonymous\nStatus: 200", outputLineCount: 2})).toBeUndefined();
  expect(httpReceipt({})).toBeUndefined();
  expect(httpReceipt(undefined)).toBeUndefined();
});

it("reads when a schedule first fires and preserves every other schedule answer as literal evidence", () => {
  const outputHead = '{"timer_id":"timer-1","fire_at":"2026-12-09T09:00:00Z"}';
  expect(scheduleReceipt("schedule", {status: "succeeded", outputHead})).toEqual({fireAt: "2026-12-09T09:00:00Z", raw: outputHead});
  for (const other of ["{bad", "{}", '{"timers":[]}', '{"timer_id":"timer-1","fire_at":"soon"}', "done"])
    expect(scheduleReceipt("schedule", {status: "succeeded", outputHead: other})).toBeUndefined();
  expect(scheduleReceipt("schedule", {status: "succeeded", outputHead, outputTail: "…"})).toBeUndefined();
  expect(scheduleReceipt("schedule", {status: "failed", outputHead})).toBeUndefined();
  expect(scheduleReceipt("schedule", undefined)).toBeUndefined();
  expect(scheduleReceipt("trigger_add", {status: "succeeded", outputHead})).toBeUndefined();
});
