import { z } from "zod";
import { SIGN_IN_SHAPE, type SignInShape } from "@/lib/api/secrets-types";

export const SECRET_FORM_MODE = { CREATE: "create", REPLACE: "replace" } as const;
export type SecretFormMode = (typeof SECRET_FORM_MODE)[keyof typeof SECRET_FORM_MODE];

export const SHAPE_OPTIONS: ReadonlyArray<{ value: SignInShape; label: string }> = [
  { value: SIGN_IN_SHAPE.token, label: "API token" },
  { value: SIGN_IN_SHAPE.basic, label: "Username and password" },
  { value: SIGN_IN_SHAPE.headers, label: "Custom headers" },
];

const NAME_PATTERN = /^[a-z0-9-]+$/;
const HEADER_NAME_PATTERN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const headerEntrySchema = z.object({ key: z.string(), value: z.string() });

export type FormValues = z.infer<ReturnType<typeof buildFormSchema>>;

const HTTP_SCHEME_PREFIX = /^https?:\/\//i;
const PORT_DIGITS = /^\d{1,5}$/;

export function canonicalizeHost(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0) return null;
  if (/[\s\u0000-\u001f\u007f]/.test(trimmed)) return null;
  const schemeMatch = HTTP_SCHEME_PREFIX.exec(trimmed);
  const hasScheme = schemeMatch !== null;
  const authorityRest = hasScheme ? trimmed.slice(schemeMatch[0].length) : trimmed;
  if (authorityRest.startsWith("/") || authorityRest.startsWith("\\")) return null;
  const authority = authorityRest.replace(/[/\\?#].*$/, "");
  if (authority.length === 0 || authority.includes("@")) return null;
  const isBareIpv6 =
    !hasScheme && !authority.startsWith("[") && authority.split(":").length > 2;
  if (!hasScheme && !authority.startsWith("[") && !isBareIpv6) {
    const colon = authority.indexOf(":");
    if (colon !== -1 && !PORT_DIGITS.test(authority.slice(colon + 1))) return null;
  }
  const candidate = hasScheme
    ? trimmed
    : isBareIpv6
      ? `https://[${trimmed}]`
      : `https://${trimmed}`;
  try {
    const parsed = new URL(candidate);
    const host = parsed.hostname.replace(/^\[|\]$/g, "").replace(/\.$/, "").toLowerCase();
    if (!host || host.startsWith(".") || host.endsWith(".") || host.includes("..")) return null;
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
      if (values.host.trim().length === 0) {
        ctx.addIssue({ code: z.ZodIssueCode.custom, path: ["host"], message: "Destination host is required" });
      } else if (canonicalizeHost(values.host) === null) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          path: ["host"],
          message: "Enter a valid hostname or HTTP(S) URL without credentials (for example api.example.com)",
        });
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
