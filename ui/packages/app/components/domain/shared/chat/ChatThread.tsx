"use client";

import { use, useId, useLayoutEffect, useRef, useState, type ReactNode, type SyntheticEvent } from "react";
import { createPortal, flushSync } from "react-dom";
import { ThreadPrimitive, useAui } from "@assistant-ui/react";
import { ArrowDownIcon, SidebarSimpleIcon } from "@phosphor-icons/react/ssr";
import { Button, Section, WatchSky, cn } from "@agentsfleet/design-system";

import { FleetSummaryContext, FleetWorkSidebar, RevealChangesContext } from "../summary/FleetWorkSidebar";
import { SummaryProgress } from "../summary/SummaryProgress";
import { useOpenAtLatest } from "./useOpenAtLatest";

// Deferred message rows need extra room for the offset Copy button's ring.
// The composer only needs the ring itself, leaving five touch targets at 320px.
const CHAT_INSET = "px-xl summary:px-chat-inset";
// Keep two lines, sender and top inset in view. Longer prompts still
// leave the last 6em above the answer (the library default).
const SEND_CLAMP = {tallerThan: "12em"};
const LOG_INSET = "narrow-phone:px-[calc(var(--sp-sm)+var(--focus-ring-reach))]";
const COMPOSER_INSET = "narrow-phone:px-[var(--focus-ring-reach)]";

/**
 * The viewport owns scrolling; its capped footer keeps the composer reachable.
 * A chat opens at its latest turn, and after that only the reader moves the
 * view: the library's top anchor lifts a sent turn to the top over a reserve
 * sized to the viewport, and a streamed reply, a resize or the composer never
 * scrolls it. Jump to latest follows a reply that runs below the composer.
 */
export function ChatThread({children, footer, label, testId, question, centered = false, archived = false}: {
  children: ReactNode; footer: ReactNode; label: string; testId?: string; question?: boolean; centered?: boolean; archived?: boolean;
}) {
  const summary = use(FleetSummaryContext);
  const navigation = useSummaryNavigation(summary);
  const {panelId, hidden, columns, viewport, log, returnToChat, revealSummary} = navigation;
  const [jumps, setJumps] = useState(0);
  useOpenAtLatest(viewport, log, jumps);
  const readAtStart = useReadAtStart(panelId);
  return <ThreadPrimitive.Root asChild data-testid={testId}>
    <Section aria-label={label} className={cn("relative flex min-h-0 flex-1 flex-col gap-0 overflow-clip bg-background [container-type:size]",
      centered && "[--max-w-chat:var(--max-w-new-fleet)] [--chat-input-height:var(--new-fleet-input-height)] summary:[--chat-inset:var(--sp-3xl)]")}>
      {summary && <SummaryControls navigation={navigation} question={question} />}
      <ThreadPrimitive.Viewport ref={viewport} turnAnchor="top" topAnchorMessageClamp={SEND_CLAMP}
        autoScroll={false} scrollToBottomOnInitialize={false}
        onScroll={readAtStart} onTouchMove={readAtStart} onWheel={event => {if (event.deltaY < 0) readAtStart(event);}}
        role="presentation" className={cn("fleet-thread-viewport flex min-h-0 flex-1 flex-col overflow-y-auto [container-type:size]", columns &&
          "with-summary summary:grid summary:grid-rows-[1fr_auto]")}>
        <div className={cn("flex min-w-0 flex-1 flex-col",
          centered && "mt-4xl flex-none sm:mt-auto sm:-translate-y-xl", columns && "summary:contents")}>
          <div ref={log} tabIndex={-1} className={cn("fleet-thread-log flex min-w-0 flex-1 flex-col",
            centered ? "px-0" : cn(CHAT_INSET, LOG_INSET, "pt-xl font-normal sm:pt-2xl"),
            columns && "summary:col-start-1 summary:row-start-1")}>{children}</div>
          {summary && <FleetWorkSidebar id={panelId} hidden={hidden}>
            <div className="fleet-summary-banner">
              <WatchSky variant="summary" />
              <Button size="sm" variant="secondary" className="absolute right-xl top-md summary:hidden" onClick={returnToChat}>Back to chat</Button>
            </div>
            <SummaryProgress question={Boolean(question)}>{summary}</SummaryProgress>
          </FleetWorkSidebar>}
        </div>
        {/* The composer overlays the log. A library ViewportFooter would count the rows beneath it as read. */}
        <div data-testid="fleet-chat-footer" data-conversation-footer={centered ? undefined : ""} className={cn("z-10 flex max-h-[calc(100%_-_3rem_-_var(--sp-sm))] shrink-0 flex-col bg-background summary:px-chat-inset",
          centered ? "new-fleet-footer relative mb-2xl px-5 pt-3xl sm:mb-auto sm:-translate-y-xl" : cn(CHAT_INSET, COMPOSER_INSET, "sticky bottom-0 pb-5 pt-lg"),
          columns && "summary:col-start-1 summary:row-start-2 summary:max-h-[calc(100dvh_-_9rem)]",
          archived && "static px-lg py-0 summary:px-0")}>
          <div className={cn("@container/composer relative mx-auto flex w-full max-w-chat flex-col", archived && "max-w-none")}>
            {!centered && <ThreadPrimitive.ScrollToBottom asChild behavior="instant" onClick={() => setJumps(count => count + 1)}>
              <Button variant="secondary" size="icon" aria-label="Jump to latest" className="chat-jump absolute bottom-full left-1/2 z-20 mb-sm -translate-x-1/2 max-summary:left-auto max-summary:right-0 max-summary:translate-x-0 [@media(max-height:480px)]:left-auto [@media(max-height:480px)]:right-0 [@media(max-height:480px)]:translate-x-0 rounded-full disabled:pointer-events-none disabled:invisible">
                <ArrowDownIcon className="size-4" aria-hidden="true" />
              </Button>
            </ThreadPrimitive.ScrollToBottom>}
            <RevealChangesContext value={summary ? () => revealSummary(true) : null}>{footer}</RevealChangesContext>
          </div>
        </div>
      </ThreadPrimitive.Viewport>
    </Section>
  </ThreadPrimitive.Root>;
}

