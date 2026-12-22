import {cleanup, render, screen} from "@testing-library/react";
import {afterEach, expect, it, vi} from "vitest";
import type {FleetToolCall} from "@/lib/streaming/fleet-stream-row";
import {ev} from "@/tests/fleet-thread/harness";
import {recordedRunResources} from "./recorded-run-resources";
import {readSavedTrace, readToolOutcome} from "@/lib/streaming/fleet-stream-tool-trace";
import {WorkSources} from "./WorkContextSections";
import {AttachedSources, PreviewOutputs, RunResources} from "./RunResources";
import {FleetListsProvider} from "@/components/domain/fleet/FleetListsProvider";
import {assignmentPreview, titleReport} from "@/tests/helpers/subagent-title-comparison";

afterEach(() => {cleanup(); vi.unstubAllGlobals();});
const href = "https://preview.example.test/launch";
const call = (name: string, args: FleetToolCall["args"], outputHead?: string, extra?: Partial<FleetToolCall>): FleetToolCall =>
  ({name, args, done: true, startedAtMs: 1, ms: 1, status: "succeeded", outputHead, ...extra});
const spawn = (task?: string) => call("spawn", {task: task ?? ""}, '{"child_id":7}');
const wait = (outputHead: string) => call("wait_agent", {child_id: 7}, outputHead);
const preview = (detail: string) => call("run_command", {cmd: "bun run preview"}, detail, {outputTail: "Process running with session ID 12"});

it("keeps a repository in Sources until Can access already names it", () => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({items: [], next_cursor: null})));
  const granted = {
    id: "0199a801-1000-7000-8000-0000000000e9", name: "github", kind: "integration", status: "approved",
    scope: {repositories: ["Agentsfleet/Linkwarden"], access: "write"},
  };
  const source = (repositories?: string[], files?: {id: string; name: string}[]) =>
    <FleetListsProvider workspace="workspace" fleet="fleet" initial={{grants: [
      granted, {...granted, id: "0199a801-1000-7000-8000-0000000000ea", status: "pending",
        scope: {repositories: ["agentsfleet/docs"], access: "write"}},
      {id: "0199a801-1000-7000-8000-0000000000eb", name: "sentry", kind: "secret", status: "approved"},
    ], schedules: [], triggers: []}}>
      <WorkSources sources={repositories ? {repositories, access: "read"} : undefined} files={files} />
    </FleetListsProvider>;
  const view = render(source(["agentsfleet/linkwarden", "agentsfleet/docs"]));
  expect(screen.queryByText("agentsfleet/linkwarden", {exact: true})).toBeNull();
  expect(screen.getByText("agentsfleet/docs", {exact: true})).toBeTruthy();
  view.rerender(source(["agentsfleet/linkwarden"]));
  expect(screen.queryByRole("region", {name: "Sources"})).toBeNull();
  view.rerender(source(["agentsfleet/linkwarden"], [{id: "log", name: "check.log"}]));
  expect(screen.getByRole("region", {name: "Sources"})).toBeTruthy();
  expect(screen.getByText("1 attached file")).toBeTruthy();
  view.rerender(source());
  expect(screen.queryByRole("region", {name: "Sources"})).toBeNull();
});

it("tracks native subagent IDs, follow-ups and hand-backs under the same run", () => {
  const tools = [call("spawn_agent", {message: "Verify restored files"}, '{"agent_id":3}'),
    call("followup_task", {target: 3, message: "Check the current head"}, '{"accepted":true}'),
    call("wait_agent", {target: 3}, '{"status":"done","answer":"Verified"}'),
    call("close_agent", {target: 3}, '{"previous_status":"done"}')];
  expect(recordedRunResources(ev({actor: "operator", role: "user", tools})).rows).toMatchObject([
    {label: "Subagent 3", state: "Closed", detail: "Check the current head\n\nVerified"}]);
});

