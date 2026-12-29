import { memo, type KeyboardEvent, type RefObject } from "react";
import { Checkbox, cn } from "@agentsfleet/design-system";
import { SWITCHER_ROW_CLASS } from "@/components/shared/switcher-styles";

type ChoiceProps = {
  baseId: string;
  visible: readonly string[];
  checked: readonly string[];
  disabled: boolean;
  search: RefObject<HTMLInputElement | null>;
  toggle: (name: string) => void;
};

export function RepositoryChoices({baseId, visible, checked, disabled, search, toggle}: ChoiceProps) {
  const selected = new Set(checked.map(name => name.toLowerCase()));
  return (
    <ul aria-label="GitHub repositories" className="list-none">
      {visible.map((name, index) => (
        <RepositoryRow key={name} name={name} index={index} itemId={`${baseId}-repo-${index}`}
          isChecked={selected.has(name.toLowerCase())} disabled={disabled} search={search} toggle={toggle} />
      ))}
    </ul>
  );
}

type RowProps = Pick<ChoiceProps, "disabled" | "search" | "toggle"> & {
  name: string;
  index: number;
  itemId: string;
  isChecked: boolean;
};

const RepositoryRow = memo(function RepositoryRow({name, index, itemId, isChecked, disabled, search, toggle}: RowProps) {
  return (
    <li className="relative flex items-center">
      <Checkbox
        id={itemId}
        data-repo-checkbox="true"
        onKeyDown={event => navigateDirectory(event, search.current, index)}
        checked={isChecked}
        disabled={disabled}
        onCheckedChange={() => toggle(name)}
        className="absolute left-lg size-4 rounded-xs data-[state=unchecked]:border-muted-foreground focus-visible:ring-0 focus-visible:ring-offset-0"
      />
      <label htmlFor={itemId} className={cn(SWITCHER_ROW_CLASS,
        "w-full cursor-pointer wrap-anywhere py-sm pl-10 peer-focus:bg-muted peer-focus-visible:outline-2 peer-focus-visible:outline-foreground",
      )}>
        {name}
      </label>
    </li>
  );
});

export function navigateDirectory(event: KeyboardEvent<HTMLInputElement | HTMLButtonElement>, search: HTMLInputElement | null, index: number | null) {
  if (event.nativeEvent.isComposing) return;
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && !(index === null && event.key === "Enter")) return;
  event.preventDefault();
  const boxes = event.currentTarget.form?.querySelectorAll<HTMLElement>('[data-repo-checkbox="true"]');
  const down = event.key !== "ArrowUp";
  const next = index === null ? boxes?.[down ? 0 : boxes.length - 1] : boxes?.[index + (down ? 1 : -1)];
  (next ?? search)?.focus();
}
