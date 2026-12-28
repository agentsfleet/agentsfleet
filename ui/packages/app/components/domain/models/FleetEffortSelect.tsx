"use client";

import { Button, Select, SelectContent, SelectItem, SelectValue } from "@agentsfleet/design-system";
import { effortLabel, MODEL_DEFAULT_UNAVAILABLE, modelDefaultUnavailable } from "@/lib/api/workspace-models";
import { ChatComposerModel } from "../shared/chat/ChatComposerFrame";
import type { FleetModelChoice } from "./FleetModelContext";

const INHERIT = "default";
const OPTION_STYLE = "min-h-9 wrap-anywhere text-label leading-label pointer-coarse:min-h-11";

/** The daemon supplies the levels with the existing model list. */
export function FleetEffortSelect({choice}: {choice: FleetModelChoice}) {
  const setting = choice.effort;
  if (!setting || choice.loading || (choice.models.length === 0 && choice.error)) return null;
  const ref = choice.selected === choice.defaultOption?.ref ? choice.defaultOption.modelRef : choice.selected;
  const profile = choice.models.find(model => model.ref === ref)?.reasoning;
  const override = setting.override;
  if (override === undefined && !profile) return null;
  const stale = override !== undefined &&
    (setting.modelRef !== undefined && setting.modelRef !== ref || !profile?.levels.includes(override));
  const inherited = profile?.effective_default;
  const defaultUnavailable = modelDefaultUnavailable(profile);
  const current = stale ? undefined : override ?? (defaultUnavailable ? undefined : inherited);
  const label = current === undefined ? "Unavailable" : effortLabel[current];
  const selection = current === undefined ? "" : override ?? INHERIT;
  const display = selection === INHERIT ? `${label} · Default` : label;
  return <>
    {profile ? <Select value={selection} disabled={choice.changing || choice.disabled}
      onValueChange={value => {
        if (value === INHERIT) setting.select(undefined);
        else {
          const level = profile.levels.find(level => level === value);
          if (level !== undefined) setting.select(level);
        }
      }}>
      <ChatComposerModel select aria-label="Reasoning effort" aria-description={display} title={`Effort · ${display}. Applies to new runs.`}>
        <SelectValue placeholder={display}>{display}</SelectValue>
      </ChatComposerModel>
      <SelectContent align="start" className="max-w-[var(--radix-select-content-available-width)] motion-reduce:animate-none">
        {!defaultUnavailable || override !== undefined
          ? <SelectItem value={INHERIT} className={OPTION_STYLE}>
            {defaultUnavailable ? "Clear saved effort" : `Use model default · ${effortLabel[profile.effective_default]}`}
          </SelectItem>
          : null}
        {profile.levels.map(level => <SelectItem key={level} value={level} className={OPTION_STYLE}>{effortLabel[level]}</SelectItem>)}
      </SelectContent>
    </Select> : null}
    {stale ? <div className="w-full text-label text-muted-foreground">
      <output>{effortLabel[override]} is no longer available for this model.</output>
      {!profile ? <Button size="sm" variant="ghost" disabled={choice.changing || choice.disabled} onClick={() => setting.select(undefined)}>Use model default</Button> : null}
    </div> : null}
    {defaultUnavailable && override === undefined
      ? <output className="w-full text-label text-muted-foreground">{MODEL_DEFAULT_UNAVAILABLE}</output>
      : null}
  </>;
}
