#!/usr/bin/env bash
# model-catalogue - Model Catalogue Priming Playbook
#
# model.platform_models and model.platform_model_prices start empty.
# Review the curated identity/price diff before approving one environment.
# The write requires an approval variable and, on prod, a typed target name.
#
# Required environment variables:
#   ACTION=diff|apply                Which arm to run
#   ENV=dev|prod                     Target environment (explicit, no "all")
#   ALLOW_VAULT_READS=1              Both arms read the vault
#   ALLOW_MODEL_CATALOGUE_WRITES=1   ACTION=apply only
#
# Usage:
#   ACTION=diff  ENV=dev ALLOW_VAULT_READS=1 ./00_gate.sh
#   ACTION=apply ENV=dev ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 ./00_gate.sh
#
# Exit: 0 success · 1 step failure · 2 invalid input (before any step runs)
#
# NOTE: No "all" option — rate writes run against one environment per
# invocation, the same rule the destructive playbooks follow.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

readonly ACTION_DIFF="diff"
readonly ACTION_APPLY="apply"
readonly ENV_DEV="dev"
readonly ENV_PROD="prod"
readonly INVALID_INPUT=2

usage() {
  echo "Usage: ACTION=diff|apply ENV=dev|prod ALLOW_VAULT_READS=1 ./00_gate.sh" >&2
}

# Input validation runs to completion BEFORE any step is dispatched, so an
# invalid invocation cannot reach a vault read, let alone a write.
action="${ACTION:-}"
if [ "$action" != "$ACTION_DIFF" ] && [ "$action" != "$ACTION_APPLY" ]; then
  echo "❌ ERROR: ACTION must be '$ACTION_DIFF' or '$ACTION_APPLY'" >&2
  usage
  exit "$INVALID_INPUT"
fi

# "all" is rejected by name as well as by the allowlist below, because it is the
# value an operator is most likely to reach for — and catalogue rows are
# billing rates, so writing two environments from one command is never right.
env_mode="${ENV:-}"
if [ "$env_mode" != "$ENV_DEV" ] && [ "$env_mode" != "$ENV_PROD" ]; then
  echo "❌ ERROR: ENV must be '$ENV_DEV' or '$ENV_PROD' (never 'all' — one environment per invocation)" >&2
  usage
  exit "$INVALID_INPUT"
fi

if [ "$action" = "$ACTION_APPLY" ] && [ "${ALLOW_MODEL_CATALOGUE_WRITES:-0}" != "1" ]; then
  echo "❌ ERROR: ALLOW_MODEL_CATALOGUE_WRITES=1 required for ACTION=$ACTION_APPLY" >&2
  echo "Catalogue rows are billing rates. Run ACTION=$ACTION_DIFF first and read the diff." >&2
  exit "$INVALID_INPUT"
fi

export ENV="$env_mode"
export VAULT_DEV="${VAULT_DEV:-ZMB_CD_DEV}"
export VAULT_PROD="${VAULT_PROD:-ZMB_CD_PROD}"

run_step() {
  local step="$1"
  if [ ! -x "$step" ]; then
    echo "Not executable: $step" >&2
    exit 1
  fi
  "$step"
}

# The diff arm is read-only and always runs, including as the first half of
# apply, so the rates an apply writes are printed in the same run. On prod the
# typed target word is the pause between reading them and writing; on dev the
# approval variable stands in for it, so review the diff before approving.
run_step "$SCRIPT_DIR/01_diff.sh"

if [ "$action" = "$ACTION_APPLY" ]; then
  run_step "$SCRIPT_DIR/02_apply.sh"
  run_step "$SCRIPT_DIR/03_verify.sh"
fi

echo "✅ model-catalogue $action complete (env: $env_mode)"
