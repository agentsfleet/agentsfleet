"use client";

import { Suspense, useCallback, useEffect, useId, useRef, useState } from "react";
import { useSearchParams } from "next/navigation";
import { useAuth, useOAuthDeviceVerification, useUser } from "@clerk/nextjs";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  Input,
  Label,
  PageTitle,
  Spinner,
} from "@agentsfleet/design-system";
import { RouteLoading } from "@/components/layout/RouteLoading";
import {
  OAuthBrandHeader,
  OAuthNotice,
  OAuthScopeList,
  OAuthShell,
} from "../oauth-shell";

interface DeviceFormProps {
  readonly code: string;
  readonly onCodeChange: (value: string) => void;
  readonly onSubmit: () => void;
  readonly isLoading: boolean;
  readonly errorText: string | null;
}

interface DeviceApprovalProps {
  readonly appName: string;
  readonly userEmail: string | undefined;
  readonly code: string;
  readonly scopes: readonly { readonly scope: string; readonly description: string | null }[];
  readonly errorText: string | null;
  readonly isSubmitting: boolean;
  readonly onDecision: (action: "approve" | "deny") => void;
}

function errorMessage(err: unknown, fallback: string): string {
  if (err instanceof Error && err.message) return err.message;
  if (typeof err === "object" && err !== null && "message" in err && typeof err.message === "string" && err.message.length > 0) {
    return err.message;
  }
  return fallback;
}

function DeviceResultView({ status, onReset }: { readonly status: "approved" | "denied" | "consumed"; readonly onReset: () => void }) {
  if (status === "approved") {
    return <OAuthNotice title="Authorization granted" message="Return to your terminal to finish signing in. You can close this tab." />;
  }
  if (status === "denied") {
    return <OAuthNotice title="Authorization denied" message="No CLI credential was issued. You can close this tab." />;
  }
  return (
    <OAuthShell>
      <Card>
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Code already used</PageTitle>
          <CardDescription>This device sign-in code has already been used. Start a new login from your terminal.</CardDescription>
        </CardHeader>
        <CardFooter>
          <Button variant="outline" onClick={onReset}>Enter another code</Button>
        </CardFooter>
      </Card>
    </OAuthShell>
  );
}

function DeviceCodeForm({ code, onCodeChange, onSubmit, isLoading, errorText }: DeviceFormProps) {
  const codeId = useId();
  return (
    <OAuthShell>
      <Card className="mx-auto max-w-auth-card">
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Sign in to the agentsfleet CLI</PageTitle>
          <CardDescription>Enter the code displayed in your terminal to continue.</CardDescription>
        </CardHeader>
        <form onSubmit={(event) => { event.preventDefault(); onSubmit(); }}>
          <CardContent className="space-y-md">
            <div className="space-y-xs">
              <Label htmlFor={codeId}>Device code</Label>
              <Input
                id={codeId}
                name="user_code"
                value={code}
                onChange={(event) => onCodeChange(event.target.value)}
                placeholder="ABCD-EFGH"
                autoComplete="off"
                autoCapitalize="characters"
                spellCheck={false}
                className="font-mono text-center tracking-widest uppercase"
              />
            </div>
            {errorText ? (
              <Alert variant="destructive">
                <AlertTitle>Invalid or expired code</AlertTitle>
                <AlertDescription>{errorText}</AlertDescription>
              </Alert>
            ) : null}
          </CardContent>
          <CardFooter>
            <Button type="submit" className="w-full" disabled={isLoading || code.trim().length === 0}>
              {isLoading ? <Spinner size="sm" label="Checking code…" /> : "Continue"}
            </Button>
          </CardFooter>
        </form>
      </Card>
    </OAuthShell>
  );
}

