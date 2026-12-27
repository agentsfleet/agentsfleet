"use client";

import type { ReactNode } from "react";
import { createContext, useContext, useEffect, useState } from "react";
import {
  Button, Popover, PopoverContent, PopoverTrigger, Select, SelectContent, SelectItem, SelectTrigger,
  SelectValue, Tooltip, TooltipContent, TooltipTrigger,
} from "@agentsfleet/design-system";
import { AI_APPS, SETUP_PROMPT, aiAppValue, readResource, type AiApp } from "@agentsfleet/design-system/ai-setup";
import { CopyIcon } from "@phosphor-icons/react/ssr";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";

const Resource = createContext<string | null>(null);
const COPY_LABEL = "Connect your AI agent";

export function AiSetupProvider({children}: {children: ReactNode}) {
  const [resource, setResource] = useState<string | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    void fetch("/api/ai-apps", {signal: controller.signal})
      .then(readResource)
      .then(setResource)
      .catch(() => setResource(null));
    return () => controller.abort();
  }, []);
  return <Resource value={resource}>{children}</Resource>;
}

export function AiSetup({collapsed, inline}: {collapsed?: boolean; inline?: boolean}) {
  const resource = useContext(Resource);
  if (!resource) return null;
  if (inline) return <div className="flex flex-wrap items-center gap-x-sm text-label text-muted-foreground">
    Ask a fleet from your AI app.
    <SetupAction resource={resource} inline />
    <SetupAction resource={resource} inline manual />
  </div>;
  return <SetupAction resource={resource} collapsed={collapsed} />;
}

function useSetupCopy() {
  const [status, setStatus] = useState("");
  async function copy(text: string, target: AiApp, message: string) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      setStatus("Couldn’t copy. Select the text and copy it yourself.");
      return;
    }
    setStatus(message);
    captureProductEvent(EVENTS.ai_app_setup_used, {app: target});
  }

  return {status, setStatus, copy};
}

function SetupAction({resource, collapsed, inline, manual = false}: {
  resource: string; collapsed?: boolean; inline?: boolean; manual?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [details, setDetails] = useState(manual);
  const {status, setStatus, copy} = useSetupCopy();
  const [app, setApp] = useState<typeof AI_APPS[number]>(AI_APPS[0]);
  const prompt = `${SETUP_PROMPT} Use only this deployment’s MCP server: ${resource}`;
  const value = details ? aiAppValue(app.id, resource) : prompt;
  const label = app.id === "cursor" ? "Copy configuration" : app.id === "claude_code" ? "Copy command" : "Copy server URL";

  const trigger = <PopoverTrigger asChild>
    <Button type="button" variant={inline ? "link" : "ghost"}
      aria-label={manual ? "Manual setup" : inline ? "Copy setup prompt" : COPY_LABEL}
      className={inline ? "ph-no-capture px-0 text-label" : "ph-no-capture min-h-11 w-full px-sm text-label"}
      onClick={() => {
        if (open) return;
        setDetails(manual);
        setStatus("");
        setApp(AI_APPS[0]);
        if (!manual) void copy(prompt, "other", "Setup prompt copied — paste into your agent");
      }}>
      {!inline && <CopyIcon aria-hidden="true" />}
      {!collapsed && (manual ? "Manual setup" : inline ? "Copy setup prompt" : "Connect your AI agent")}
    </Button>
  </PopoverTrigger>;

  return <Popover open={open} onOpenChange={setOpen}>
    {inline ? trigger : <Tooltip>
      <TooltipTrigger asChild>{trigger}</TooltipTrigger>
      <TooltipContent side="right">{COPY_LABEL}</TooltipContent>
    </Tooltip>}
    <PopoverContent aria-label="AI app setup" className="ph-no-capture grid max-h-[var(--radix-popover-content-available-height)] w-80 gap-md overflow-y-auto">
      <output className="empty:hidden">{status}</output>
      {details && <>
        <Select value={app.id} onValueChange={id => {
          for (const item of AI_APPS) if (item.id === id) setApp(item);
          setStatus("");
        }}>
          <SelectTrigger aria-label="AI app"><SelectValue /></SelectTrigger>
          <SelectContent>{AI_APPS.map(item => <SelectItem key={item.id} value={item.id}>{item.name}</SelectItem>)}</SelectContent>
        </Select>
        <p>{app.hint}</p>
      </>}
      <code className="select-all rounded-sm bg-muted p-sm font-mono text-label wrap-anywhere">{value}</code>
      {details ? <Button type="button" variant="outline" onClick={() => void copy(value, app.id, "Copied")}>
        <CopyIcon aria-hidden="true" />{label}
      </Button> : <Button type="button" variant="outline" onClick={() => {setDetails(true); setStatus("");}}>Manual setup</Button>}
    </PopoverContent>
  </Popover>;
}
