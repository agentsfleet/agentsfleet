---
type: how-to
audience: operator
verified: 2026-11-30
product_version: 0.90.0
executable: false
---

# Bootstrap the Development Runner

## What this does

The Human prepares the host and provider state, and the Agent prepares the host.
The operator registers the runner with the command-line interface (CLI), and the Pipeline deploys and verifies it.
It ends with the first fully green development run.

## Before you begin

[Step 04](../04_deploy_dev/001_playbook.md) is green and `DEV_RUNNER_READY` is `false`.
The tailnet policy from step 02 lets `tag:ci` reach `tag:worker`.

## Steps

### 1. Human prepares the host

From the provider console, install Debian 13, create the non-root deploy user and install Tailscale.
Join the tailnet:

```bash
sudo tailscale up \
  --advertise-tags=tag:worker \
  --hostname "agentsfleet-dev-runner-ant" \
  --ssh
```

Store `tailscale-hostname` and `deploy-user` in `op://<VAULT_DEV>/agentsfleet-dev-runner-ant`.
Tailscale Secure Shell (SSH) distributes and checks host keys; the automation never disables host-key verification.

### 2. Agent prepares the host

After the Human approves the fresh-host change, run:

```bash
ALLOW_VAULT_READS=1 ALLOW_RUNNER_HOST_PREPARE=1 \
  ./playbooks/founding/05_runner_bootstrap_dev/prepare.sh
```

The last line is `PASS: agentsfleet-dev-runner-ant host preparation completed`.
The script first refuses a host whose cgroup v2 lacks the `cpu` or `memory` controller.
It installs host packages, turns on IPv4 forwarding and creates deployment directories.

The native connection gate requires OpenSSL 3.5 or newer with QUIC and hybrid key exchange, provided by Debian 13.
Preparation installs OpenSSL and the WireGuard tools on this host alone, because only development runs that gate and the Fly peer.

It installs no runner binary, writes no token and starts no service.

### 3. Human and Agent prime the database

1. Follow [`admin_bootstrap`](../../operations/admin_bootstrap/001_playbook.md) with `ENV=dev`. The Human completes dashboard signup and console actions.
2. Work through [Prime a clean database](../../hosted/README.md#prime-a-clean-database) steps 3 to 6, with vault names from the development environment.
   Stop there: step 4 below enrolls the runner, step 5 redeploys, and [step 06](../06_verify_dev/001_playbook.md) covers observability.
3. Leave runner-dependent live acceptance for step 06.
   The first acceptance run after the step 5 deploy creates the fixture person's workspaces and fails on the Slack and GitHub journeys until the Human [restores the fixture connections](../../hosted/README.md#restore-the-fixture-connections) and the acceptance jobs rerun.
4. Restart with the [development deploy commands](../../deploy/dev/001_playbook.md#steps) while the runner stays disabled.

### 4. Operator registers the runner

The operator uses the CLI session from `admin_bootstrap`, which holds the `runner:register` and `runner:write` scopes.
Follow [runner onboarding, steps 2 and 3](../../operations/runner_onboarding/001_playbook.md#steps) with these values:

- Set `VAULT` to `<VAULT_DEV>` and `<RUNNER_ITEM>` to `agentsfleet-dev-runner-ant`.
- Pass `--labels dev`. The `--host-id` is the item's `tailscale-hostname`, `agentsfleet-dev-runner-ant`.
- Save the token straight into the item's concealed `runner-token` field.

Never store a placeholder token.
If the token is lost, run `agentsfleet platform runners rotate-token <RUNNER_ID> --token-out <FILE>` and store the new file the same way.
`<RUNNER_ID>` is the `ID` from `agentsfleet platform runners list`, and `<FILE>` is a new private file.

### 5. Agent enables the runner and deploys

```bash
gh variable set DEV_RUNNER_READY --body true --repo agentsfleet/agentsfleet
```

Then start and watch a run with the [development deploy commands](../../deploy/dev/001_playbook.md#steps).
Record its `run_id` as `DEV_VERIFY_RUN_ID` for step 06.

In `metal / deploy-metal`, the Pipeline installs the tracked systemd unit and writes the environment file without exposing the token.
It turns on IPv4 forwarding and starts the service.
It fails unless `cpu` and `memory` are delegated to the service and forwarding is on.

## Verify it works

Every job in the [development job table](../../deploy/dev/001_playbook.md#verify-it-works) passes, `deploy-metal` and `qualify-candidate` included.
Continue to [step 06](../06_verify_dev/001_playbook.md).
