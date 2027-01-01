"use client";

import {useRef, useState, type ReactElement, type ReactNode} from "react";
import {CaretRightIcon, ClockIcon, PencilSimpleIcon, PauseIcon, PlayIcon, TrashIcon} from "@phosphor-icons/react/ssr";
import {Button, ListItem, Collapsible, CollapsibleContent, CollapsibleTrigger, ConfirmDialog} from "@agentsfleet/design-system";
import type {Schedule} from "@/lib/api/schedule-types";
import {changeSchedule, deleteSchedule, readSchedule, type ScheduleDetail} from "@/lib/api/schedule-controls";
import {useFleetListCommands} from "../fleet/FleetListsProvider";
import {SUMMARY_ROW, SUMMARY_ICON} from "../shared/summary/summary-row";
import {WakeupState} from "./WakeupState";
import {useWakeupControl} from "./use-wakeup-control";
import {WakeupEditor} from "./WakeupEditor";

/** The editor belongs to the fleet, so changing which schedule is next cannot discard a draft. */
export function RecordedWakeups({workspace, schedules, renderSummary}: {
  workspace: string; schedules: readonly Schedule[];
  renderSummary?: (rows: readonly ReactElement[]) => ReactNode;
}) {
  const control = useWakeupControl();
  const lists = useFleetListCommands();
  const editTrigger = useRef<HTMLButtonElement | null>(null);
  const [applied, setApplied] = useState(new Map<string, {base: string; value: Schedule | null}>());
  const [editing, setEditing] = useState<ScheduleDetail | null>(null);
  const [deleting, setDeleting] = useState<Schedule | null>(null);
  const updated = (before: Schedule, value: Schedule | null) => {
    if (renderSummary && lists?.workspace === workspace && lists.fleet === before.fleet_id) lists.confirmSchedule(before, value);
    else {
      const original = schedules.find(row => row.schedule_id === before.schedule_id);
      setApplied(previous => new Map(previous).set(before.schedule_id, {base: JSON.stringify(original), value}));
    }
    setEditing(null); setDeleting(null); control.refresh();
  };
  const visible = schedules.flatMap(original => {
    const saved = applied.get(original.schedule_id);
    const row = saved?.base === JSON.stringify(original) ? saved.value : original;
    return row && row.status !== "removed" && row.status !== "expired" ? [row] : [];
  }).sort((a, b) =>
    (a.next_run_at ? Date.parse(a.next_run_at) : Infinity) - (b.next_run_at ? Date.parse(b.next_run_at) : Infinity));
  const [next, ...rest] = visible;
  const row = (schedule: Schedule) => <WakeupRow inSummary={!!renderSummary} key={schedule.schedule_id} schedule={schedule} pending={control.pending}
    onRefresh={control.refresh}
    onEdit={button => {editTrigger.current = button; void control.run(signal => readSchedule(workspace, schedule, signal), setEditing);}} onDelete={() => setDeleting(schedule)}
    onToggle={() => {void control.run(async signal => {
      const current = await readSchedule(workspace, schedule, signal);
      const status = schedule.status === "paused" ? "active" : "paused";
      if (current.status === status) return current;
      return changeSchedule(workspace, current, {status}, signal);
    }, value => updated(schedule, value));}} />;
  return <>
    {renderSummary ? renderSummary(visible.map(row)) : next ? <div className="wake-strip mx-md mb-md min-h-11 rounded-md border border-border bg-muted px-md py-md text-eyebrow font-normal leading-eyebrow narrow-phone:px-sm summary:mx-5 summary:px-lg summary:@max-[16rem]/composer:mx-0">
      {row(next)}{rest.length ? <Collapsible><CollapsibleTrigger asChild><Button variant="ghost" size="eyebrow">{rest.length} more wake-ups</Button></CollapsibleTrigger>
        <CollapsibleContent className="max-h-40 overflow-y-auto">{rest.map(row)}</CollapsibleContent></Collapsible> : null}
    </div> : null}
    {control.error && !editing && !deleting ? <p role="alert" className="text-label text-destructive">{control.error}<Button variant="link" onClick={control.refresh}>Refresh schedule</Button></p> : null}
    {editing ? <WakeupEditor schedule={editing} pending={control.pending} error={control.error} onClose={() => setEditing(null)}
      restoreFocus={() => editTrigger.current?.focus({preventScroll: true})}
      onReload={() => {void control.run(signal => readSchedule(workspace, editing, signal), setEditing);}}
      onSave={change => {void control.run(signal => changeSchedule(workspace, editing, change, signal), value => updated(editing, value));}} /> : null}
    <ConfirmDialog open={deleting !== null} onOpenChange={() => setDeleting(null)} title="Delete wake-up?"
      description="This fleet will stop waking on this schedule. Its previous activity stays in the conversation."
      confirmLabel="Delete wake-up" intent="destructive" errorMessage={control.error}
      onConfirm={deleting ? () => control.run(signal => deleteSchedule(workspace, deleting, signal), value => updated(deleting, value)) : undefined} />
  </>;
}

