"use client";

import { Alert, Select, SelectContent, SelectItem, SelectValue } from "@agentsfleet/design-system";
import { ChatComposerModel } from "../shared/chat/ChatComposerFrame";
import { FleetEffortSelect } from "./FleetEffortSelect";
import { useFleetModelChoice } from "./FleetModelContext";

const MODEL_LABEL = "Fleet model";
const EMPTY = "No models available";
const LOADING = "Loading models…";
const SAVING = "Saving model…";
const OPTION_STYLE = "min-h-9 wrap-anywhere text-label leading-label pointer-coarse:min-h-11";

export function FleetModelSelect({label}: {label: string}) {
  const choice = useFleetModelChoice();
  if (!choice) return <ChatComposerModel>{label}</ChatComposerModel>;
  const models = choice.models.filter(model => model.eligibility.runtime && model.ref !== choice.defaultOption?.modelRef);
  return <div className="@container/model-choice flex min-w-9 max-w-full grow basis-9 flex-wrap items-center gap-sm pointer-coarse:min-w-11">
    <Select value={choice.selected ?? ""} disabled={choice.changing || choice.disabled} onValueChange={choice.select}
      onOpenChange={open => {if (open) choice.open?.();}}>
      <ChatComposerModel select aria-label={MODEL_LABEL} aria-description={choice.label} title={choice.label}><SelectValue placeholder={choice.label}>{choice.label}</SelectValue></ChatComposerModel>
      <SelectContent align="start" className="max-w-[var(--radix-select-content-available-width)] min-w-[var(--radix-select-trigger-width)] motion-reduce:animate-none">
        {choice.defaultOption && <SelectItem value={choice.defaultOption.ref} className={OPTION_STYLE}>{choice.defaultOption.label}</SelectItem>}
        {models.map(model => <SelectItem key={model.ref} value={model.ref} className={OPTION_STYLE}>{model.label}</SelectItem>)}
        {!models.length && !choice.defaultOption?.modelRef ? <SelectItem value="unavailable" disabled><span data-chat-loading={choice.loading}>{choice.loading ? LOADING : EMPTY}</span></SelectItem> : null}
      </SelectContent>
    </Select>
    <FleetEffortSelect choice={choice} />
    {choice.changing
      ? <output data-chat-loading="true" className="text-eyebrow leading-eyebrow text-muted-foreground">{choice.effort?.saving ? "Saving effort…" : SAVING}</output> : null}
    {choice.error ? <Alert variant="destructive" className="w-full wrap-anywhere px-lg py-md">{choice.error}</Alert> : null}
  </div>;
}
