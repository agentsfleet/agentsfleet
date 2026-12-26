import {areas, recordId} from "./summary-data";
import {useState} from "react";
import {FleetListsProvider} from "@/components/domain/fleet/FleetListsProvider";
import {FleetListSections} from "@/components/domain/fleet/FleetListSections";
import {FleetSettingsProvider, useFleetSettingsOwner} from "@/components/domain/fleet/FleetSettings";
import {FleetNetworkSection} from "@/components/domain/network/FleetNetworkSection";
import {DurableTaskPanel} from "@/components/domain/tasks/TaskPanel";
import {FLEET_DETAIL, FLEET_ID, WORKSPACE, TURN_ID} from "@/tests/helpers/fleet-fixtures";
import {leftRunning} from "@/tests/helpers/background-process";
import {rowToTurn, type FleetToolCall} from "@/lib/streaming/fleet-stream-row";
import {row} from "@/tests/helpers/fleet-stream-fixtures";


function evidence(names: string[]) {
  const tools: FleetToolCall[] = [];
  const replies: string[] = [];
  for (const [index, name] of names.entries()) {
    const url = "https://" + name + ".preview.example.test/";
    const receipt = {done: true, status: "succeeded" as const, startedAtMs: index * 1000, ms: 240};
    const child = index + 7;
    tools.push(
      {...receipt, name: "spawn", args: {task: "Verify the " + name + " migration"}, outputHead: JSON.stringify({child_id: child})},
      {...receipt, name: "wait_agent", args: {child_id: child}, outputHead: JSON.stringify({status: "done", answer: "All checks passed."})},
      {...receipt, name: "run_command", args: {command_line: index ? "pnpm test " + name : "bun run preview"},
        outputHead: index ? "Running migration checks" : names.map(area => "https://" + area + ".preview.example.test/").join("\n"), outputTail: leftRunning(index + 12)},
      {...receipt, name: "file_write", changes: [{path: "src/" + name + ".ts", added: index + 3, removed: 1}]},
      {...receipt, name: "web_search", sources: [{url: "https://docs.example.test/" + name, title: "Migration guide for " + name}]},
    );
    replies.push("[Open preview](" + url + ")");
  }
  return [{...rowToTurn(row({turn_id: TURN_ID, fleet_id: FLEET_ID, workspace_id: WORKSPACE, response_text: replies.join("\n")})), tools}];
}

/** Mount the real reader and its list, task and network providers. Playwright supplies only HTTP responses. */
export function SummaryCase({scenario}: {scenario: string}) {
  const [names] = useState(() => areas.slice(0, Number(scenario)));
  const [turns] = useState(() => evidence(names));
  const settings = useFleetSettingsOwner(WORKSPACE, FLEET_ID, FLEET_DETAIL);
  return <FleetSettingsProvider value={settings}>
    <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID}>
      <DurableTaskPanel workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0}
        readOnly={scenario === "archive"} approvalsInChat approvals={{count: names.length, href: "#fleet-approvals"}}
        files={names.map((name, index) => ({name: name + "-migration.md", id: recordId(index)}))} turns={turns}
        lists={<FleetListSections workspace={WORKSPACE}><FleetNetworkSection /></FleetListSections>} />
    </FleetListsProvider>
  </FleetSettingsProvider>;
}
