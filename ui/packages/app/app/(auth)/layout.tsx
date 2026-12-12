import { BrandMark, PageTitle } from "@agentsfleet/design-system";
import Image from "next/image";

export default function AuthLayout({ children }: { children: React.ReactNode }) {
  return (
    <main className="ph-no-capture ph-no-record app-surface flex min-h-dvh flex-col bg-background" data-surface="auth">
      <div className="flex items-center gap-sm px-xl py-lg sm:px-3xl">
        <BrandMark className="size-6" /><span className="font-medium tracking-tight">agentsfleet</span>
      </div>
      <div className="mx-auto grid w-full max-w-content flex-1 content-center items-center gap-xl px-lg pb-3xl lg:grid-cols-2 lg:gap-5xl lg:px-3xl">
        <div className="flex flex-col items-center text-center">
          <div className="relative isolate flex w-full max-w-narrow justify-center">
            <div aria-hidden="true" className="absolute top-1/4 -z-10 hidden h-1/2 w-full -rotate-12 rounded-full border border-dashed border-pulse/50 lg:block">
              <BrandMark className="absolute left-0 top-1/4 size-5 rounded-full bg-background text-pulse" />
              <BrandMark className="absolute bottom-1/4 right-0 size-3 rounded-full bg-background text-pulse" />
            </div>
            <Image src="/guffy.webp" alt="Guffy, the agentsfleet mascot" width={340} height={340}
              unoptimized loading="eager" className="size-24 lg:size-auto lg:w-3/4" />
          </div>
          <div className="hidden max-w-narrow space-y-md lg:block">
            <PageTitle>Give Guffy a job.</PageTitle>
            <p className="text-body-lg text-muted-foreground">Ask your fleet to check exports every five minutes after you deploy. Come back here for the results.</p>
          </div>
        </div>
        <div className="flex min-w-0 flex-col items-center justify-center">{children}</div>
      </div>
    </main>
  );
}
