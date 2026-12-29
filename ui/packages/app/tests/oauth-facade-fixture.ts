import { beforeEach, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  searchParams: new URLSearchParams(),
  auth: { isLoaded: true, isSignedIn: true as boolean | undefined },
  user: { primaryEmailAddress: { emailAddress: "indy@agentsfleet.net" } } as
    | { primaryEmailAddress?: { emailAddress: string } }
    | null,
  clerk: {
    loaded: true,
    oauthApplication: {
      buildConsentActionUrl: vi.fn(({ clientId }: { clientId: string }) =>
        `https://clerk.agentsfleet.net/oauth/authorize/consent?client_id=${clientId}&_clerk_session_id=sess_123`,
      ),
    },
  },
  consent: {
    data: undefined as
      | {
          oauthApplicationName: string;
          clientRegistration?: string;
          clientMetadataHost?: string | null;
          redirectDomain: string | null;
          scopes: { scope: string; description: string | null; requiresConsent: boolean }[];
        }
      | undefined,
    error: null as { message: string } | null,
    isLoading: false,
    isFetching: false,
  },
  device: {
    data: undefined as
      | {
          oauthApplicationName: string;
          status: "pending" | "approved" | "denied" | "consumed";
          scopes: { scope: string; description: string | null; requiresConsent: boolean }[];
        }
      | undefined,
    result: undefined as { object: "oauth_device_verification"; status: "approved" | "denied" } | undefined,
    error: null as { message: string } | null,
    isLoading: false,
    isSubmitting: false,
    lookup: vi.fn(),
    approve: vi.fn(),
    deny: vi.fn(),
    reset: vi.fn(),
  },
}));

vi.mock("next/navigation", () => ({
  useSearchParams: () => mocks.searchParams,
}));

vi.mock("@clerk/nextjs", () => ({
  useAuth: () => mocks.auth,
  useUser: () => ({ user: mocks.user }),
  useClerk: () => mocks.clerk,
  useOAuthConsent: () => mocks.consent,
  useOAuthDeviceVerification: () => mocks.device,
}));

export { mocks };

beforeEach(() => {
  mocks.searchParams = new URLSearchParams();
  mocks.auth = { isLoaded: true, isSignedIn: true };
  mocks.user = { primaryEmailAddress: { emailAddress: "indy@agentsfleet.net" } };
  mocks.clerk.loaded = true;
  mocks.clerk.oauthApplication.buildConsentActionUrl.mockClear();
  mocks.consent = { data: undefined, error: null, isLoading: false, isFetching: false };
  mocks.device = {
    data: undefined,
    result: undefined,
    error: null,
    isLoading: false,
    isSubmitting: false,
    lookup: vi.fn(),
    approve: vi.fn(),
    deny: vi.fn(),
    reset: vi.fn(),
  };
});
