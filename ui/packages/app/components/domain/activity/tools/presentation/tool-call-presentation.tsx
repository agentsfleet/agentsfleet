import type { ReactNode } from "react";
import {
  BellIcon, BookOpenIcon, ChatCircleTextIcon, CheckCircleIcon, ClipboardTextIcon, ClockIcon, FileTextIcon,
  FolderSimpleIcon, GitDiffIcon, GitPullRequestIcon, GlobeIcon, ImageIcon, ImagesIcon, KeyIcon, LightningIcon,
  ListIcon, MagnifyingGlassIcon, PencilSimpleIcon, PlugsConnectedIcon, QuestionIcon, ShieldCheckIcon, StackIcon, TerminalWindowIcon,
  UsersIcon, WarningCircleIcon, WrenchIcon, XIcon,
} from "@phosphor-icons/react/ssr";
import { CELL_STATE, type CellState } from "../copy/tool-call-copy";
import { TOOL_NAME } from "./tool-call-shape";

export const TRIGGER_CLASS = "min-h-11 w-full min-w-0 justify-start gap-md rounded-sm px-0 py-md font-sans text-conversation leading-conversation font-normal text-activity-caption hover:text-muted-foreground focus-visible:text-muted-foreground hover:no-underline summary:min-h-9 [&>svg:last-child]:ml-auto [&>svg:last-child]:size-3 [&>svg:last-child]:text-inherit";
export const CELL_COPY: Record<CellState, {label: string; tone: string; icon: ReactNode}> = {
  [CELL_STATE.RUNNING]: {label: "Running", tone: "text-info", icon: <ClockIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.SUCCEEDED]: {label: "Success", tone: "text-success", icon: <CheckCircleIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.FAILED]: {label: "Failed", tone: "text-fleet-failure", icon: <XIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.ATTENTION]: {label: "Needs attention", tone: "text-(--provider-amber)", icon: <WarningCircleIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.INTERRUPTED]: {label: "Interrupted", tone: "text-(--provider-amber)", icon: <WarningCircleIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.RECOVERED]: {label: "Recovered", tone: "text-(--provider-amber)", icon: <WarningCircleIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.SETTLED]: {label: "Outcome unavailable", tone: "text-text-dim", icon: <QuestionIcon className="size-4" aria-hidden="true" />},
};

export const ACTIVITY_ICONS = {read: BookOpenIcon, write: PencilSimpleIcon, list: ListIcon, command: TerminalWindowIcon,
  request: GlobeIcon, "pull-request": GitPullRequestIcon, check: CheckCircleIcon, tool: WrenchIcon,
  access: KeyIcon, "approved-access": ShieldCheckIcon, message: ChatCircleTextIcon, schedule: ClockIcon, task: ClipboardTextIcon, agent: UsersIcon, image: ImageIcon};

// A tool can share an activity label with other tools while retaining its own glyph.
const RECEIPT_ICONS = new Map<string, typeof FileTextIcon>([
  ["git", TerminalWindowIcon], ["file_read", FileTextIcon], ["apply_patch", GitDiffIcon],
  ["browser_open", GlobeIcon], ["image", ImagesIcon], ["screenshot", ImagesIcon],
  ["trigger_add", LightningIcon], ["trigger_list", LightningIcon], ["trigger_remove", LightningIcon],
  ["notify", BellIcon], ["fleet_activity", StackIcon], ["fleet_steer", ChatCircleTextIcon],
  ["ls", FolderSimpleIcon], ["find", MagnifyingGlassIcon], ["grep", MagnifyingGlassIcon],
  ["tool_search", PlugsConnectedIcon], ["list_mcp_resources", PlugsConnectedIcon],
  ["list_mcp_resource_templates", PlugsConnectedIcon], ["read_mcp_resource", PlugsConnectedIcon],
]);

export function receiptIcon(name: string, kind: keyof typeof ACTIVITY_ICONS) {
  const Icon = name.startsWith("mcp__") ? PlugsConnectedIcon : RECEIPT_ICONS.get(name) ?? ACTIVITY_ICONS[kind];
  const weight = Icon === LightningIcon || Icon === ShieldCheckIcon ? "bold" : "regular";
  return {Icon, weight} as const;
}

const PANEL_TITLES = new Map<string, string>([
  [TOOL_NAME.HTTP_REQUEST, "Response"], [TOOL_NAME.UPDATE_PLAN, "Plan"], [TOOL_NAME.REQUEST_ACCESS, "Access request"],
  [TOOL_NAME.ASK_USER, "Question"], [TOOL_NAME.FILE_READ, "File result"], [TOOL_NAME.FILE_WRITE, "File result"],
  [TOOL_NAME.FILE_EDIT, "File result"], [TOOL_NAME.APPLY_PATCH, "File result"], [TOOL_NAME.GIT, "Command output"],
  [TOOL_NAME.MANAGE_PROCESS, "Command output"], [TOOL_NAME.WAIT_AGENT, "Subagent result"], [TOOL_NAME.PROPOSE_CHANGE, "Publication"],
  [TOOL_NAME.SCREENSHOT, "Browser screenshot"], [TOOL_NAME.IMAGE, "Image"], [TOOL_NAME.WEB_FETCH, "Page"],
  [TOOL_NAME.BROWSER, "Page"], [TOOL_NAME.BROWSER_OPEN, "Result"], [TOOL_NAME.WEB_SEARCH, "Result"],
  [TOOL_NAME.SCHEDULE, "Schedule or trigger"], [TOOL_NAME.CRON_ADD, "Schedule or trigger"], [TOOL_NAME.CRON_LIST, "Schedule or trigger"],
  [TOOL_NAME.CRON_UPDATE, "Schedule or trigger"], [TOOL_NAME.CRON_RUN, "Schedule or trigger"], [TOOL_NAME.CRON_RUNS, "Schedule or trigger"],
  [TOOL_NAME.CRON_REMOVE, "Schedule or trigger"], [TOOL_NAME.TRIGGER_ADD, "Trigger"], [TOOL_NAME.TRIGGER_REMOVE, "Trigger"],
  [TOOL_NAME.TRIGGER_LIST, "Triggers"], [TOOL_NAME.MESSAGE, "Message or activity"], [TOOL_NAME.FLEET_STEER, "Message or activity"],
  [TOOL_NAME.FLEET_ACTIVITY, "Fleet activity"], [TOOL_NAME.NOTIFY, "Notification"], [TOOL_NAME.SPAWN_AGENT, "Subagent result"],
  [TOOL_NAME.SEND_INPUT, "Subagent result"], [TOOL_NAME.FOLLOWUP_TASK, "Subagent result"], [TOOL_NAME.LIST_AGENTS, "Subagent result"],
  [TOOL_NAME.INTERRUPT_AGENT, "Subagent result"], [TOOL_NAME.CLOSE_AGENT, "Subagent result"], [TOOL_NAME.TASK_START, "Task result"],
  [TOOL_NAME.TASK_INPUT, "Task result"], [TOOL_NAME.TASK_CONTROL, "Task result"], [TOOL_NAME.LS, "Result"],
  [TOOL_NAME.FIND, "Files"], [TOOL_NAME.GREP, "Matches"], [TOOL_NAME.CURRENT_TIME, "Time"], [TOOL_NAME.SLEEP, "Wait"],
  [TOOL_NAME.TOOL_SEARCH, "Result"], [TOOL_NAME.LIST_MCP_RESOURCES, "Result"], [TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES, "Result"],
  [TOOL_NAME.READ_MCP_RESOURCE, "Result"],
]);

export function receiptPanelTitle(name: string) {
  return PANEL_TITLES.get(name);
}
