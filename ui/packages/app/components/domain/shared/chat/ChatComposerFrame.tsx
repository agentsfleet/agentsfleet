"use client";

import type { ComponentProps, ReactNode, RefObject } from "react";
import { useEffect, useRef } from "react";
import { ComposerPrimitive } from "@assistant-ui/react";
import { DashboardPanel, SelectTrigger, Textarea } from "@agentsfleet/design-system";
import { CpuIcon } from "@phosphor-icons/react/ssr";
import { ComposerQuote } from "./ChatQuote";

type ModelProps = { children: ReactNode; select?: false } | ({ select: true } & Omit<ComponentProps<typeof SelectTrigger>, "appearance" | "className">);

/** Callers choose whether the model is editable; typography belongs here. */
export function ChatComposerModel({ children, select, ...trigger }: ModelProps) {
  const content = <span className="flex min-w-0 items-center gap-sm sm:gap-md"><CpuIcon size={14} className="shrink-0" aria-hidden="true" /><span data-composer-part="model-name" className="min-w-0 truncate font-semibold @max-[5rem]/model-choice:sr-only">{children}</span></span>;
  return select ? <SelectTrigger {...trigger} appearance="composer" data-composer-part="model">{content}</SelectTrigger>
    : <span data-composer-part="model" className="min-w-0 font-sans text-eyebrow leading-label text-muted-foreground">{content}</span>;
}

export function ChatComposerHint() {
  return <div data-composer-part="hint" className="mt-md flex items-center justify-between gap-lg px-sm font-sans text-eyebrow font-normal leading-eyebrow text-text-dim">
    <span className="min-w-0">Enter to send · Shift + Enter for a new line</span>
  </div>;
}

type Props = {
  id?: string; label: string;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  disabled: boolean;
  children?: ReactNode; toolbar: ReactNode; actions: ReactNode; input: ReactNode;
};

/** Both chat purposes use the same input, focus lifecycle and height limits. */
export function ChatComposerFrame({id, label, inputRef, disabled, children, toolbar, actions, input}: Props) {
  useComposerFocus(inputRef, disabled);
  return <DashboardPanel asChild padding="none" className="fleet-composer-surface relative min-h-0 shrink-0 rounded-lg bg-card px-sm pt-xl pb-lg transition-colors duration-snap ease-snap focus-within:border-border-strong motion-reduce:transition-none summary:px-xl">
    <ComposerPrimitive.Root id={id} className="flex min-h-0 flex-col gap-sm" aria-label={label}>
      <ComposerQuote />
      {children}
      <div className="flex min-h-chat-input flex-row items-stretch">
        {input}
      </div>
      <div className="mt-md flex min-w-0 flex-wrap items-center gap-sm">
        {toolbar}
        <div className="ml-auto flex shrink-0 items-center gap-sm">{actions}</div>
      </div>
    </ComposerPrimitive.Root>
  </DashboardPanel>;
}

export function ChatComposerInput({inputRef, placeholder, disabled, blockSend, ...fieldProps}:
  Pick<Props, "inputRef" | "disabled"> & {placeholder: string; blockSend?: boolean} & ComponentProps<typeof Textarea>) {
  // The chat frame leaves less room for a draft when the window is short.
  return (<ComposerPrimitive.Input asChild placeholder={placeholder} submitMode={blockSend ? "none" : "enter"} disabled={disabled}>
          <Textarea appearance="composer" {...fieldProps} ref={inputRef} aria-label={placeholder} rows={2}
            className="field-sizing-content min-h-chat-input max-h-[min(12rem,30dvh,30cqh)] flex-1 resize-none overflow-y-auto px-sm py-0 font-normal" />
        </ComposerPrimitive.Input>);
}

function useComposerFocus(input: RefObject<HTMLTextAreaElement | null>, disabled: boolean): void {
  const previous = useRef<boolean | null>(null);
  useEffect(() => {
    const initial = previous.current === null;
    const wasDisabled = previous.current;
    previous.current = disabled;
    const field = input.current;
    if (!field || disabled) return;
    const active = field.ownerDocument.activeElement;
    const available = active === field.ownerDocument.body || field.closest("form")?.contains(active);
    const overlay = active?.closest('[role="menu"], [role="dialog"]');
    const initialAvailable = !overlay || overlay.contains(field);
    if ((initial && initialAvailable) || (wasDisabled && available)) field.focus({preventScroll: true});
  }, [input, disabled]);
}
