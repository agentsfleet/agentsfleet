#!/usr/bin/env bash
# 02_apply.sh - The guarded write.
#
# The approval variable is checked here as well as at the gate so invoking
# this step directly cannot bypass it. On prod the operator types the
# environment; on dev the approval variable is the confirmation.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../lib/common.sh
source "${SCRIPT_DIR}/../../lib/common.sh"
# shellcheck source=./lib.sh
source "${SCRIPT_DIR}/lib.sh"

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool bun

echo ""
echo "== model-catalogue Section 2: apply =="
echo ""

# Double-check: the gate validated this, and so does the step, so running the
# step directly cannot bypass the approval.
if [ "${ALLOW_MODEL_CATALOGUE_WRITES:-0}" != "1" ]; then
  echo "ERROR: ALLOW_MODEL_CATALOGUE_WRITES=1 required" >&2
  exit 1
fi

env_label="${ENV:-}"
if [ "$env_label" != "dev" ] && [ "$env_label" != "prod" ]; then
  echo "ERROR: ENV must be 'dev' or 'prod'" >&2
  exit 1
fi

echo "================================================"
echo "TARGET: $env_label"
echo "================================================"
echo "⚠️  This replaces identities and billing prices in model.platform_models and model.platform_model_prices in $env_label."
echo ""
if ! playbooks_confirm_target "$env_label" "$env_label"; then
  echo "Nothing was written." >&2
  exit 1
fi

catalogue_export_database_url

root="$(catalogue_repo_root)"
cd "$root"

bun "$CATALOGUE_SEED_SCRIPT" --apply

echo ""
echo "✅ catalogue applied to env: $env_label"
