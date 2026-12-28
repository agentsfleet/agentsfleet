"use client";

import { Button, Select, SelectContent, SelectItem, SelectValue } from "@agentsfleet/design-system";
import { effortLabel, EffortSchema } from "@/lib/api/workspace-models";
import { ChatComposerModel } from "../shared/chat/ChatComposerFrame";
import type { FleetModelChoice } from "./FleetModelContext";

const INHERIT = "default";
const OPTION_STYLE = "min-h-9 wrap-anywhere text-label leading-label pointer-coarse:min-h-11";

/** The daemon supplies the levels with the existing model list. */
export function FleetEffortSelect({choice}: {choice: FleetModelChoice}) {
  const setting = choice.effort;
  if (!setting || choice.loading || (choice.models.length === 0 && choice.error)) return null;
  const ref = choice.selected === choice.defaultOption?.ref ? choice.defaultOption?.modelRef : choice.selected;
  const profile = choice.models.find(model => model.ref === ref)?.reasoning;
  const override = setting.override;
  if (override === undefined && !profile) return null;
  const stale = override !== undefined &&
    (setting.modelRef !== undefined && setting.modelRef !== ref || !profile?.levels.includes(override));
  const inherited = profile?.effective_default;
  const inheritedValid = inherited === undefined || profile?.levels.includes(inherited);
  const current = stale ? undefined : override ?? (inheritedValid ? inherited : undefined);
  const label = current === undefined ? "Unavailable" : effortLabel[current];
  const reset = inherited === undefined ? "Use model default" : `Use model default · ${effortLabel[inherited]}`;
  return <>
    {profile ? <Select value={stale ? "" : override ?? INHERIT} disabled={choice.changing || choice.disabled}
      onValueChange={value => {
        if (value === INHERIT) setting.select(undefined);
        else {
          const parsed = EffortSchema.safeParse(value);
          if (parsed.success && profile.levels.includes(parsed.data)) setting.select(parsed.data);
        }
      }}>
      <ChatComposerModel select aria-label="Reasoning effort" aria-description={label} title={`Effort · ${label}. Applies to new runs.`}>
        <SelectValue placeholder={label}>{label}</SelectValue>
      </ChatComposerModel>
      <SelectContent align="start" className="max-w-[var(--radix-select-content-available-width)] motion-reduce:animate-none">
        {profile.levels.map(level => <SelectItem key={level} value={level} className={OPTION_STYLE}>
          {effortLabel[level]}{level === inherited ? " · Default" : ""}
        </SelectItem>)}
        {override !== undefined && inheritedValid ? <SelectItem value={INHERIT} className={OPTION_STYLE}>{reset}</SelectItem> : null}
      </SelectContent>
    </Select> : null}
    {stale ? <div role="status" className="w-full text-label text-muted-foreground">
      {effortLabel[override]} is no longer available for this model.
      {!profile && inheritedValid ? <Button size="sm" variant="ghost" disabled={choice.changing || choice.disabled} onClick={() => setting.select(undefined)}>{reset}</Button> : null}
    </div> : null}
    {!inheritedValid && override === undefined
      ? <div role="status" className="w-full text-label text-muted-foreground">The model default is unavailable. Choose an effort.</div>
      : null}
  </>;
}
