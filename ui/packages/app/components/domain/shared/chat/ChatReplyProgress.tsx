export function ChatReplyProgress({label}: {label: string}) {
  return <output aria-label={label} className="flex h-lh items-center gap-md text-text-subtle">
    <span className="chat-reply-dots" aria-hidden="true"><span /><span /><span /></span>
    <span data-chat-loading="true" className="text-body-sm font-semibold">{label}</span>
  </output>;
}
