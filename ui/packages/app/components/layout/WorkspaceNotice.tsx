"use client";

import { useCallback, useMemo, useState } from "react";
import { XIcon } from "@phosphor-icons/react/ssr";
import { Button, Toast, cn, type ToastSeverity } from "@agentsfleet/design-system";
import { useNoticeTimer } from "./use-notice-timer";

export type WorkspaceNoticeState = {
  /** Counts up, so a second notice with the same words gets its own time. */
  id: number;
  message: string;
  severity: ToastSeverity;
  visible: boolean;
  dismiss: () => void;
};

const NO_NOTICE = { id: 0, message: "", severity: "info", visible: false } as const;

export function useWorkspaceNotice() {
  const [shown, setShown] = useState<Omit<WorkspaceNoticeState, "dismiss">>(NO_NOTICE);
  const showNotice = useCallback((severity: ToastSeverity, message: string) => {
    setShown(({ id }) => ({ id: id + 1, message, severity, visible: true }));
  }, []);
  const dismiss = useCallback(() => setShown((current) => ({ ...current, visible: false })), []);
  const notice = useMemo<WorkspaceNoticeState>(() => ({ ...shown, dismiss }), [shown, dismiss]);
  return { notice, showNotice };
}

/** Stays long enough to read, holds on hover/focus, and persists destructive errors until dismissed. */
export function WorkspaceNotice({ notice }: { notice: WorkspaceNoticeState }) {
  const held = useNoticeTimer({
    id: notice.id,
    visible: notice.visible,
    dismiss: notice.dismiss,
    persist: notice.severity === "destructive",
  });
  return (
    <Toast
      visible={notice.visible}
      severity={notice.severity}
      className={cn("fixed right-4 top-16 z-50 flex max-w-sm items-center gap-md", !notice.visible && "pointer-events-none")}
      data-testid="workspace-toast"
      {...held}
    >
      <span className="min-w-0 flex-1">{notice.message}</span>
      <Button variant="ghost" size="icon-compact" aria-label="Dismiss notification" onClick={notice.dismiss}>
        <XIcon size={16} aria-hidden="true" />
      </Button>
    </Toast>
  );
}