it("formats a native helper's assignment and title report while keeping command session output literal", () => {
  const tools = [
    call("spawn_agent", {message: assignmentPreview}, '{"agent_id":1}', {callId: "1:1"}),
    call("wait_agent", {target: 1}, JSON.stringify({status: "done", answer: titleReport}), {callId: "1:3"}),
    preview("**Terminal output**"),
  ];
  const {rows} = recordedRunResources(ev({actor: "operator", role: "user", tools}));
  render(<RunResources rows={rows} />);
  const helper = screen.getByRole("region", {name: "Subagents"});
  helper.querySelector("summary")!.click();
  expect(helper.querySelector("ol")?.children).toHaveLength(3);
  expect(helper.querySelector("ol strong")?.textContent).toBe("Byte-identical:");
  expect(helper.textContent).toContain(assignmentPreview);
  const session = screen.getByRole("region", {name: "Background processes"});
  session.querySelector("summary")!.click();
  expect(session.querySelector("pre")?.textContent).toContain("**Terminal output**");
  expect(session.querySelector("strong")).toBeNull();
});

it("keeps a newly listed child’s state truthful even without its original task text", () => {
  const listed = call("list_agents", undefined, undefined, {outputTail: '[{"agent_id":4,"status":"running"}]'});
  const current = ev({actor: "operator", role: "user", status: "received", tools: [listed]});
  expect(recordedRunResources(current).rows).toMatchObject([{label: "Subagent 4", state: "Running", detail: ""}]);
  expect(recordedRunResources({...current, status: "processed"}).rows[0]?.state).toBe("Last seen running");
  const historical = {...current, tools: [spawn("UI reviewer"), call("list_agents", {}, '[{"agent_id":7,"status":"closed"}]')]};
  expect(recordedRunResources(historical).rows).toMatchObject([{label: "UI reviewer", state: "Closed"}]);
});

it("correlates observed children and sessions with their own run, and links a preview reported in both places", () => {
  const event = ev({actor:"operator",role:"user",status: "received", reply: '[Launch preview](' + href + ')', tools: [
    spawn("UI reviewer"), wait('{"status":"done","answer":"Reviewed desktop and mobile"}'), preview(href),
  ]});
  const saved = recordedRunResources(event);
  expect(recordedRunResources(event)).toBe(saved);
  expect(saved.previews).toEqual([href]);
  expect(saved.rows.map(row => [row.label, row.state])).toEqual([["UI reviewer", "Done"], ["Preview server", "Running"]]);
  const view = render(<><RunResources rows={saved.rows} /><PreviewOutputs links={saved.previews} /><AttachedSources files={[{id:"brief",name:"brief.md"},{id:"ref",name:"mobile.png"}]} /></>);
  expect(screen.getByRole("link", {name:"Launch preview"}).getAttribute("href")).toBe(href);
  for (const label of ["UI reviewer","Preview server","2 attached files"]) screen.getByText(label).closest("summary")!.click();
  expect(screen.getByText("Reviewed desktop and mobile")).toBeTruthy();
  expect(screen.getByText("mobile.png")).toBeTruthy();
  view.rerender(<><RunResources rows={[]} /><PreviewOutputs links={[]} /><AttachedSources files={[{id:"one",name:"brief.md"}]} /></>);
  expect(screen.getByText("1 attached file")).toBeTruthy();
  expect(screen.queryByRole("region",{name:"Subagents"})).toBeNull();
  expect(screen.queryByRole("region",{name:"Background processes"})).toBeNull();
  expect(recordedRunResources(ev({actor:"operator",role:"user",tools:[wait('{"status":"done","answer":"Unrelated"}')]})).rows).toEqual([]);
});

it("groups interleaved session and child receipts by kind, preserving order and hiding each empty group", () => {
  const tools = [
    call("run_command", {cmd: "worker"}, "Process running with session ID 7"),
    spawn("worker"),
    preview("Ready"),
    call("spawn", {task: "Second helper"}, '{"child_id":12}'),
    call("run_command", {cmd: "one-shot check"}, "ok", {exitCode: 0}),
  ];
  const {rows} = recordedRunResources(ev({actor: "operator", role: "user", tools}));
  const view = render(<RunResources rows={rows} />);
  expect(screen.getAllByRole("heading").map(node => node.textContent)).toEqual(["Subagents2", "Background processes2"]);
  const labels = (name: string) => Array.from(screen.getByRole("region", {name}).querySelectorAll("summary [title]"), node => node.getAttribute("title"));
  expect(labels("Subagents")).toEqual(["worker", "Second helper"]);
  expect(labels("Background processes")).toEqual(["worker", "Preview server"]);
  view.rerender(<RunResources rows={rows.filter(row => row.kind === "process")} />);
  expect(screen.queryByRole("region", {name: "Subagents"})).toBeNull();
  expect(labels("Background processes")).toEqual(["worker", "Preview server"]);
  view.rerender(<RunResources rows={rows.filter(row => row.kind === "agent")} />);
  expect(screen.queryByRole("region", {name: "Background processes"})).toBeNull();
  expect(labels("Subagents")).toEqual(["worker", "Second helper"]);
});