// Keep the compact icon slots and extend their touch targets into the strip’s vertical padding.
const WAKEUP_ACTION = "size-7 text-foreground pointer-coarse:-my-2 pointer-coarse:min-w-7";

function WakeupRow({schedule, pending, inSummary, onEdit, onToggle, onDelete, onRefresh}: {
  schedule: Schedule; pending: boolean; inSummary: boolean; onEdit: (button: HTMLButtonElement) => void; onToggle: () => void; onDelete: () => void; onRefresh: () => void;
}) {
  const label = schedule.description || "Scheduled wake-up";
  const locked = pending || !["active", "paused"].includes(schedule.status);
  const actions = (
    <div className="ml-auto flex shrink-0 items-center gap-sm narrow-phone:gap-0 summary:gap-md">
      <Button variant="ghost" size="icon-compact" className={WAKEUP_ACTION} aria-label="Edit wake-up" disabled={locked} onClick={event => onEdit(event.currentTarget)}><PencilSimpleIcon size={16} /></Button>
      <Button variant="ghost" size="icon-compact" className={WAKEUP_ACTION} aria-label={schedule.status === "paused" ? "Resume wake-up" : "Pause wake-up"} disabled={locked} onClick={onToggle}>{schedule.status === "paused" ? <PlayIcon size={16} /> : <PauseIcon size={16} />}</Button>
      <Button variant="ghost" size="icon-compact" className={WAKEUP_ACTION} aria-label="Delete wake-up" disabled={locked} onClick={onDelete}><TrashIcon size={16} /></Button>
    </div>
  );
  if (inSummary) return <ListItem className="block min-w-0">
    <details className="group/wake w-full min-w-0">
      <summary title={label} className={`${SUMMARY_ROW} cursor-pointer list-none rounded-chip font-medium focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden`}>
        <ClockIcon className="size-4 shrink-0 text-[var(--aurora)]" aria-hidden="true" />
        <span className="summary-wake @container min-w-0 flex-1"><WakeupState schedule={schedule} onRefresh={onRefresh} /></span>
        <CaretRightIcon className={`${SUMMARY_ICON} group-open/wake:rotate-90`} aria-hidden="true" />
      </summary>
      <fieldset aria-label={label} className="min-w-0 pb-sm pl-6">
        <p className="wrap-anywhere text-eyebrow leading-eyebrow text-muted-foreground">{label}</p>
        {actions}
      </fieldset>
    </details>
  </ListItem>;
  return <fieldset aria-label={label} className="flex min-w-0 flex-wrap items-center gap-sm summary:gap-md">
    <div className="flex min-w-0 flex-[1_1_5rem] items-start gap-sm summary:gap-md">
      <ClockIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      <div className="@container min-w-0 flex-1" title={label}>
        <WakeupState schedule={schedule} onRefresh={onRefresh} />
      </div>
    </div>
    {actions}
  </fieldset>;
}