function SummaryControls({navigation, question}: {navigation: ReturnType<typeof useSummaryNavigation>; question?: boolean}) {
  const {panelId, headerSlot, hidden, setHidden, revealSummary} = navigation;
  const controls = <div className="chat-summary-controls with-summary">
    <Button type="button" variant="ghost" size="sm" className="hidden summary:inline-flex" aria-expanded={!hidden} aria-controls={panelId} onClick={() => setHidden(!hidden)}>
      <SidebarSimpleIcon aria-hidden="true" />Summary
    </Button>
    <Button type="button" variant="ghost" size="sm" className="summary:hidden" aria-controls={panelId} onClick={() => revealSummary()}
      aria-description={question ? "Question waiting for your reply" : undefined}>
      Summary{question && <span aria-hidden="true" className="size-2 rounded-full bg-attention" />}
    </Button>
  </div>;
  return headerSlot ? createPortal(controls, headerSlot) : controls;
}

function useReadAtStart(panelId: string) {
  const aui = useAui();
  // The runtime joins in-flight page reads and anchors existing rows on prepend.
  return ({currentTarget, target, type}: SyntheticEvent<HTMLDivElement>) => {
    if (currentTarget.scrollTop > 0 || !aui.thread.getState().hasEarlier) return;
    // On phones the Summary button scrolls to the panel above the log.
    const origin = type === "scroll" ? document.activeElement : target;
    if (origin instanceof Node && document.getElementById(panelId)?.contains(origin)) return;
    void aui.thread.loadEarlier();
  };
}

function useSummaryNavigation(summary: ReactNode) {
  const panelId = useId();
  const [hidden, setHidden] = useState(false);
  const columns = Boolean(summary) && !hidden;
  const viewport = useRef<HTMLDivElement>(null);
  const log = useRef<HTMLDivElement>(null);
  const chatPosition = useRef<number | undefined>(undefined);
  const [headerSlot, setHeaderSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const workspace = viewport.current?.closest("[data-fleet-workspace]");
    setHeaderSlot(workspace?.querySelector<HTMLElement>("[data-summary-slot]") ?? null);
  }, [viewport]);
  function returnToChat() {
    // The sticky composer covers the end of the log. Scroll the entire viewport on a manual return.
    const top = chatPosition.current === undefined ? viewport.current?.scrollHeight : (log.current?.offsetTop || 0) + chatPosition.current;
    viewport.current?.scrollTo({top, behavior: "instant"});
    chatPosition.current = undefined;
    log.current?.focus({preventScroll: true});
  }
  function revealSummary(changes = false) {
    // Summary precedes the log on phones. Its height can change while reading the file list.
    const offset = (viewport.current?.scrollTop || 0) - (log.current?.offsetTop || 0);
    if (offset >= 0) chatPosition.current = offset;
    flushSync(() => setHidden(false));
    const panel = document.getElementById(panelId);
    const target = changes ? panel?.querySelector<HTMLElement>("[data-change-paths]") ?? panel : panel;
    const disclosure = changes && target?.closest("details");
    if (disclosure) disclosure.open = true;
    target?.focus({preventScroll: true});
    target?.scrollIntoView({block: "start"});
  }
  return {panelId, headerSlot, hidden, setHidden, columns, viewport, log, returnToChat, revealSummary};
}
