// Both clients exercise the same disposable worker and inspect the native receipts.
import assert from "node:assert/strict";

type Call = {
  readonly name: string;
  readonly status: string;
  readonly arguments: Readonly<Record<string, unknown>>;
  readonly output_head?: string | undefined;
  readonly exit_code?: number | undefined;
};

const WORKFLOW_TOOLS = [
  "update_plan", "file_write", "file_edit", "apply_patch", "file_read", "git", "run_command", "manage_process",
];

export function sandboxWorkflowPrompt(restoreProofFile: string, restoreProofLine: string): string {
  return `Complete this disposable sandbox workflow in order using every named tool explicitly (do not open URLs or connect to any app):\n` +
    `1) Call update_plan with two steps: "Write and patch receipt" (in_progress) and "Commit with git and verify worker" (pending).\n` +
    `2) Call file_write to create ${restoreProofFile} with content "${restoreProofLine}\\nStatus: draft\\n" and worker.sh with content "read line\\necho \\"RAW:$line\\"\\nsleep 30\\n".\n` +
    `3) Call file_edit on ${restoreProofFile} replacing "Status: draft" with "Status: verified".\n` +
    `4) Call apply_patch to update worker.sh so it echoes "PATCHED:$line" instead of "RAW:$line".\n` +
    `5) Call file_read on ${restoreProofFile}.\n` +
    `6) Call git to run ["init"], ["add", "${restoreProofFile}", "worker.sh"], and ["commit", "-m", "record restore receipt"].\n` +
    `7) Call run_command with command_line "cat ${restoreProofFile}", then call run_command with command_line "sh worker.sh" and wait_ms_before_async 1000 so it runs in the background.\n` +
    `8) Call manage_process with action "list", then with the background process_id call action "status", action "send_input" (input "ping\\n"), and action "kill".\n` +
    `9) Call update_plan marking both steps completed, then reply concisely.`;
}

export function verifySandboxWorkflow(calls: readonly Call[], line: string): void {
  const successful = calls.filter(call => call.status === "succeeded");
  for (const tool of WORKFLOW_TOOLS) {
    assert.ok(successful.some(call => call.name === tool), "missing successful " + tool);
  }
  const commit = successful.find(call => call.name === "git" && Array.isArray(call.arguments.args)
    && call.arguments.args[0] === "commit");
  assert.ok(commit?.exit_code === 0, "missing successful git commit");
  const worker = successful.find(call => call.name === "run_command" && call.arguments.command_line === "sh worker.sh");
  const id = worker?.output_head?.match(/Process running in background with process_id (\d+)\./u)?.[1];
  assert.ok(worker && id, "missing background worker launch");
  const actions = successful.slice(successful.indexOf(worker) + 1)
    .filter(call => call.name === "manage_process").map(call => call.arguments);
  assert.ok(actions.some(args => args.action === "list"), "missing worker list");
  for (const action of ["status", "send_input", "kill"]) {
    assert.ok(actions.some(args => args.action === action && args.process_id === Number(id)), "missing worker " + action);
  }
  assert.ok(successful.some(call => call.name === "file_read" && call.output_head?.includes(line)
    && call.output_head.includes("Status: verified")), "missing edited receipt");
  assert.ok(successful.some(call => call.name === "run_command" && call.exit_code === 0
    && call.output_head?.includes(line)), "missing command readback");
}