it("preserves unknown states, ignores malformed results, and distinguishes terminal results from the last running observation", () => {
  const tools = [
    call("unrelated", {}), call("spawn", {}, "", {status: "failed"}), call("spawn", {}, undefined),
    ...['null','[]','{','2','{"child_id":-1}','{}'].map(output => call("spawn", {}, output)),
    spawn(), wait('{"status":false}'), wait('{"status":"new-status"}'), wait('{"status":"running"}'),
    call("run_command", {}, "Process running with session ID 1"), call("run_command",{cmd:""},"Process running with session ID 4"),
    call("run_command",{cmd:"task\nsecond"},"Process running with session ID 2"), call("manage_process",{session_id:3},""),
    call("manage_process",{session_id:2},""), call("manage_process",{},""), call("manage_process",undefined,""), call("manage_process",{session_id:"2"},"",{exitCode:0}), call("manage_process",{session_id:2},"",{status:"interrupted"}), call("manage_process",{session_id:2},"",{status:"failed",exitCode:1}),
    preview("Ready"), call("manage_process",{session_id:12},"",{exitCode:0}),
  ];
  expect(recordedRunResources(ev({actor:"operator",role:"user",})).rows).toEqual([]);
  const event=ev({actor:"operator",role:"user",status:"processed",tools});
  const rows=recordedRunResources(event).rows;
  expect(rows.map(row=>[row.label,row.state])).toEqual([["Agent 7","Last seen running"],["Command","Last seen running"],["task","Failed"],["Preview server","Done"]]);
  const view=render(<RunResources rows={rows} />);
  expect(view.getAllByText("Was running").length).toBeGreaterThan(0);
  expect(recordedRunResources({...event,tools:[spawn("Check"),wait('{"status":"failed","detail":"Stopped"}')]}).rows[0]).toMatchObject({state:"Failed",detail:"Stopped"});
  expect(recordedRunResources({...event,tools:[spawn("Check"),wait('{"status":"interrupted"}')]}).rows[0]).toMatchObject({state:"Interrupted",detail:"Check"});
  expect(recordedRunResources({...event,tools:[call("spawn",{},"{\"child_id\":2}")]}).rows[0]?.label).toBe("Agent 2");
});

it("shows the recorded process outcome and its corresponding status color", () => {
  const states = [
    ["Running", "Running", "text-info"], ["Done", "Done", "text-success"], ["Failed", "Failed", "text-(--provider-amber)"],
    ["Interrupted", "Interrupted", "text-(--provider-amber)"], ["Last seen running", "Was running", "text-muted-foreground"],
  ] as const;
  render(<RunResources rows={states.map(([state]) => ({key: state, kind: "process", label: "Preview server", state, detail: ""}))} />);
  for (const [, label, tone] of states) {
    expect(screen.getByText(label, {selector: "summary span"}).classList.contains(tone)).toBe(true);
  }
});

it("rejects uncorroborated URLs, malformed hosts and credentials", () => {
  const urls=["https://[","https://name@preview.example.test","https://:password@preview.example.test","http://localhost:4173","http://127.0.0.1","https://unconfirmed.example.test"];
  const event=ev({actor:"operator",role:"user",status:"processed",reply:urls.map(url=>'[Open preview]('+url+')').join('\n'),tools:[preview(urls.slice(0,-1).join('\n'))]});
  expect(recordedRunResources(event).previews).toEqual([]);
});

