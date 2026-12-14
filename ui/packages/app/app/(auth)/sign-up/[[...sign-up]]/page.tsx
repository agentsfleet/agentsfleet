import { AuthSignUp } from "@/lib/auth/client";
import { AccountPanel } from "@/app/(auth)/AccountPanel";
import { AuthFormLoading } from "@/app/(auth)/AuthFormLoading";

export default function SignUpPage() {
  return (
    <AccountPanel
      title="Meet Guffy."
      description="Your fleet coordinator helps your agents work together."
    >
      <AuthSignUp fallback={<AuthFormLoading kind="sign-up" />} />
    </AccountPanel>
  );
}
