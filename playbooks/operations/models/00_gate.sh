#!/usr/bin/env bash
# Publish the model prices to one environment. Customers are charged these prices.
#
#   ENV=dev|prod          one environment per run
#   ACTION=diff|apply     diff prints what would change, with old and new prices; apply prints it, then writes it
#   ALLOW_VAULT_READS=1   the database address comes from the vault
#   ALLOW_MODEL_WRITES=1  apply only; prod also asks for the typed word prod
#
# Exit: 0 success, 1 failure, 2 invalid input, refused before any vault read
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=playbooks/lib/common.sh
source "$SCRIPT_DIR/../../lib/common.sh"

refuse() {
  echo "❌ ERROR: $1" >&2
  exit 2
}

case "${ENV:-}" in
  dev) item="${VAULT_DEV:-ZMB_CD_DEV}/planetscale-dev" ;;
  prod) item="${VAULT_PROD:-ZMB_CD_PROD}/planetscale-prod" ;;
  *) refuse "ENV must be dev or prod" ;;
esac
case "${ACTION:-}" in
  diff) ;;
  apply) [ "${ALLOW_MODEL_WRITES:-0}" = 1 ] || refuse "apply needs ALLOW_MODEL_WRITES=1. Run ACTION=diff first and read the prices" ;;
  *) refuse "ACTION must be diff or apply" ;;
esac

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool bun
DATABASE_URL="$(op read "op://$item/migrator-connection-string")"
export DATABASE_URL

# Apply prints the prices too, so the word typed on prod answers what was just read.
bun "$SCRIPT_DIR/seed.ts"
if [ "$ACTION" = apply ]; then
  playbooks_confirm_target "$ENV" "$ENV"
  bun "$SCRIPT_DIR/seed.ts" --apply
fi
echo "✅ models $ACTION complete (env: $ENV)"
