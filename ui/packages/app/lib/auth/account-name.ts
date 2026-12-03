export function accountName(displayName: string | null, emailAddress: string | null): string {
  return displayName?.trim() || emailAddress?.split("@")[0]?.trim() || "";
}

export function nameInitials(name: string | null | undefined): string {
  return (name ?? "").trim().split(/\s+/).slice(0, 2).map(word => Array.from(word)[0]).join("").toUpperCase();
}
