"use client";

import { Suspense, useCallback, useEffect, useRef, useState } from "react";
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

function errorMessage(err: unknown, fallback: string): string {
  if (err instanceof Error && err.message) return err.message;
  if (
    typeof err === "object" &&
    err !== null &&
    "message" in err &&
    typeof err.message === "string" &&
    err.message.length > 0
  ) {
    return err.message;
  }
  return fallback;
}

function DeviceResultView({
  status,
  onReset,
}: {
  readonly status: "approved" | "denied" | "consumed";
  readonly onReset: () => void;
}) {
  if (status === "approved") {
    return (
      <OAuthNotice
        title="Authorization granted"
        message="Return to your terminal to finish signing in. You can close this tab."
      />
    );
  }
  if (status === "denied") {
    return (
      <OAuthNotice
        title="Authorization denied"
        message="No CLI credential was issued. You can close this tab."
      />
    );
  }
  return (
    <OAuthShell>
      <Card>
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Code already used</PageTitle>
          <CardDescription>
            This device sign-in code has already been used. Start a new login from your terminal.
          </CardDescription>
        </CardHeader>
        <CardFooter>
          <Button variant="outline" onClick={onReset}>
            Enter another code
          </Button>
        </CardFooter>
      </Card>
    </OAuthShell>
  );
}

function DeviceCodeForm({
  code,
  onCodeChange,
  onSubmit,
  isLoading,
  errorText,
}: {
  readonly code: string;
  readonly onCodeChange: (value: string) => void;
  readonly onSubmit: () => void;
  readonly isLoading: boolean;
  readonly errorText: string | null;
}) {
  return (
    <OAuthShell>
      <Card className="mx-auto max-w-auth-card">
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Sign in to the agentsfleet CLI</PageTitle>
          <CardDescription>
            Enter the code displayed in your terminal to continue.
          </CardDescription>
        </CardHeader>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            onSubmit();
          }}
        >
          <CardContent className="space-y-md">
            <div className="space-y-xs">
              <Label htmlFor="oauth-device-code">Device code</Label>
              <Input
                id="oauth-device-code"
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
            <Button
              type="submit"
              className="w-full"
              disabled={isLoading || code.trim().length === 0}
            >
              {isLoading ? <Spinner size="sm" label="Checking code…" /> : "Continue"}
            </Button>
          </CardFooter>
        </form>
      </Card>
    </OAuthShell>
  );
}

function OAuthDeviceContent() {
  const searchParams = useSearchParams();
  const initialCode = (searchParams.get("user_code") ?? "").trim();
  const { isLoaded, isSignedIn } = useAuth();
  const { user } = useUser();
  const {
    data,
    result,
    error,
    isLoading,
    isSubmitting,
    lookup,
    approve,
    deny,
    reset,
  } = useOAuthDeviceVerification();

  const [code, setCode] = useState(initialCode);
  const [localError, setLocalError] = useState<string | null>(null);
  const autoLookedUp = useRef(false);

  const runLookup = useCallback(
    async (userCode: string) => {
      const normalized = userCode.trim();
      if (!normalized) return;
      setLocalError(null);
      try {
        await lookup({ userCode: normalized });
      } catch (err) {
        setLocalError(
          errorMessage(err, "That code was not recognized or has expired."),
        );
      }
    },
    [lookup],
  );

  useEffect(() => {
    if (!isLoaded || !isSignedIn || !initialCode || autoLookedUp.current) return;
    autoLookedUp.current = true;
    void runLookup(initialCode);
  }, [initialCode, isLoaded, isSignedIn, runLookup]);

  const handleDecision = useCallback(
    async (action: "approve" | "deny") => {
      const normalized = code.trim();
      if (!normalized) return;
      setLocalError(null);
      try {
        if (action === "approve") await approve({ userCode: normalized });
        else await deny({ userCode: normalized });
      } catch (err) {
        setLocalError(
          errorMessage(
            err,
            action === "approve"
              ? "Could not approve this device sign-in."
              : "Could not deny this device sign-in.",
          ),
        );
      }
    },
    [approve, code, deny],
  );

  const handleReset = useCallback(() => {
    reset();
    setLocalError(null);
    setCode("");
  }, [reset]);

  if (!isLoaded) return <RouteLoading fullScreen />;
  if (!isSignedIn) {
    return (
      <OAuthNotice
        title="Sign in to continue"
        message="You need to be signed in to verify a device code."
      />
    );
  }
  if (result) {
    return <DeviceResultView status={result.status} onReset={handleReset} />;
  }
  if (data && data.status !== "pending") {
    return <DeviceResultView status={data.status} onReset={handleReset} />;
  }

  const displayedError = localError ?? (error ? errorMessage(error, "Verification failed.") : null);
  if (!data) {
    return (
      <DeviceCodeForm
        code={code}
        onCodeChange={setCode}
        onSubmit={() => void runLookup(code)}
        isLoading={isLoading}
        errorText={displayedError}
      />
    );
  }

  const userEmail = user?.primaryEmailAddress?.emailAddress;
  return (
    <OAuthShell>
      <Card className="mx-auto max-w-auth-card">
        <CardHeader className="gap-md">
          <OAuthBrandHeader />
          <PageTitle>Authorize {data.oauthApplicationName || "agentsfleet CLI"}</PageTitle>
          <CardDescription>
            {userEmail
              ? `Signed in as ${userEmail}. Confirm code ${code.trim()} matches your terminal.`
              : `Confirm code ${code.trim()} matches your terminal.`}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-md">
          <OAuthScopeList scopes={data.scopes} />
          {displayedError ? (
            <Alert variant="destructive">
              <AlertTitle>Verification failed</AlertTitle>
              <AlertDescription>{displayedError}</AlertDescription>
            </Alert>
          ) : null}
        </CardContent>
        <CardFooter className="grid grid-cols-2 gap-sm">
          <Button
            type="button"
            variant="outline"
            disabled={isSubmitting}
            onClick={() => void handleDecision("deny")}
          >
            Deny
          </Button>
          <Button
            type="button"
            disabled={isSubmitting}
            onClick={() => void handleDecision("approve")}
          >
            {isSubmitting ? <Spinner size="sm" label="Authorizing…" /> : "Allow"}
          </Button>
        </CardFooter>
      </Card>
    </OAuthShell>
  );
}

export default function OAuthDevicePage() {
  return (
    <Suspense fallback={<RouteLoading fullScreen />}>
      <OAuthDeviceContent />
    </Suspense>
  );
}
