import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { readSubagentReceipt, subagentTarget, SUBAGENT_STATE_LABEL } from "./presentation/subagent-receipt";

export function subagentOutput(name: string, output: string | undefined, args?: ToolArgs, tail?: string) {
  const receipt = readSubagentReceipt(name, output, tail);
  if (receipt === undefined) return null;
  const id = subagentTarget(args?.target);
  const agent = id === undefined ? "Subagent" : `Subagent ${id}`;
  switch (receipt.kind) {
    case "start": return <p>Subagent {receipt.value.agent_id} started</p>;
    case "input": return <p>{agent} · {receipt.value.accepted ? "Input accepted" : "Input declined"}</p>;
    case "stop": return <p>{agent} · {name === TOOL_NAME.CLOSE_AGENT ? "Close requested" : "Interrupt requested"} · Previously {SUBAGENT_STATE_LABEL[receipt.value.previous_status].toLowerCase()}</p>;
    case "list": return receipt.value.length === 0 ? <p>No subagents</p> : <ul>{receipt.value.map(({agent_id, status}) =>
      <li key={agent_id}>Subagent {agent_id} · {SUBAGENT_STATE_LABEL[status]}</li>)}</ul>;
    case "wait": {
      const result = receipt.value;
      const report = result.status === "done" ? result.answer : result.status === "failed" ? result.detail : undefined;
      return <>
        <p>{agent} · {SUBAGENT_STATE_LABEL[result.status]}</p>
        {report ? <p className="whitespace-pre-wrap wrap-anywhere">{report}</p> : null}
      </>;
    }
  }
}
