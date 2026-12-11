#!/usr/bin/env bash
# Delegates admin workspace vault bag sync to `scripts/env-ctl sync-vault`
# driven by `deploy/manifest.toml`. Kept as a thin wrapper so existing
# operator commands and playbooks continue working unchanged.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"
# shellcheck source=playbooks/lib/common.sh
source "$script_dir/common.sh"

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool curl
playbooks_require_tool python3

if [ "${ALLOW_PLATFORM_SECRET_WRITES:-0}" != "1" ]; then
  echo "ERROR: platform-secret write approval required." >&2
  echo "Set ALLOW_PLATFORM_SECRET_WRITES=1 after Indy approves the target." >&2
  exit 1
fi

env_name="${ENV:-}"
secret_name="${1:-}"

case "$env_name" in
  dev|prod) ;;
  *)
    echo "ERROR: ENV must be dev or prod" >&2
    exit 2
    ;;
esac

if [ -z "$secret_name" ]; then
  echo "ERROR: unsupported platform secret: <empty>" >&2
  exit 2
fi

args=(sync-vault --env "$env_name" --bag "$secret_name")
if [ -n "${VAULT:-}" ]; then
  args+=(--vault "$VAULT")
fi

exec python3 "$repo_root/scripts/env-ctl" "${args[@]}"
