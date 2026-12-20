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

/** A review fleet adds an operator request to the recorded tool receipt. */
type FleetToolCase = ToolCase & {fleetName: string; prompt: string};
export const catalogToolCases: readonly FleetToolCase[] = cases.catalog;
export const configuredToolCases: readonly FleetToolCase[] = cases.configured;
export const additionalToolCases: readonly FleetToolCase[] = cases.additional;
export const linkwardenToolCases: readonly (FleetToolCase & {caseId: string; expectedState?: string})[] = cases.restore;
export const preferenceCases = cases.preferences;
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
