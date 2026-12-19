import { z } from "zod";
import { SIGN_IN_SHAPE, type SignInShape } from "@/lib/api/secrets-types";

export const SECRET_FORM_MODE = { CREATE: "create", REPLACE: "replace" } as const;
export type SecretFormMode = (typeof SECRET_FORM_MODE)[keyof typeof SECRET_FORM_MODE];

export const SHAPE_OPTIONS: ReadonlyArray<{ value: SignInShape; label: string }> = [
  { value: SIGN_IN_SHAPE.token, label: "API token" },
  { value: SIGN_IN_SHAPE.basic, label: "Username and password" },
  { value: SIGN_IN_SHAPE.headers, label: "Custom headers" },
];

export type HostConflict = {
  holder: string;
  host: string;
  name: string;
  data: Record<string, unknown>;
};

const ERR_HOST_TAKEN = "UZ-VAULT-007";
const NAME_PATTERN = /^[a-z0-9-]+$/;
const HEADER_NAME_PATTERN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const HOST_CONFLICT_RE = /^secret '([^']+)' already signs in to ([^;\s]+)/;
const headerEntrySchema = z.object({ key: z.string(), value: z.string() });

export type FormValues = z.infer<ReturnType<typeof buildFormSchema>>;

export function canonicalizeHost(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0) return "";
  if (/\s/.test(trimmed)) return null;
  const isBareIpv6 =
    !trimmed.includes("://") && !trimmed.startsWith("[") && trimmed.split(":").length > 2;
  const candidate = trimmed.includes("://")
    ? trimmed
    : isBareIpv6
      ? `https://[${trimmed}]`
      : `https://${trimmed}`;
  try {
    const parsed = new URL(candidate);
    const host = parsed.hostname.replace(/^\[|\]$/g, "").replace(/\.$/, "").toLowerCase();
    if (!host || host.includes("..")) return null;
    return host;
  } catch {
    return null;
  }
}

export function buildFormSchema(mode: SecretFormMode | undefined) {
  const nameSchema = mode === SECRET_FORM_MODE.REPLACE
    ? z.string()
    : z.string().trim().min(1, "Secret name is required").max(64, "At most 64 characters")
        .regex(NAME_PATTERN, "Lowercase letters, numbers, and dashes only");
  return z
    .object({
      name: nameSchema,
      shape: z.enum([SIGN_IN_SHAPE.token, SIGN_IN_SHAPE.basic, SIGN_IN_SHAPE.headers]),
      host: z.string(),
      secretValue: z.string(),
      username: z.string(),
      password: z.string(),
      headers: z.array(headerEntrySchema),
    })
    .superRefine((values, ctx) => {
      if (values.host.trim().length > 0 && canonicalizeHost(values.host) === null) {
        ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["host"], message: "Enter a valid hostname (for example api.example.com)" });
      }
      if (values.shape === SIGN_IN_SHAPE.token && values.secretValue.length === 0) {
        ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["secretValue"], message: "Token is required" });
      }
      if (values.shape === SIGN_IN_SHAPE.basic) {
        if (values.username.length === 0) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["username"], message: "Username is required" });
        if (values.password.length === 0) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["password"], message: "Password is required" });
      }
      if (values.shape === SIGN_IN_SHAPE.headers) {
        validateHeaderEntries(values.headers, ctx);
      }
    });
}

export function buildPayload(values: FormValues): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  if (values.shape === SIGN_IN_SHAPE.token) {
    data[SIGN_IN_SHAPE.token] = values.secretValue;
  } else if (values.shape === SIGN_IN_SHAPE.basic) {
    data.username = values.username;
    data.password = values.password;
  } else {
    const headers: Record<string, string> = {};
    for (const entry of values.headers) {
      headers[entry.key.trim()] = entry.value;
    }
    data.headers = headers;
  }
  const host = canonicalizeHost(values.host);
  if (host) data.host = host;
  return data;
}

export function parseHostConflict(
  mode: SecretFormMode,
  result: { errorCode?: string; error?: string },
  name: string,
  data: Record<string, unknown>,
): HostConflict | null {
  if (mode !== SECRET_FORM_MODE.CREATE || result.errorCode !== ERR_HOST_TAKEN || !result.error) return null;
  const match = HOST_CONFLICT_RE.exec(result.error);
  const holder = match?.[1];
  const host = match?.[2];
  return holder && host ? { holder, host, name, data } : null;
}

function validateHeaderEntries(
  headers: ReadonlyArray<{ key: string; value: string }>,
  ctx: z.RefinementCtx,
): void {
  const seen = new Set<string>();
  headers.forEach((entry, index) => {
    const key = entry.key.trim();
    const lower = key.toLowerCase();
    if (key.length === 0) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["headers", index, "key"], message: "Header name is required" });
    else if (!HEADER_NAME_PATTERN.test(key)) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["headers", index, "key"], message: "Invalid HTTP header name" });
    else if (lower === "host") ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["headers", index, "key"], message: "Host header is not allowed" });
    else if (seen.has(lower)) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["headers", index, "key"], message: "Duplicate header name" });
    seen.add(lower);
    if (entry.value.length === 0) ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["headers", index, "value"], message: "Value is required" });
  });
}
