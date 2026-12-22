import { RUN_STARTED } from "@/components/domain/activity/replies/fleet-reply-content";

export function RunStartLabel({activity, held = false}: {activity: string; held?: boolean}) {
  return activity === RUN_STARTED && !held
    ? <span className="fleet-run-start" data-chat-loading="true">{activity}</span> : activity;
}

export function ChatReplyProgress({label, activity}: {label: string; activity?: string}) {
  const current = activity ?? label;
  return <output aria-label={current} className="flex h-lh items-center gap-md text-conversation leading-conversation text-info">
    <span className="chat-reply-dots" aria-hidden="true"><span /><span /><span /></span>
    {activity === RUN_STARTED ? <RunStartLabel activity={activity} /> : <span data-chat-loading="true">{current}</span>}
  </output>;
}
