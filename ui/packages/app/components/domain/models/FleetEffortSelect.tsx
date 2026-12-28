"use client";

import { Button, Select, SelectContent, SelectItem, SelectValue } from "@agentsfleet/design-system";
import { effortLabel } from "@/lib/api/workspace-models";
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
  const disabled = choice.changing || choice.disabled;
  if (!profile) return override === undefined ? null : (
    <Button size="sm" variant="ghost" disabled={disabled} onClick={() => setting.select(undefined)}>Use model default</Button>
  );

  const inherited = profile.effective_default;
  const supported = override !== undefined && profile.levels.includes(override);
  const display = supported ? effortLabel[override] : `${effortLabel[inherited]} · Default`;
  // An unavailable saved choice runs at the effective level. Keep the
  // inheritance action selectable so it also clears the old preference.
  const selection = override === undefined ? INHERIT : supported ? override : inherited;
  return <Select value={selection} disabled={disabled} onValueChange={value => {
    if (value === INHERIT) setting.select(undefined);
    else {
      const level = profile.levels.find(level => level === value);
      if (level !== undefined) setting.select(level);
    }
  }}>
    <ChatComposerModel select aria-label="Reasoning effort" aria-description={display} title={`Effort · ${display}. Applies to new runs.`}>
      <SelectValue>{display}</SelectValue>
    </ChatComposerModel>
    <SelectContent align="start" className="max-w-[var(--radix-select-content-available-width)] motion-reduce:animate-none">
      <SelectItem value={INHERIT} className={OPTION_STYLE}>Use model default · {effortLabel[inherited]}</SelectItem>
      {profile.levels.map(level => <SelectItem key={level} value={level} className={OPTION_STYLE}>{effortLabel[level]}</SelectItem>)}
    </SelectContent>
  </Select>;
}
