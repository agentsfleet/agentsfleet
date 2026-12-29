"use client";

import { useRef, useState } from "react";
import {
  Button, Popover, PopoverContent, PopoverTrigger,
  Tooltip, TooltipContent, TooltipTrigger,
} from "@agentsfleet/design-system";
import { AiAppIcon, AiAppMarks } from "@agentsfleet/design-system/ai-app-icon";
import { AI_APPS, SETUP_PROMPT, aiAppValue, type AiApp } from "@agentsfleet/design-system/ai-setup";
import { ArrowRightIcon, CheckCircleIcon, CopyIcon } from "@phosphor-icons/react/ssr";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";

const COPY_LABEL = "Connect your AI agent";
const COPY_FAILURE = "Couldn’t copy. Select the text below.";

export default function SetupControls({resource, inline}: {
  resource: string; inline?: boolean;
}) {
  if (inline) return <SetupAction resource={resource} inline />;
  return <div className="@container/setup">
    <SetupAction resource={resource} />
  </div>;
}

function SidebarAction() {
  return <>
    <span className="flex w-full max-w-12 shrink-0 items-center @min-[176px]/setup:max-w-16">
      <AiAppMarks className="!h-auto !w-full" />
    </span>
    <span className="hidden items-center gap-2 @min-[176px]/setup:flex">
      Copy prompt <CopyIcon aria-hidden="true" />
    </span>
  </>;
}

function useSetupCopy() {
  const [status, setStatus] = useState("");
  const latest = useRef(0);
  function clearStatus() {
    latest.current++;
    setStatus("");
  }
  async function copy(text: string, target: AiApp, message: string) {
    clearStatus();
    const attempt = latest.current;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      if (attempt === latest.current) setStatus(COPY_FAILURE);
      return;
    }
    if (attempt === latest.current) setStatus(message);
    captureProductEvent(EVENTS.ai_app_setup_used, {app: target});
  }

  return {status, clearStatus, copy};
}

function SetupAction({resource, inline = false}: {
  resource: string; inline?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [details, setDetails] = useState(inline);
  const {status, clearStatus, copy} = useSetupCopy();
  const [app, setApp] = useState<typeof AI_APPS[number]>(AI_APPS[0]);
  const prompt = `${SETUP_PROMPT} Use only this deployment’s MCP server: ${resource}`;
  const value = details ? aiAppValue(app.id, resource) : prompt;
  const label = app.id === "grok_build" ? "Copy configuration" : app.id === "claude_code" ? "Copy command" : "Copy server URL";

  const trigger = <PopoverTrigger asChild>
    <Button type="button" variant={inline ? "link" : "outline"}
      aria-label={inline ? undefined : `Copy prompt — ${COPY_LABEL}`}
      className={inline ? "ph-no-capture px-0 text-label" :
        "ph-no-capture min-h-11 w-full gap-0 rounded-full border-transparent bg-transparent px-0 py-0 text-label @min-[176px]/setup:justify-between @min-[176px]/setup:border-border @min-[176px]/setup:bg-card @min-[176px]/setup:pr-3 @min-[176px]/setup:pl-1.5"}
      onClick={() => {
        if (open) return;
        setDetails(inline);
        setApp(AI_APPS[0]);
        if (inline) clearStatus();
        else void copy(prompt, "other", "Copied. Paste into your AI app.");
      }}>
      {inline ? "Connect your AI app" : <SidebarAction />}
    </Button>
  </PopoverTrigger>;

  return <Popover open={open} onOpenChange={setOpen}>
    {inline ? trigger : <Tooltip>
      <TooltipTrigger asChild>{trigger}</TooltipTrigger>
      <TooltipContent side="right">{COPY_LABEL}</TooltipContent>
    </Tooltip>}
    <PopoverContent aria-label="AI app setup" align={inline ? "center" : "start"} sideOffset={10}
      className="ph-no-capture grid max-h-[var(--radix-popover-content-available-height)] w-92 gap-4 overflow-y-auto rounded-2xl p-4">
      {details && <>
        <AppChoices selected={app.id} choose={item => {setApp(item); clearStatus();}} />
        <p className="leading-relaxed text-muted-foreground">{app.hint}</p>
      </>}
      <CopyStatus status={status} />
      <SetupPreview value={value} reveal={details || status === COPY_FAILURE} />
      {details ? <Button type="button" onClick={() => void copy(value, app.id, "Copied")}>
        <CopyIcon aria-hidden="true" />{label}
      </Button> : <Button type="button" variant="outline" onClick={() => {setDetails(true); clearStatus();}}>
        Manual setup <ArrowRightIcon aria-hidden="true" />
      </Button>}
    </PopoverContent>
  </Popover>;
}

function SetupPreview({value, reveal}: {value: string; reveal: boolean}) {
  const preview = <code className="block select-all rounded-lg border border-border bg-muted p-3 font-mono text-label leading-relaxed wrap-anywhere">{value}</code>;
  if (reveal) return preview;
  return <details className="group/prompt min-w-0">
    <summary className="cursor-pointer rounded-md text-label font-medium text-muted-foreground hover:text-foreground">
      <span className="group-open/prompt:hidden">Show prompt</span>
      <span className="hidden group-open/prompt:inline">Hide prompt</span>
    </summary>
    <div className="mt-3">{preview}</div>
  </details>;
}

function CopyStatus({status}: {status: string}) {
  return <output className="flex items-start gap-2 font-medium leading-normal empty:hidden">
    {status && status !== COPY_FAILURE && <CheckCircleIcon aria-hidden="true" size={18} className="mt-px shrink-0 text-primary" />}
    {status}
  </output>;
}

function AppChoices({selected, choose}: {selected: AiApp; choose: (item: typeof AI_APPS[number]) => void}) {
  return <fieldset className="grid min-w-0 grid-cols-3 gap-2">
    <legend className="mb-3 text-body font-semibold">Choose your app</legend>
    {AI_APPS.map(item => <Button key={item.id} type="button" aria-pressed={selected === item.id}
      variant="outline" className="h-auto min-h-16 flex-col gap-1.5 whitespace-normal rounded-xl px-0 py-2 text-label leading-label aria-pressed:border-primary aria-pressed:bg-muted aria-pressed:ring-1 aria-pressed:ring-primary [&_svg]:size-5"
      onClick={() => choose(item)}>
      <AiAppIcon app={item.id} />{item.name}
    </Button>)}
  </fieldset>;
}
