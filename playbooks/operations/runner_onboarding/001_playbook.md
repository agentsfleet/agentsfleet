---
type: how-to
audience: operator
verified: 2026-12-29
executable: false
---

# Add or replace a runner

## What this does

Adds a runner host after the founding installation; after a wipe, follow the [founding route](../../hosted/README.md#chronological-setup) instead.
Indy creates external state, the agent prepares the host, and the deployment pipeline installs and verifies the runner.

| Environment | Dashboard | 1Password item in the environment's vault |
|---|---|---|
| Development | `https://app-dev.agentsfleet.net` | `agentsfleet-dev-runner-ant` |
| Production | `https://app.agentsfleet.net` | A `vault_key` listed in the `PROD_RUNNER_HOSTS` repository variable |

## Before you begin

1. Indy installs Debian, creates the deploy user and joins Tailscale as `tag:worker`.
2. The agent confirms the expected Tailscale hostname is online.
3. Indy fills `tailscale-hostname` and `deploy-user` in the item.
   Create no placeholder token; deployment refuses an `agt_rFAKE` value.

## Steps

1. After Indy approves, the agent prepares a development host.

   ```bash
   ./playbooks/founding/05_runner_bootstrap_dev/prepare.sh
   ```

   ```text
   PASS: agentsfleet-dev-runner-ant host preparation completed
   ```

   For production, `<PRODUCTION_RUNNER_ITEM>` is the host's `vault_key`:

   ```bash
   ENV=prod RUNNER_ITEM=<PRODUCTION_RUNNER_ITEM> ./playbooks/lib/runner/prepare.sh
   ```

   On `prod`, type `prod` at the prompt in a terminal before any remote write; never pipe the word in.

   ```text
   PASS: <PRODUCTION_RUNNER_ITEM> host preparation completed
   ```

   Preparation checks the `cpu` and `memory` cgroup v2 controllers, installs packages, enables IPv4 forwarding and creates directories.
   It loads the Kernel-based Virtual Machine (KVM) and tap modules, and fails on a host without hardware virtualization.
   It installs no binary, writes no token and starts no service.

   The runner boots a Firecracker virtual machine for each run, so the agent confirms root can open the KVM device:

   ```bash
   tailscale ssh <DEPLOY_USER>@<TAILSCALE_HOSTNAME> 'sudo sh -c "exec 3<>/dev/kvm" && echo usable'
   ```

   ```text
   usable
   ```

   `<DEPLOY_USER>` and `<TAILSCALE_HOSTNAME>` are the item's `deploy-user` and `tailscale-hostname`.
   Any other output means the runner would exit at boot naming `kvm`; fix the host before enrolling it.
2. The agent enrolls the host with the command-line interface (CLI). The host ID is the item's exact `tailscale-hostname`, and the token lands in a new private file.
   `DECISION_MODEL_ID` is the `id` of the `typesafe` row in `agentsfleet platform models list`; a durable task's goal check runs on that model:

   ```bash
   printf '{"durable_tasks_enabled":true,"sandbox_tier":"firecracker","network_policy":"allow_all","registry_allowlist":[],"worker_count":64,"decision_model_id":"%s"}' \
     "$DECISION_MODEL_ID" > policy.json
   agentsfleet platform runners register --host-id "$(op read "op://$VAULT/<RUNNER_ITEM>/tailscale-hostname")" \
     --policy policy.json --labels dev --token-out runner-token
   ```

   Use `--labels prod` for production.

   `worker_count` is 64 (Indy, Dec 07, 2026), and [row RN09](../../../docs/architecture/config_reference.md#sandboxes-and-runners) gives the values it accepts.
   In practice, the host's memory and disk decide.
   A host whose memory or disk admits fewer microVMs at once runs that many, and the runner logs `runner_capacity_bounded` naming the resource.

   Under the `firecracker` tier, the daemon marks the runner degraded unless it reports the Firecracker engine.
3. The agent stores the token in the item's `runner-token` field only, through a template file, then deletes both files.
   Use `op item get --format json`, set that one field, `op item edit --template <file>`, and confirm every other field is unchanged.
   If the token is lost, run `agentsfleet platform runners rotate-token <RUNNER_ID> --token-out runner-token`, then store the new file the same way.
4. For production, the agent adds `{"vault_key": "<PRODUCTION_RUNNER_ITEM>"}` to `PROD_RUNNER_HOSTS`.
5. The agent starts the routine deployment: [development](../../deploy/dev/001_playbook.md) or [production](../../deploy/prod/001_playbook.md).
   The pipeline downloads its checked binary, installs the tracked systemd unit, starts the service and runs the host gate; a workstation never deploys it.
6. For production, Indy approves the fleet after the canary is green; the remaining runners deploy one at a time.

## Verify it works

Use `https://api-dev.agentsfleet.net` as `<API_BASE>` for development or `https://api.agentsfleet.net` for production.

- The item holds a real `runner-token`, not a placeholder.
- The runner deployment and verification jobs are green.
- The host gate confirms `cpu` and `memory` delegation.
- `agentsfleet --api <API_BASE> platform runners list` shows the new host `online`. Save its `ID` as `<RUNNER_ID>`.
- `agentsfleet --api <API_BASE> platform runners show <RUNNER_ID>` shows the engine `firecracker` and the isolation tier `firecracker`.
  In `--json` they are `achievable.engine` and `assigned_policy.sandbox_tier`.

  The health `Ready` proves only that the runner is not degraded. It does not prove that a microVM boots, and a runner that has never booted one still reads `Ready`.
- The self-test grades the host probe saved at runner startup. Each request uses that saved probe and boots zero microVMs.

  Use a platform operator account with `runner:read` and `runner:write`.
  Request the check with `agentsfleet --api <API_BASE> platform runners self-test <RUNNER_ID>`.
  Read the report with `agentsfleet --api <API_BASE> platform runners show <RUNNER_ID>`.

  `Pending` means a request is waiting for a report. `Not reported` means the runner has sent no report.
  `Stale (previous assignment)` means the report has no completion time or its tier or network policy differs from the assigned values.

  `Passed` means all checks in the matching report passed at startup. `Failed` means at least one check failed.
  After repairing a host check, restart the runner before requesting another self-test.

  With `--json`, save the request's `selftest_requested_at`.
  In `show --json`, wait for `selftest_requested_at` to clear and for `selftest_completed_at` to reach or pass the saved time.

  A passing `selftest` report has `all_ok: true` and `ok: true` in each entry of `checks`.
  Its `sandbox_tier` and `network_policy` match the assigned values.

  The runner checks `cgroup_controllers`, `kvm`, `nftables`, `toolbox_filesystem` and `workspace_direct_io`.

  In a terminal, `show` prints each check as a `✓` or `✕` line with its detail.
  A `✕ kvm` or a missing guest file is repaired as the [development deploy playbook](../../deploy/dev/001_playbook.md#common-problems) describes.

- A successful sandbox run proves the runner booted a microVM. A fleet can reply even when its sandbox build fails, so check the shell tool's actual output.

  Use a workspace with a working model in the deployment you just verified.
  Find its `ID` with `agentsfleet --api <API_BASE> workspace list`.
  Select it with `agentsfleet --api <API_BASE> workspace use <WORKSPACE_ID>`.

  1. Start a fresh fleet.

     ```bash
     agentsfleet --api <API_BASE> fleet create --json 'Use the shell tool to run "echo runner-boot-ok".'
     ```

     ```json
     {"fleet_id": "<varies>", "turn_id": "<varies>"}
     ```

     Use `fleet_id` as `<FLEET_ID>` and save `turn_id` for the run lookup.
  2. Open the new fleet's chat and wait for its first reply to finish.
     Check that the shell tool shows **Succeeded** and that its output reads `runner-boot-ok`.
  3. Look up the run on the new runner.

     ```bash
     agentsfleet --api <API_BASE> platform runners runs <RUNNER_ID> --fleet <FLEET_ID> --json
     ```

     ```json
     {"items": [{"turn_id": "<varies>", "kind": "fresh", "outcome": "succeeded"}]}
     ```

     Find the saved `turn_id` in `items` and check its `kind` and `outcome` against the example.

  Fleet creation leaves runner selection to the scheduler. Mark the new runner proven only after a fresh run on that runner succeeds with the expected shell output.

## Common problems

Each line was measured on Nov 30, 2026, while adding a second development runner on Amazon Web Services (AWS).

- **Cordon only to take a runner out of service.** It pauses the runner, which stays up and takes no work.
  Lift it with `agentsfleet platform runners uncordon <RUNNER_ID>`, or `undrain` for a drain.
  Never cordon a shared runner to steer one test's placement, because every fleet's new work moves elsewhere.
- **A cloud runner runs on-demand.** Spot `m8i.2xlarge` in `us-east-1` was reclaimed twice in one hour.
  Firecracker needs `/dev/kvm`, so launch an 8th-generation Intel type with `--cpu-options NestedVirtualization=enabled`, or a `.metal` type.
- **One WireGuard peer per host.** Two hosts on one peer disconnect each other.
  Create the peer with a file argument: `fly wireguard create agentsfleet-dev iad <HOST> <FILE>`.
  The argument `-` becomes a file named `-`, not standard output.
- **Join Tailscale with the runner OAuth client.** The CI client may only create `tag:ci` keys, so `tag:worker` is refused.
  Read `op://$VAULT_PROD/tailscale-worker` and write `<oauth-secret>?ephemeral=false&preauthorized=true` to a key file.
  Run `tailscale up --auth-key=file:<KEY_FILE> --advertise-tags=tag:worker --ssh --hostname=<HOST>`, then delete the key file.
- **Copy large files over a direct path.** Through Tailscale's relay, 18 MB of a 42 MB binary took several minutes.
  Over direct SSH, the whole set of about 200 MB took 133 s.
