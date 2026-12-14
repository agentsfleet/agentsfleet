"use client";

import type { DurableTaskDetail, DurableTaskStatement } from "@/lib/api/tasks";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Alert, List, ListItem, Section, Textarea } from "@agentsfleet/design-system";
import { editDurableTaskStatements } from "@/lib/api/tasks";
import { TaskStatement } from "./TaskStatement";

type Props = {workspaceId: string; fleetId: string; detail: DurableTaskDetail; enabled: boolean; readOnly: boolean; onChanged: () => void};
type Status = "idle" | "saving" | "saved" | "stale" | "failed";

const TERMINAL = ["done", "cancelled"];
const STALE = "The task changed while you were editing its checks. Review your edits and save again.";

export function DurableTaskStatements(props: Props) {
  const [saved, setSaved] = useState<DurableTaskDetail | null>(null);
  // The PATCH returns the new generation before the sidebar's next read can arrive.
  const detail = saved?.context.durable_task_id === props.detail.context.durable_task_id
    && saved.context.generation > props.detail.context.generation ? saved : props.detail;
  const editable = !props.readOnly && !TERMINAL.includes(detail.context.state);
  return <Section className="block space-y-xs">
    <h3 className="text-label font-semibold leading-label text-text-dim">Completion checks</h3>
    <List variant="plain" className="space-y-md">
      {detail.context.questions.map((statement, index) => <ListItem key={statement.name}>
        {editable ? <EditableCheck {...props} detail={detail} onSaved={setSaved} statement={statement} number={index + 1} /> :
          <TaskStatement number={index + 1} statement={statement} />}
      </ListItem>)}
    </List>
  </Section>;
}

function EditableCheck({workspaceId, fleetId, detail, enabled, onChanged, onSaved, statement, number}: Props & {onSaved: (value: DurableTaskDetail) => void; statement: DurableTaskStatement; number: number}) {
  const help = useId();
  const [draft, setDraft] = useState<string | null>(null);
  const [status, setStatus] = useState<Status>("idle");
  const [error, setError] = useState("");
  const button = useRef<HTMLButtonElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const base = useRef(detail);
  const restoreFocus = useRef(false);
  const active = useRef<AbortController | null>(null);
  const editing = draft !== null;
  const hasError = status === "stale" || status === "failed";
  useEffect(() => () => active.current?.abort(), []);
  useLayoutEffect(() => {
    if (editing) {
      field.current?.focus({preventScroll: true});
      field.current?.setSelectionRange(field.current.value.length, field.current.value.length);
    } else if (restoreFocus.current) button.current?.focus({preventScroll: true});
    restoreFocus.current = false;
  }, [editing]);

  function begin() {
    base.current = detail;
    setStatus("idle");
    setDraft(statement.question.instructions);
  }
  async function finish(keyboard: boolean) {
    if (active.current || draft === null) return;
    restoreFocus.current = keyboard;
    const text = draft.trim();
    if (!text || text === statement.question.instructions) {setDraft(null); setStatus("idle"); return;}
    if (!enabled) return;
    // Keep the version read on entry. After a conflict, retry only on the person's explicit Enter.
    if (status === "stale" && !keyboard) return;
    const version = status === "stale" ? detail : base.current;
    const questions = version.context.questions.map(row => row.name === statement.name
      ? {...row, question: {...row.question, instructions: text}} : row);
    const pending = new AbortController();
    active.current = pending;
    setStatus("saving");
    const result = await editDurableTaskStatements(workspaceId, fleetId, version, questions, pending.signal);
    active.current = null;
    if (pending.signal.aborted) return;
    if (result.kind === "confirmed") {
      restoreFocus.current = keyboard && document.activeElement === field.current;
      onSaved(result.value); setDraft(null); setStatus("saved"); onChanged();
    } else if (result.reason === "changed") {
      setStatus("stale"); onChanged();
    } else {
      setError(failure(result.reason)); setStatus("failed");
    }
  }
  return <TaskStatement number={number} statement={statement}>
    {draft === null ? <button ref={button} type="button" disabled={!enabled}
      aria-label={`Edit completion check ${number}: ${statement.question.instructions}`} title="Edit completion check"
      className="w-full max-sm:min-h-11 pointer-coarse:min-h-11 cursor-text whitespace-pre-wrap break-words rounded-sm text-left font-medium hover:underline focus-visible:outline-2 focus-visible:outline-ring"
      onClick={begin} onKeyDown={event => {if (event.key === "F2") {event.preventDefault(); begin();}}}>
      {number}. {statement.question.instructions}</button> :
      <Textarea ref={field} rows={2} aria-label={`Check ${number}`} aria-invalid={hasError} aria-describedby={hasError ? `${help} ${help}-error` : help} enterKeyHint="done"
        className="field-sizing-content min-h-9 max-h-48 resize-none rounded-none border-0 border-b border-ring bg-transparent p-0 focus:ring-0 focus:border-ring max-sm:min-h-11 pointer-coarse:min-h-11"
        value={draft} readOnly={status === "saving"} onChange={event => setDraft(event.currentTarget.value)}
        onBlur={() => {restoreFocus.current = false; void finish(false);}}
        onKeyDown={event => {
          if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
          if (event.key === "Enter" && !event.shiftKey) {event.preventDefault(); void finish(true);}
          if (event.key === "Escape" && !active.current) {event.preventDefault(); restoreFocus.current = true; setDraft(null); setStatus("idle");}
        }} />}
    {editing && <span className="sr-only" id={help}>Press Enter or leave the field to save. Escape cancels. Shift+Enter adds a line.</span>}
    {status === "saving" || status === "saved" ? <output data-chat-loading={status === "saving"} className={status === "saved" ? "block text-eyebrow text-success" : "block text-eyebrow text-muted-foreground"}>{status === "saving" ? "Saving checks…" : "Checks saved."}</output> : null}
    {status === "stale" ? <Alert id={`${help}-error`} variant="warning">{STALE}</Alert> : null}
    {status === "failed" ? <Alert id={`${help}-error`} variant="destructive">{error}</Alert> : null}
  </TaskStatement>;
}

function failure(reason: "access" | "limited" | "unconfirmed" | "invalid"): string {
  switch (reason) {
    case "access": return "You need permission to edit these checks. Sign in or ask a workspace owner.";
    case "limited": return "The task reached a limit. The checks weren’t saved.";
    case "invalid":
    case "unconfirmed": return "Couldn’t confirm that the checks were saved. Your edits are still here.";
  }
}
