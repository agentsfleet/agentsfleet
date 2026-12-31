"use client";

import type { ChangeEvent, KeyboardEvent, RefObject } from "react";
import type { NativeFleetSummary } from "@/lib/api/fleet-detail";
import { LoadMoreFleets } from "@/components/shared/LoadMoreFleets";
import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { usePathname } from "next/navigation";
import { useAui, useAuiState } from "@assistant-ui/react";
import { DashboardPanel, SectionLabel, SuggestionList } from "@agentsfleet/design-system";
import { ChatComposerInput } from "@/components/domain/shared/chat/ChatComposerFrame";
import { FleetListSchema } from "@/lib/api/fleet-detail";
import { AGENTSFLEET_STATUS } from "@/lib/api/fleets-types";
import { fleetsPath } from "@/lib/api/fleet-paths";
import { useRecentPage } from "@/lib/api/use-recent-page";
import { useEveryPage } from "@/lib/api/use-every-page";
import { activeFleetMention } from "@/lib/chat-address";
import { workspaceIdFromPath } from "@/lib/workspace-routes";

type Props = {inputRef: RefObject<HTMLTextAreaElement | null>; placeholder: string; disabled: boolean};
/** `inline`: a chosen fleet is mentioned where the caret is, never made the message's recipient. */
type AddressProps = Props & {inline: boolean; answeringQuestion?: boolean; blockSend?: boolean};
type Picker = ReturnType<typeof useFleetAddress>;
type KeyControls = {
  open: boolean; inputRef: Props["inputRef"]; choices: readonly NativeFleetSummary[]; selected: number;
  choose: (name: string) => void; dismiss: () => void; move: (index: number) => void;
};

const EMPTY = {items: [], loading: true, more: false, error: null};
const emptySnapshot = () => EMPTY;
const emptySubscribe = () => () => {};

export function FleetAddressInput({inline, answeringQuestion, ...props}: AddressProps) {
  const workspace = workspaceIdFromPath(usePathname());
  const picker = useFleetAddress(props, inline, answeringQuestion ? null : workspace);
  const listId = useId();
  const listRef = useRef<HTMLDivElement>(null);
  const activeId = picker.open && picker.selected >= 0 ? `${listId}-${picker.selected}` : undefined;
  useEffect(() => {
    const row = activeId && listRef.current?.ownerDocument.getElementById(activeId);
    if (row) row.scrollIntoView({block: "nearest"});
  }, [activeId]);

  return <div className="flex min-w-0 flex-1" onKeyDownCapture={picker.keyDown}
    onFocus={event => {picker.focus(true); if (event.target instanceof HTMLTextAreaElement) picker.caret(event.target);}} onBlur={event => {if (!event.currentTarget.contains(event.relatedTarget)) picker.focus(false);}}>
    <ChatComposerInput {...props}
      aria-autocomplete={answeringQuestion ? undefined : "list"} aria-controls={picker.open ? listId : undefined} aria-activedescendant={activeId}
      onSelect={event => picker.caret(event.currentTarget)} onChange={picker.change} />
    {picker.open ? <DashboardPanel padding="none" className="absolute -inset-x-px bottom-full z-20 max-h-[32dvh] overflow-y-auto rounded-md border border-border bg-card p-md text-foreground shadow-floating" ref={listRef}>
      <SectionLabel variant="navigation" className="block px-md py-sm text-eyebrow font-semibold text-muted-foreground">Workspace fleets</SectionLabel>
      <SuggestionList id={listId} label="Workspace fleets" active={picker.selected} onChoose={picker.choose}
        options={picker.choices.map(fleet => ({key: fleet.id, value: fleet.name, label: `@${fleet.name}`}))} />
      <PickerStatus picker={picker} />
    </DashboardPanel> : null}
  </div>;
}

