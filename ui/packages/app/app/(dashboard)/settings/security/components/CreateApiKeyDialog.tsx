"use client";

import { useState, useTransition } from "react";
import { useForm } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import { z } from "zod";
import {
  Button,
  CopyButton,
  CreationHeader,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  Input,
  Spinner,
} from "@agentsfleet/design-system";
import { InfoIcon, KeyIcon, PlusIcon } from "@phosphor-icons/react/ssr";
import { type CreatedApiKey } from "@/lib/api/api_keys";
import { KEY_NAME_REGEX } from "@/lib/api/api-keys-types";
import { presentErrorString } from "@/lib/errors";
import { createApiKeyAction } from "../actions";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";

const schema = z.object({
  key_name: z
    .string()
    .trim()
    .regex(KEY_NAME_REGEX, "Enter a name of letters, numbers, hyphens and underscores"),
});
type FormValues = z.infer<typeof schema>;

export default function CreateApiKeyDialog({ onCreated }: { onCreated: () => void }) {
  const [open, setOpen] = useState(false);
  const [created, setCreated] = useState<CreatedApiKey | null>(null);
  const [apiError, setApiError] = useState<string | null>(null);
  const [pending, startTransition] = useTransition();
  const creating = pending && created === null;
  const form = useForm<FormValues>({ resolver: zodResolver(schema), defaultValues: { key_name: "" } });

  // Single dismissal path. Outside-click / Escape are locked during reveal
  // (see DialogContent), so this fires only from the X or the explicit button.
  // Discarding `created` drops the raw key from React state → out of the DOM.
  function handleOpenChange(next: boolean) {
    if (creating) return;
    if (next) {
      setOpen(true);
      return;
    }
    const minted = created !== null;
    setOpen(false);
    setCreated(null);
    setApiError(null);
    form.reset({ key_name: "" });
    if (minted) onCreated();
  }

  function onSubmit(values: FormValues) {
    setApiError(null);
    startTransition(async () => {
      const r = await createApiKeyAction({
        key_name: values.key_name.trim(),
      });
      if (!r.ok) {
        setApiError(presentErrorString({ errorCode: r.errorCode, message: r.error, action: "create the API key" }));
        return;
      }
      // Reveal first, capture second — the one-time key must render even if
      // analytics misbehaves.
      setCreated(r.data);
      captureProductEvent(EVENTS.api_key_minted, { api_key_id: r.data.id });
    });
  }

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogTrigger asChild>
        <Button type="button" size="sm">
          <PlusIcon size={16} aria-hidden="true" />
          Create API key
        </Button>
      </DialogTrigger>
      <DialogContent
        closeDisabled={creating}
        onInteractOutside={(e) => { if (created || pending) e.preventDefault(); }}
        onEscapeKeyDown={(e) => { if (created || pending) e.preventDefault(); }}
      >
        {created ? (
          <RevealPanel keyValue={created.key} onClose={() => handleOpenChange(false)} />
        ) : (
          <>
            <CreationHeader title="Create API key" icon={<KeyIcon size={18} />}>
              Give a tool access to your account. You’ll see the key once.
            </CreationHeader>
            <Form {...form}>
              <form onSubmit={(e) => { void form.handleSubmit(onSubmit)(e); }}>
                <div className="space-y-4">
                  <FormField
                    control={form.control}
                    name="key_name"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel>Name</FormLabel>
                        <FormControl>
                          <Input placeholder="release-checks" autoComplete="off" {...field} />
                        </FormControl>
                        <FormDescription>Use a unique name. Letters, numbers, hyphens and underscores only.</FormDescription>
                        <FormMessage />
                      </FormItem>
                    )}
                  />
                  {apiError ? <p role="alert" className="text-sm text-destructive">{apiError}</p> : null}
                </div>
                <DialogFooter>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={pending}
                    onClick={() => handleOpenChange(false)}
                  >
                    Cancel
                  </Button>
                  <Button type="submit" disabled={pending}>
                    {pending ? <Spinner size="sm" srLabel="Creating" /> : null}
                    Create API key
                  </Button>
                </DialogFooter>
              </form>
            </Form>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

function RevealPanel({ keyValue, onClose }: { keyValue: string; onClose: () => void }) {
  // Sticky once true — see AddRunnerDialog: a one-time value's failure notice
  // must outlive the button's 2s flash.
  const [copyEverFailed, setCopyEverFailed] = useState(false);
  return (
    <>
      <DialogHeader>
        <DialogTitle>Save your API key</DialogTitle>
        <DialogDescription className="flex items-center gap-1.5 text-warning">
          <InfoIcon size={16} className="shrink-0" aria-hidden />
          API key is shown once. Copy it now.
        </DialogDescription>
      </DialogHeader>
      {/* ph-no-capture keeps the one-time raw key out of PostHog autocapture and
          session replay, even if input masking is relaxed project-side later. */}
      <div className="space-y-3 ph-no-capture ph-no-record">
        {/* The copy sits ON the field. This key is shown once and cannot be
            recovered, so a silent clipboard failure would cost the user the key —
            CopyButton reports one rather than swallowing it. */}
        <div className="flex items-center gap-2">
          <Input
            readOnly
            value={keyValue}
            aria-label="API key value"
            className="font-mono text-mono leading-mono"
            onFocus={(e) => e.currentTarget.select()}
          />
          <CopyButton
            value={keyValue}
            label="Copy API key"
            onOutcomeChange={(outcome) => {
              if (outcome === "failed") setCopyEverFailed(true);
            }}
          />
        </div>
        {copyEverFailed ? (
          <p className="text-sm text-destructive">
            Copy failed — select the key above and copy it manually.
          </p>
        ) : null}
      </div>
      <DialogFooter>
        <Button type="button" onClick={onClose}>
          Done
        </Button>
      </DialogFooter>
    </>
  );
}
