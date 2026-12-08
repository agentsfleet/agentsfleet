import type { ReactNode } from "react";
import {
  BellIcon, BookOpenIcon, ChatCircleTextIcon, CheckCircleIcon, ClipboardTextIcon, ClockIcon, FileTextIcon,
  FolderSimpleIcon, GitDiffIcon, GitPullRequestIcon, GlobeIcon, ImageIcon, ImagesIcon, KeyIcon, LightningIcon,
  ListIcon, MagnifyingGlassIcon, PencilSimpleIcon, PlugsConnectedIcon, QuestionIcon, ShieldCheckIcon, StackIcon, TerminalWindowIcon,
  UsersIcon, WarningCircleIcon, WrenchIcon, XIcon,
} from "@phosphor-icons/react/ssr";
import { CELL_STATE, type CellState } from "../copy/tool-call-copy";

export const TRIGGER_CLASS = "min-h-11 w-full min-w-0 justify-start gap-md rounded-sm px-0 py-md text-label leading-label font-normal text-activity-caption hover:text-text-subtle hover:no-underline sm:min-h-9 [&>svg:last-child]:ml-auto [&>svg:last-child]:size-3 [&>svg:last-child]:text-inherit";
export const CELL_COPY: Record<CellState, {label: string; tone: string; icon: ReactNode}> = {
  [CELL_STATE.RUNNING]: {label: "Running", tone: "text-info", icon: <ClockIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.SUCCEEDED]: {label: "Success", tone: "text-success", icon: <CheckCircleIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.FAILED]: {label: "Failed", tone: "text-destructive", icon: <XIcon className="size-4" aria-hidden="true" />},
  [CELL_STATE.INTERRUPTED]: {label: "Interrupted", tone: "text-warning", icon: <WarningCircleIcon className="size-4" aria-hidden="true" />},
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
