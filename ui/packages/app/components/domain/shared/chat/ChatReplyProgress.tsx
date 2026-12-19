export function ChatReplyProgress({label, activity}: {label: string; activity?: string}) {
  if (activity) return <output aria-label={activity} className="block text-conversation leading-conversation text-info">{activity}</output>;
  return <output aria-label={label} className="flex h-lh items-center gap-md text-text-subtle">
    <span className="chat-reply-dots" aria-hidden="true"><span /><span /><span /></span>
    <span data-chat-loading="true" className="text-body-sm font-semibold">{label}</span>
  </output>;
}