function DeviceApprovalCard({ appName, userEmail, code, scopes, errorText, isSubmitting, onDecision }: DeviceApprovalProps) {
  return (
    <OAuthShell>
      <Card className="mx-auto max-w-auth-card">
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Authorize {appName}</PageTitle>
          <CardDescription>
            {userEmail ? `Signed in as ${userEmail}. Confirm code ${code} matches your terminal.` : `Confirm code ${code} matches your terminal.`}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-md">
          <OAuthScopeList scopes={scopes} />
          {errorText ? (
            <Alert variant="destructive">
              <AlertTitle>Verification failed</AlertTitle>
              <AlertDescription>{errorText}</AlertDescription>
            </Alert>
          ) : null}
        </CardContent>
        <CardFooter className="grid grid-cols-2 gap-sm">
          <Button type="button" variant="outline" disabled={isSubmitting} onClick={() => onDecision("deny")}>Deny</Button>
          <Button type="button" disabled={isSubmitting} onClick={() => onDecision("approve")}>
            {isSubmitting ? <Spinner size="sm" label="Authorizing…" /> : "Allow"}
          </Button>
        </CardFooter>
      </Card>
    </OAuthShell>
  );
}

function useDeviceFlowState(initialCode: string, isLoaded: boolean, isSignedIn: boolean | undefined) {
  const verification = useOAuthDeviceVerification();
  const [code, setCode] = useState(initialCode);
  const [localError, setLocalError] = useState<string | null>(null);
  const autoLookedUp = useRef(false);

  const runLookup = useCallback(async (userCode: string) => {
    const normalized = userCode.trim();
    if (!normalized) return;
    setLocalError(null);
    try {
      await verification.lookup({ userCode: normalized });
    } catch (err) {
      setLocalError(errorMessage(err, "That code was not recognized or has expired."));
    }
  }, [verification]);

  useEffect(() => {
    if (!isLoaded || !isSignedIn || !initialCode || autoLookedUp.current) return;
    autoLookedUp.current = true;
    void runLookup(initialCode);
  }, [initialCode, isLoaded, isSignedIn, runLookup]);

  const handleDecision = useCallback(async (action: "approve" | "deny") => {
    const normalized = code.trim();
    if (!normalized) return;
    setLocalError(null);
    try {
      if (action === "approve") await verification.approve({ userCode: normalized });
      else await verification.deny({ userCode: normalized });
    } catch (err) {
      setLocalError(errorMessage(err, action === "approve" ? "Could not approve this device sign-in." : "Could not deny this device sign-in."));
    }
  }, [code, verification]);

  const handleReset = useCallback(() => {
    verification.reset();
    setLocalError(null);
    setCode("");
  }, [verification]);

  return { verification, code, setCode, localError, runLookup, handleDecision, handleReset };
}

function OAuthDeviceContent() {
  const searchParams = useSearchParams();
  const initialCode = (searchParams.get("user_code") ?? "").trim();
  const { isLoaded, isSignedIn } = useAuth();
  const { user } = useUser();
  const { verification, code, setCode, localError, runLookup, handleDecision, handleReset } = useDeviceFlowState(initialCode, isLoaded, isSignedIn);

  if (!isLoaded) return <RouteLoading fullScreen />;
  if (!isSignedIn) {
    return <OAuthNotice title="Sign in to continue" message="You need to be signed in to verify a device code." />;
  }
  if (verification.result) return <DeviceResultView status={verification.result.status} onReset={handleReset} />;
  if (verification.data && verification.data.status !== "pending") {
    return <DeviceResultView status={verification.data.status} onReset={handleReset} />;
  }
  const displayedError = localError ?? (verification.error ? errorMessage(verification.error, "Verification failed.") : null);
  if (!verification.data) {
    return <DeviceCodeForm code={code} onCodeChange={setCode} onSubmit={() => void runLookup(code)} isLoading={verification.isLoading} errorText={displayedError} />;
  }
  return (
    <DeviceApprovalCard
      appName={verification.data.oauthApplicationName || "agentsfleet CLI"}
      userEmail={user?.primaryEmailAddress?.emailAddress}
      code={code.trim()}
      scopes={verification.data.scopes}
      errorText={displayedError}
      isSubmitting={verification.isSubmitting}
      onDecision={(action) => void handleDecision(action)}
    />
  );
}

export default function OAuthDevicePage() {
  return (
    <Suspense fallback={<RouteLoading fullScreen />}>
      <OAuthDeviceContent />
    </Suspense>
  );
}
