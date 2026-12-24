"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { useFieldArray, useForm } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import {
  Button, DialogFooter, Form, FormControl, FormField, FormItem, FormLabel, FormMessage, Input,
  RadioGroup, RadioGroupItem, Spinner,
} from "@agentsfleet/design-system";
import { PlusIcon, XIcon } from "@phosphor-icons/react/ssr";
import { createSecretAction, replaceSecretAction } from "../actions";
import { SECRET_KIND, SIGN_IN_SHAPE, type SignInShape } from "@/lib/api/secrets-types";
import { presentErrorString } from "@/lib/errors";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";
import {
  buildFormSchema, buildPayload, SECRET_FORM_MODE, SHAPE_OPTIONS,
  type FormValues, type SecretFormMode,
} from "./secret-form-schema";

export { SECRET_FORM_MODE };

type Props = {
  mcpOnly?: boolean;
  showValueNotice?: boolean;
  workspaceId: string;
  initialName?: string;
  initialShape?: SignInShape;
  initialHost?: string;
  onDone?: (name: string) => void;
  onCancel?: () => void;
  onPendingChange?: (pending: boolean) => void;
  mode?: SecretFormMode;
};

const STORE_ACTION = "store the secret";
const ADD_SECRET_LABEL = "Add secret";

export default function AddSecretForm(props: Props) {
  const { form, pending, apiError, onSubmit } = useSecretForm(props);
  const shape = form.watch("shape");
  const submitLabel = props.mode === SECRET_FORM_MODE.REPLACE ? "Replace value" : ADD_SECRET_LABEL;
  return (
    <Form {...form}>
      <form className="ph-no-capture ph-no-record" onSubmit={(e) => { void form.handleSubmit(onSubmit)(e); }}>
        <div className="space-y-xl">
          <SecretNameField form={form} readOnly={props.mode === SECRET_FORM_MODE.REPLACE} mcpOnly={props.mcpOnly} />
          {!props.mcpOnly && <><ShapePicker form={form} disabled={pending} /><HostField form={form} /></>}
          {shape === SIGN_IN_SHAPE.token ? <TokenField form={form} /> : null}
          {shape === SIGN_IN_SHAPE.basic ? <BasicFields form={form} /> : null}
          {shape === SIGN_IN_SHAPE.headers ? <HeaderFields form={form} /> : null}
          {props.showValueNotice !== false ? <p className="text-eyebrow text-text-dim">Secret values are hidden after saving.</p> : null}
          {apiError ? <p className="text-body-sm text-destructive">{apiError}</p> : null}
        </div>
        <DialogFooter>
          {props.onCancel ? <Button type="button" variant="outline" disabled={pending} onClick={props.onCancel}>Cancel</Button> : null}
          <Button type="submit" disabled={pending} aria-busy={pending || undefined} aria-label={submitLabel}>
            {pending ? <Spinner size="sm" srLabel="Saving" /> : null}{submitLabel}
          </Button>
        </DialogFooter>
      </form>
    </Form>
  );
}

type SecretForm = ReturnType<typeof useSecretForm>["form"];

