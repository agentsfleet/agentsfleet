"use client";

import dynamic from "next/dynamic";
import { useAccountSettings } from "@/lib/auth/account-client";
import { AccountAccess } from "./AccountAccess";

const SessionSettingsView = dynamic(
  () => import("./SessionSettingsView").then(module => module.SessionSettingsView),
  { ssr: false },
);

export function SessionSettings() {
  const access = useAccountSettings();
  return access.status === "ready" ? <SessionSettingsView key={access.contextKey} client={access.client} /> : <AccountAccess status={access.status} />;
}
