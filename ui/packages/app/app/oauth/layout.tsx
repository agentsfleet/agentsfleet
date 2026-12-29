import type { ReactNode } from "react";
import {
  ChatCircleTextIcon,
  ClockClockwiseIcon,
  EnvelopeSimpleIcon,
  FingerprintIcon,
  PaperPlaneTiltIcon,
  UserIcon,
} from "@phosphor-icons/react/ssr";
import { OAuthPermissions } from "./OAuthShell";

// Render just the regular glyph on the server. Importing each icon in the
// consent form ships all six weights to both OAuth routes.
function permission(Icon: typeof UserIcon, text: string) {
  return {icon: <Icon aria-hidden="true" size={18} className="mt-xs shrink-0 text-pulse" />, text};
}

const permissions = new Map([
  ["openid", permission(FingerprintIcon, "Confirm your identity")],
  ["profile", permission(UserIcon, "Read your basic profile, including your name")],
  ["email", permission(EnvelopeSimpleIcon, "See your email address and verification status")],
  ["fleet:read", permission(ChatCircleTextIcon, "See your fleets and their conversations")],
  ["fleet:write", permission(PaperPlaneTiltIcon, "Send messages to your fleets as you. A fleet can act with the apps and secrets it already has")],
  ["offline_access", permission(ClockClockwiseIcon, "Stay signed in until you disconnect")],
]);

export default function OAuthLayout({ children }: { readonly children: ReactNode }) {
  return <OAuthPermissions permissions={permissions}>{children}</OAuthPermissions>;
}
