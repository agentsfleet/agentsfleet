import { BrandMark } from "@agentsfleet/design-system";

export default function AuthLayout({ children }: { children: React.ReactNode }) {
  return (
    <main className="ph-no-capture ph-no-record app-surface flex min-h-dvh flex-col bg-background" data-surface="auth">
      <header className="flex items-center gap-sm px-xl py-lg sm:px-3xl">
        <BrandMark className="size-6" /><span className="font-medium tracking-tight text-brand-wordmark">agentsfleet</span>
      </header>
      {children}
    </main>
  );
}