it("accepts a preview URL printed by a later poll of the same session", () => {
  const run = ev({actor: "operator", role: "user", reply: "[Launch preview](" + href + ")"});
  const poll = (session_id: number) => call("manage_process", {session_id}, href);
  expect(recordedRunResources({...run, tools: [preview("Starting"), poll(6)]}).previews).toEqual([]);
  expect(recordedRunResources({...run, tools: [preview("Starting"), poll(12), poll(12)]}).previews).toEqual([href]);
});

it("recognizes the leading native status when a child's long answer is clipped across output edges", () => {
  for (const [status, field, state] of [["done", "answer", "Done"], ["failed", "detail", "Failed"]] as const) {
    const raw = JSON.stringify({status, [field]: "Evidence ".repeat(300)});
    const poll = {...wait(raw.slice(0,1024)), outputTail: raw.slice(-1024)};
    const run = ev({actor: "operator", role: "user", tools: [spawn("UI reviewer"), poll]});
    expect(recordedRunResources(run).rows[0]).toMatchObject({state, detail: expect.stringContaining("shortened")});
    for (const broken of [undefined, '{"answer":"user supplied status']) {
      expect(recordedRunResources({...run, tools: [spawn("UI reviewer"), {...poll, outputHead: broken}]}).rows[0]?.state).toBe("Last seen running");
    }
  }
});

it("records explicit process endings without an exit code and keeps an unknown poll failure inconclusive", () => {
  const run = ev({actor: "operator", role: "user", status: "received"});
  for (const [ending, state] of [
    ["Process timed out", "Failed"], ["Process interrupted before its ending arrived", "Interrupted"], ["Session is busy", "Running"], [undefined, "Running"],
  ] as const) {
    const close = call("manage_process", {session_id: 12}, ending, {status: "failed"});
    expect(recordedRunResources({...run, tools: [preview("Starting"), close]}).rows[0]?.state).toBe(state);
  }
  const tail = call("manage_process", {session_id: 12}, "Earlier output", {status: "failed", outputTail: "Output\nProcess timed out"});
  expect(recordedRunResources({...run, tools: [preview("Starting"), tail]}).rows[0]?.detail).toContain("Process timed out");
});

it("the run summary links only web sources", () => {
  const sources = [{url: "https://docs.example.test/page", title: "Guide"}, {url: "http://support.example.test/"}, {url: "javascript:alert(1)"}, {url: "https://support.example.test/private?sig=hidden", title: "sensitive title"}];
  const complete = {name: "web_search", call_id: "1:1", status: "succeeded", duration_ms: 3, sources};
  const read = {name: "web_fetch", call_id: "1:2", status: "succeeded", duration_ms: 1, sources: [{url: "https://docs.example.test/page"}]};
  const reloaded = readSavedTrace(JSON.parse(JSON.stringify({calls: [complete, read]})), 0);
  expect(reloaded?.calls[0]?.sources).toEqual(readToolOutcome(complete)?.sources);
  const turn = ev({actor: "operator", role: "user", tools: reloaded?.calls});
  const {rerender} = render(<WorkSources turns={[turn]} />);
  const links = screen.getAllByRole("link");
  expect(screen.getByRole("link", {name: "Guide"}).getAttribute("href")).toBe("https://docs.example.test/page");
  expect(links.map(link => link.getAttribute("href"))).toEqual(sources.slice(0, 2).map(source => source.url));
  expect(links.every(link => link.getAttribute("rel") === "noopener noreferrer")).toBe(true);
  const unsafe = screen.getByTitle("javascript:alert(1)");
  expect(unsafe.closest("a")).toBeNull();
  expect(screen.queryByText("sensitive title")).toBeNull();
  const redacted = screen.getByTitle("https://support.example.test");
  const disclosure = redacted.closest("summary");
  expect(disclosure?.parentElement).toHaveProperty("open", false);
  disclosure?.click();
  expect(disclosure?.parentElement?.querySelector("p")?.textContent).toBe("https://support.example.test");
  expect(document.body.textContent).not.toContain("sig=hidden");
  expect(readToolOutcome({...complete, status: "failed"})?.sources).toBeUndefined();
  const older = readSavedTrace({calls: [{name: "web_fetch", call_id: "1:2", status: "succeeded", duration_ms: 1}]}, 0);
  rerender(<WorkSources turns={[{...turn, tools: older?.calls}]} />);
  expect(screen.queryAllByRole("link")).toHaveLength(0);
});
