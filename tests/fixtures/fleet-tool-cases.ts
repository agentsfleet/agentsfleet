import cases from "./fleet-tool-cases.json";

type ToolCase = {
  name: string;
  label: string;
  arguments: Record<string, unknown>;
  output: string[];
  status?: string;
  exitCode?: number;
  changes?: {path: string; added: number; removed: number}[];
};

/** Sample receipts matching the prototype, including four calls hidden from chat. */
export const catalogToolCases: readonly ToolCase[] = cases.catalog;
export const linkwardenToolCases: readonly ToolCase[] = cases.restore;
export const privateToolNames: readonly string[] = cases.privateNames;

/** Replay the same saved-record boundary the React and CLI clients share. */
export function savedToolTrace(tools: readonly ToolCase[]) {
  return {calls: tools.map(({name, arguments: args, output, status, exitCode, changes}, index) => ({
    call_id: `1:${index}`, name, arguments: args, status: status ?? "succeeded", duration_ms: 264,
    output_head: output.join("\n"), output_line_count: output.length,
    ...(exitCode === undefined ? {} : {exit_code: exitCode}),
    ...(changes === undefined ? {} : {changes}),
  }))};
}
