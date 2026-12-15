import { AuthSignIn } from "@/lib/auth/client";
import { AccountPanel } from "@/app/(auth)/AccountPanel";
import { AuthFormLoading } from "@/app/(auth)/AuthFormLoading";

export default function SignInPage() {
  return (
    <AccountPanel
      arrival="return"
      title="Welcome back."
      description="See what your agents did while you were away."
    >
      <AuthSignIn fallback={<AuthFormLoading kind="sign-in" />} />
    </AccountPanel>
  );
}
