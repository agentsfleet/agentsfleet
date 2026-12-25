import { RUN_STARTED } from "@/components/domain/activity/replies/fleet-reply-content";

export function ChatReplyProgress({label, activity}: {label: string; activity?: string}) {
  const current = activity ?? label;
  return <output aria-label={current} className="flex h-lh items-center gap-md text-conversation leading-conversation text-info">
    <span className="chat-reply-dots" aria-hidden="true"><span /><span /><span /></span>
    <span className={activity === RUN_STARTED ? "fleet-run-start" : undefined} data-chat-loading="true">{current}</span>
  </output>;
}