function useFleetAddress({inputRef, disabled}: Props, inline: boolean, workspace: string | null) {
  const aui = useAui();
  const text = useAuiState(state => state.composer.text);
  const [caret, setCaret] = useState(0);
  const [focused, setFocused] = useState(false);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [index, setIndex] = useState(0);
  // The wire format has one recipient. Never replace a recipient already chosen.
  const prefix = text.slice(0, caret);
  const mention = activeFleetMention(prefix);
  const open = Boolean(workspace && focused && !disabled && mention !== undefined && dismissed !== text
    && (inline || !/^\s*@[a-z\d-]+[\s,:]/i.test(prefix)));
  const query = mention ?? "";
  const collection = useRecentPage(open && workspace ? `/live${fleetsPath(workspace)}` : null, FleetListSchema);
  const searching = query !== "";
  const page = useSyncExternalStore(collection?.subscribe ?? emptySubscribe,
    collection?.getSnapshot ?? emptySnapshot, emptySnapshot);
  const goOn = useEveryPage(collection, searching && page.more);
  const choices = page.items.filter(fleet => fleet.status === AGENTSFLEET_STATUS.ACTIVE && fleet.name.toLowerCase().startsWith(query.toLowerCase()));
  const selected = Math.min(index, choices.length - 1);
  function choose(name: string) {
    // Keep the author's words when inserting an address in the middle of a draft.
    const before = text.slice(0, caret - query.length - 1).trimStart();
    const after = text.slice(caret).replace(/^[a-z\d-]+/i, "");
    const words = [before.trimEnd(), after.trimStart()].filter(Boolean).join(" ");
    const addressed = inline ? text.slice(0, caret - query.length - 1) + "@" + name + " " + after.trimStart() : `@${name} ${words}`;
    // Native selection events may still describe the old cursor after the text changes.
    setCaret(addressed.length);
    setDismissed(addressed);
    aui.composer().setText(addressed);
    inputRef.current?.focus();
    setIndex(0);
  }
  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    handleAddressKey(event, {open, inputRef, choices, selected, choose,
      dismiss: () => setDismissed(text), move: setIndex});
  }
  function trackCaret(input: HTMLTextAreaElement) {
    setCaret(input.selectionStart === input.selectionEnd ? input.selectionEnd : 0);
  }
  function change(event: ChangeEvent<HTMLTextAreaElement>) {
    trackCaret(event.currentTarget); setIndex(0); setDismissed(null);
  }
  return {open, inputRef, page, choices, selected, collection, searching, goOn, choose, keyDown, change, focus(value: boolean) { setFocused(value); if (!value) setDismissed(null); }, caret: trackCaret};
}

function handleAddressKey(event: KeyboardEvent<HTMLDivElement>, controls: KeyControls) {
  const {open, inputRef, choices, selected, choose, dismiss, move} = controls;
  if (!open || event.nativeEvent.isComposing || event.target !== inputRef.current) return;
  const choice = choices[selected];
  if (event.key === "Escape") {
    event.preventDefault(); event.stopPropagation(); dismiss(); return;
  }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault(); event.stopPropagation();
    move(choices.length ? (selected + (event.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length : 0);
  } else if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault(); event.stopPropagation();
    if (choice) choose(choice.name);
  }
}

function PickerStatus({picker}: {picker: Picker}) {
  const {page, choices, collection, searching, goOn} = picker;
  const reading = !page.error && (page.loading || searching && page.more);
  // A failed later page goes on from there; a failed first page is read again.
  function more() {
    // The busy button loses focus when disabled. Keep the picker open.
    picker.inputRef.current?.focus({preventScroll: true});
    if (page.more && searching) goOn();
    else void collection?.load(page.more);
  }
  return <>
      {reading || page.error || !choices.length ? <output data-chat-loading={reading} className="px-md py-sm text-label text-muted-foreground">
        {page.error ?? (reading ? (page.more ? "Searching more fleets…" : "Loading fleets…") : page.more ? "No active fleets on this page." : "No matching fleets.")}
      </output> : null}
      {page.error || page.more && !searching ? <LoadMoreFleets loading={page.loading}
        retry={page.error ? "Retry" : undefined} onClick={more} /> : null}
  </>;
}
