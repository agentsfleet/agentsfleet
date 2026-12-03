"use client";

import type { DurableTaskDetail, DurableTaskStatement } from "@/lib/api/tasks";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Alert, Button, Label, List, ListItem, Section, Textarea } from "@agentsfleet/design-system";
import { editDurableTaskStatements } from "@/lib/api/tasks";
import { TaskStatement } from "./TaskStatement";

type Props = {workspaceId: string; fleetId: string; detail: DurableTaskDetail; enabled: boolean; readOnly: boolean; onChanged: () => void};
type Status = {kind: "idle" | "saving" | "stale"} | {kind: "failed"; message: string};

const TERMINAL = ["done", "cancelled", "exhausted"];
const STALE = "The task changed while you were editing its checks. Review your edits and save again.";

/** A task's completion statements; a person rewords them with one `PATCH F/durable_tasks/{id}` against the generation they read. */
export function DurableTaskStatements({workspaceId, fleetId, detail, enabled, readOnly, onChanged}: Props) {
  const id = useId();
  const [editing, setEditing] = useState<readonly DurableTaskStatement[] | null>(null);
  const {firstStatement, editButton} = useStatementFocus(editing !== null);
  const [status, setStatus] = useState<Status>({kind: "idle"});
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => active.current?.abort(), []);
  const editable = !readOnly && !TERMINAL.includes(detail.context.state);
  const save = async (questions: readonly DurableTaskStatement[]): Promise<void> => {
    if (active.current) return;
    const pending = new AbortController();
    active.current = pending;
    setStatus({kind: "saving"});
    const result = await editDurableTaskStatements(workspaceId, fleetId, detail, questions, pending.signal);
    active.current = null;
    if (pending.signal.aborted) return;
    if (result.kind === "confirmed") {setEditing(null); setStatus({kind: "idle"}); onChanged(); return;}
    if (result.reason !== "changed") {setStatus({kind: "failed", message: failure(result.reason)}); return;}
    // Another edit won: read the task again, and leave this person's words where they are.
    setStatus({kind: "stale"});
    onChanged();
  };
  return <Section className="block space-y-xs">
    <h3 className="text-label font-semibold leading-label text-text-dim">Completion checks</h3>
    {editing ? <form className="space-y-md" aria-label="Edit completion checks" aria-describedby={`${id}-help`} onSubmit={event => {event.preventDefault(); void save(editing);}}>
      <p id={`${id}-help`} className="text-muted-foreground">The fleet marks this task complete when every check passes.</p>
      {editing.map((statement, index) => <div key={statement.name} className="space-y-xs">
        <Label htmlFor={`${id}-${index}`}>Check {index + 1}</Label>
        <Textarea id={`${id}-${index}`} ref={index === 0 ? firstStatement : undefined} rows={2} value={statement.question.instructions} disabled={status.kind === "saving"}
          onChange={event => {
            const instructions = event.currentTarget.value;
            setEditing(editing.map((row, at) => at === index ? {...row, question: {...row.question, instructions}} : row));
          }} />
      </div>)}
      <div className="flex flex-wrap gap-md">
        <Button type="submit" size="compact" wrap
          disabled={!enabled || status.kind === "saving" || editing.some(row => row.question.instructions.trim() === "")}>
          {status.kind === "saving" ? "Saving checks…" : "Save checks"}</Button>
        <Button type="button" variant="ghost" size="compact" disabled={status.kind === "saving"}
          onClick={() => {setEditing(null); setStatus({kind: "idle"});}}>Discard edits</Button>
      </div>
    </form> : <>
      <CompletionCheckList questions={detail.context.questions} />
      {editable ? <Button ref={editButton} variant="ghost" size="compact" className="pointer-coarse:min-h-11" wrap disabled={!enabled} onClick={() => setEditing(detail.context.questions)}>Edit completion checks</Button> : null}
    </>}
    {status.kind === "stale" ? <Alert variant="warning" className="wrap-anywhere px-lg py-md">{STALE}</Alert> : null}
    {status.kind === "failed" ? <Alert variant="destructive" className="wrap-anywhere px-lg py-md">{status.message}</Alert> : null}
  </Section>;
}

function CompletionCheckList({questions}: {questions: readonly DurableTaskStatement[]}) {
  return (
    <List variant="plain" className="space-y-md">
      {questions.map((statement, index) => (
        <ListItem key={statement.name}>
          <TaskStatement number={index + 1} statement={statement} />
        </ListItem>
      ))}
    </List>
  );
}

function useStatementFocus(editing: boolean) {
  const firstStatement = useRef<HTMLTextAreaElement>(null);
  const editButton = useRef<HTMLButtonElement>(null);
  const wasEditing = useRef(false);
  useLayoutEffect(() => {
    if (editing) firstStatement.current?.focus({preventScroll: true});
    if (wasEditing.current && !editing) editButton.current?.focus({preventScroll: true});
    wasEditing.current = editing;
  }, [editing]);
  return {firstStatement, editButton};
}

function failure(reason: "access" | "limited" | "unconfirmed" | "invalid"): string {
  switch (reason) {
    case "access": return "You need permission to edit these checks. Sign in or ask a workspace owner.";
    case "limited": return "The task reached a limit. The checks weren’t saved.";
    case "invalid":
    case "unconfirmed": return "Couldn’t confirm that the checks were saved. Your edits are still here.";
  }
}
