import { AuthSignUp } from "@/lib/auth/client";
import { AccountPanel } from "@/app/(auth)/AccountPanel";
import { AuthFormLoading } from "@/app/(auth)/AuthFormLoading";

export default function SignUpPage() {
  return (
    <AccountPanel
      arrival="first"
      title="Start with a goal."
      description="Your agents work together to get it done."
    >
      <AuthSignUp fallback={<AuthFormLoading kind="sign-up" />} />
    </AccountPanel>
  );
}
