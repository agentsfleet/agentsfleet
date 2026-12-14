import { PageTitle, WatchSky } from "@agentsfleet/design-system";

type Props = { title: string; description: string; children: React.ReactNode };

export function AccountPanel({ title, description, children }: Props) {
  return (
    <div className="mx-auto grid w-full max-w-content flex-1 content-center items-center gap-xl px-lg pb-3xl lg:grid-cols-2 lg:gap-5xl lg:px-3xl">
      <div className="flex flex-col items-center text-center">
        <WatchSky variant="account" />
        <div className="max-w-narrow space-y-sm lg:space-y-md">
          <PageTitle>{title}</PageTitle>
          <p className="text-body text-muted-foreground lg:text-body-lg">{description}</p>
        </div>
      </div>
      <div className="flex min-w-0 flex-col items-center justify-center">{children}</div>
    </div>
  );
}