function useSecretForm({ workspaceId, initialName = "", initialShape = SIGN_IN_SHAPE.token, initialHost = "", mcpOnly, onDone, onPendingChange, mode = SECRET_FORM_MODE.CREATE }: Props) {
  const router = useRouter();
  const [apiError, setApiError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const defaults: FormValues = {
    name: initialName, shape: mcpOnly ? SIGN_IN_SHAPE.token : initialShape, host: mcpOnly ? "" : initialHost,
    secretValue: "", username: "", password: "", headers: [{ key: "", value: "" }],
  };
  const form = useForm<FormValues>({ resolver: zodResolver(buildFormSchema(mode)), defaultValues: defaults });

  const submitPayload = (name: string, data: Record<string, unknown>): void => {
    setApiError(null);
    setPending(true);
    onPendingChange?.(true);
    void (async () => {
      try {
        const result = await saveSecret(mode, workspaceId, name, data);
        if (!result.ok) {
          setApiError(presentErrorString({ errorCode: result.errorCode, message: result.error, action: STORE_ACTION }));
          return;
        }
        if (mode === SECRET_FORM_MODE.CREATE) captureProductEvent(EVENTS.secret_added, { secret_name: name });
        form.reset({ ...defaults, name: mode === SECRET_FORM_MODE.REPLACE ? initialName : "" });
        onDone?.(name);
        if (!mcpOnly) router.refresh();
      } catch {
        setApiError("The secret save could not be confirmed. Check Manage secrets before trying again.");
      } finally {
        setPending(false);
        onPendingChange?.(false);
      }
    })();
  };

  const onSubmit = (values: FormValues): void => {
    submitPayload(mode === SECRET_FORM_MODE.REPLACE ? initialName : values.name.trim(), buildPayload(values));
  };
  return { form, pending, apiError, onSubmit };
}

function saveSecret(
  mode: SecretFormMode,
  workspaceId: string,
  name: string,
  data: Record<string, unknown>,
) {
  return mode === SECRET_FORM_MODE.REPLACE
    ? replaceSecretAction(workspaceId, name, data)
    : createSecretAction(workspaceId, { name, kind: SECRET_KIND.custom_secret, data });
}

function SecretNameField({ form, readOnly, mcpOnly }: { form: SecretForm; readOnly: boolean; mcpOnly?: boolean }) {
  return (
    <FormField control={form.control} name="name" render={({ field }) => (
      <FormItem>
        <FormLabel>Name</FormLabel>
        <FormControl><Input placeholder="grafana" className="font-mono" spellCheck={false} readOnly={readOnly} {...field} /></FormControl>
        <p className="text-eyebrow leading-eyebrow text-text-dim">Lowercase letters, numbers, and dashes.{!mcpOnly && " Requests to its host authenticate automatically."}</p>
        <FormMessage />
      </FormItem>
    )} />
  );
}

function ShapePicker({ form, disabled }: { form: SecretForm; disabled: boolean }) {
  return (
    <FormField control={form.control} name="shape" render={({ field }) => (
      <FormItem>
        <FormLabel>Sign-in type</FormLabel>
        <FormControl>
          <RadioGroup aria-label="Sign-in type" className="flex flex-wrap gap-sm" value={field.value} disabled={disabled}
            onValueChange={field.onChange}>
            {SHAPE_OPTIONS.map((option) => {
              const active = field.value === option.value;
              const itemId = `secret-shape-${option.value}`;
              return (
                <label key={option.value} htmlFor={itemId} className={active
                  ? "inline-flex cursor-pointer items-center gap-xs rounded-md border border-primary bg-primary px-md py-xs text-body-sm font-medium text-primary-foreground"
                  : "inline-flex cursor-pointer items-center gap-xs rounded-md border border-input bg-background px-md py-xs text-body-sm font-medium hover:bg-accent"}>
                  <RadioGroupItem id={itemId} value={option.value} aria-label={option.label} className="sr-only" />
                  {option.label}
                </label>
              );
            })}
          </RadioGroup>
        </FormControl>
        <FormMessage />
      </FormItem>
    )} />
  );
}

function HostField({ form }: { form: SecretForm }) {
  return (
    <FormField control={form.control} name="host" render={({ field }) => (
      <FormItem>
        <FormLabel>Sends to</FormLabel>
        <FormControl>
          <Input placeholder="api.example.com" className="font-mono" spellCheck={false} autoComplete="off"
            {...field} />
        </FormControl>
        <p className="text-eyebrow leading-eyebrow text-text-dim">Leave blank if this secret is only used by an MCP server.</p>
        <FormMessage />
      </FormItem>
    )} />
  );
}

function TokenField({ form }: { form: SecretForm }) {
  return (
    <FormField control={form.control} name="secretValue" render={({ field }) => (
      <FormItem>
        <FormLabel>Token</FormLabel>
        <FormControl><Input type="password" placeholder="Paste an API token" autoComplete="off" spellCheck={false} {...field} /></FormControl>
        <FormMessage />
      </FormItem>
    )} />
  );
}

function BasicFields({ form }: { form: SecretForm }) {
  return (
    <div className="space-y-lg">
      <FormField control={form.control} name="username" render={({ field }) => (
        <FormItem>
          <FormLabel>Username</FormLabel>
          <FormControl><Input placeholder="Username" autoComplete="off" spellCheck={false} {...field} /></FormControl>
          <FormMessage />
        </FormItem>
      )} />
      <FormField control={form.control} name="password" render={({ field }) => (
        <FormItem>
          <FormLabel>Password</FormLabel>
          <FormControl><Input type="password" placeholder="Password" autoComplete="off" spellCheck={false} {...field} /></FormControl>
          <FormMessage />
        </FormItem>
      )} />
    </div>
  );
}

function HeaderFields({ form }: { form: SecretForm }) {
  const { fields, append, remove } = useFieldArray({ control: form.control, name: "headers" });
  return (
    <div className="space-y-2">
      <span className="block text-label font-medium">Custom headers</span>
      <div className="space-y-lg">
        {fields.map((row, index) => (
          <div key={row.id} className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-lg sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
            <FormField control={form.control} name={`headers.${index}.key`} render={({ field }) => (
              <FormItem className="min-w-0">
                <FormControl><Input aria-label={`Header ${index + 1} name`} placeholder="X-API-Key" className="font-mono" spellCheck={false} autoComplete="off" {...field} /></FormControl>
                <FormMessage />
              </FormItem>
            )} />
            <FormField control={form.control} name={`headers.${index}.value`} render={({ field }) => (
              <FormItem className="col-span-full col-start-1 row-start-2 min-w-0 sm:col-span-1 sm:col-start-2 sm:row-start-1">
                <FormControl><Input aria-label={`Header ${index + 1} value`} type="password" placeholder="Header value" className="font-mono" spellCheck={false} autoComplete="off" {...field} /></FormControl>
                <FormMessage />
              </FormItem>
            )} />
            <Button type="button" variant="ghost" size="sm" className="col-start-2 row-start-1 sm:col-start-3"
              aria-label={`Remove header ${index + 1}`} disabled={fields.length <= 1} onClick={() => remove(index)}>
              <XIcon size={16} />
            </Button>
          </div>
        ))}
      </div>
      <Button type="button" variant="link" size="sm" onClick={() => append({ key: "", value: "" })}><PlusIcon aria-hidden="true" />Add header</Button>
    </div>
  );
}
