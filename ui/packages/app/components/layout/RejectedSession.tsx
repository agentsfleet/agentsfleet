"use client";

import { Alert, Button } from "@agentsfleet/design-system";
import { useEffect, useRef, useState } from "react";
import { useBrowserSignOut } from "@/lib/auth/client";
import { SIGN_IN_PATH } from "@/lib/auth/sign-in-redirect";
import { RouteLoading } from "./RouteLoading";

type RecoveryProps = {
  sessionId: string;
  isLoaded: boolean;
  activeId?: string;
  providerFailed: boolean;
  signOut: (options: { sessionId: string; redirectUrl: string }) => Promise<void>;
};

export function RejectedSession({ sessionId }: { sessionId: string }) {
  const browser = useBrowserSignOut();
  return <SessionRecovery sessionId={sessionId} {...browser} />;
}

// Going directly to sign-in while Clerk is signed in can bounce back to the
// dashboard. End only the session the server checked, even across a tab switch.
export function SessionRecovery({ sessionId, activeId, isLoaded, providerFailed, signOut }: RecoveryProps) {
  const started = useRef(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (!isLoaded || providerFailed || started.current) return;
    started.current = true;
    if (!activeId) {
      window.location.replace(SIGN_IN_PATH);
    } else if (activeId !== sessionId) {
      window.location.reload();
    } else {
      void signOut({ sessionId, redirectUrl: SIGN_IN_PATH }).catch(() => setFailed(true));
    }
  }, [signOut, providerFailed, isLoaded, activeId, sessionId]);

  if (failed || providerFailed) {
    return (
      <div className="flex min-h-dvh flex-col items-center justify-center gap-lg p-xl">
        <Alert variant="destructive">Couldn’t sign out. Reload the page to try again.</Alert>
        <Button onClick={() => window.location.reload()}>Reload page</Button>
      </div>
    );
  }
  return <RouteLoading fullScreen label="Returning to sign-in…" />;
}
