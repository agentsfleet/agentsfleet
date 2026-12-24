#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=playbooks/lib/common.sh
source "$script_dir/common.sh"

playbooks_require_vault_read_approval
playbooks_require_op_auth
playbooks_require_tool curl
playbooks_require_tool jq

if [ "${1:-}" != check-mcp ] && [ "${ALLOW_PLATFORM_SECRET_WRITES:-0}" != "1" ]; then
  echo "ERROR: platform-secret write approval required." >&2
  echo "Set ALLOW_PLATFORM_SECRET_WRITES=1 after Indy approves the target." >&2
  exit 1
fi

env_name="${ENV:-}"
secret_name="${1:-}"

catalogue_bags() {
  bun "$script_dir/../../scripts/connector-catalogue/command.ts" bags
}

if [ "$secret_name" = "all" ]; then
  profiles="$(catalogue_bags)"
  for bag in \
    app-github app-slack app-linear app-jira app-zoho app-notion-mcp app-sentry-mcp app-pushover \
    mail-smtp memory-openai analytics-posthog approval-signing decision-typesafe \
    storage-r2 search-parallel search-exa model-blazeinfer model-openrouter model-anthropic; do
    if [[ "$bag" = *-mcp ]] && ! grep -q "^$bag " <<<"$profiles"; then
      continue
    fi
    bash "$0" "$bag"
  done
  exit 0
fi

case "$env_name" in
  dev)
    vault="${VAULT:-ZMB_CD_DEV}"
    api_base="https://api-dev.agentsfleet.net"
    ;;
  prod)
    vault="${VAULT:-ZMB_CD_PROD}"
    api_base="https://api.agentsfleet.net"
    ;;
  *)
    echo "ERROR: ENV must be dev or prod" >&2
    exit 2
    ;;
esac

# Check before a dev wipe. Restore only additional clients after the baseline "all".
if [[ "$secret_name" = check-mcp || "$secret_name" = configured-mcp ]]; then
  if [[ "$env_name" != dev || "$vault" != ZMB_CD_DEV ]]; then
    echo "MCP rebuild requires dev and ZMB_CD_DEV" >&2
    exit 2
  fi
  profiles="$(catalogue_bags)"
  titles="$(op item list --vault "$vault" --format json | jq -r '.[].title')"
  while read -r bag auth; do
    item="${bag#app-}-app"
    field=client_secret
    if [[ "$auth" = none ]]; then field=pkce_secret; fi
    status=missing
    if grep -Fxq "$item" <<<"$titles"; then
      status="$(op item get "$item" --vault "$vault" --format json | jq -er --arg field "$field" '
        def filled($key): any(.fields[]; .label == $key and ((.value // "") | test("[^[:space:]]")));
        if (filled("client_id") | not) then "pending client_id"
        elif filled($field) then "ready" else "incomplete" end')"
    fi
    echo "$bag — $status"
    if [[ "$status" = incomplete ]]; then exit 1; fi
    case "$bag" in
      app-notion-mcp|app-sentry-mcp) [[ "$status" = ready ]] || exit 1 ;;
      *) if [[ "$secret_name" = configured-mcp && "$status" = ready ]]; then bash "$0" "$bag"; fi ;;
    esac
  done <<<"$profiles"
  exit 0
fi

# The 1Password item holding a model provider's key.
provider_item() {
  case "$1" in
    openrouter) echo "openrouter-api-token" ;;
    anthropic) echo "agentsfleet-anthropic-api-token" ;;
    *) echo "$1" ;;
  esac
}

declare -a field_refs
# Fields whose value is fixed by the bag, not read from 1Password.
declare -a field_literals=()
secret_kind="platform_key"
case "$secret_name" in
  app-github)
    field_refs=(
      "app_id|github-app/app_id"
      "app_slug|github-app/app_slug"
      "client_id|github-app/client_id"
      "client_secret|github-app/client_secret"
      "private_key_pem|github-app/private_key_pem"
      "webhook_secret|github-app/webhook_secret"
    )
    ;;
  app-slack)
    field_refs=(
      "client_id|slack-app/client_id"
      "client_secret|slack-app/client_secret"
      "signing_secret|slack-app/signing_secret"
    )
    ;;
  mail-smtp)
    # The invite email's relay. Five fields, no test field: the integration
    # lane seals its own bag pointing at a loopback relay instead
    # (rustd/crates/daemon/afd_api/tests/integration_invite_email.rs).
    field_refs=(
      "host|smtp-relay/host"
      "port|smtp-relay/port"
      "username|smtp-relay/username"
      "password|smtp-relay/password"
      "from_address|smtp-relay/from_address"
    )
    ;;
  app-*-mcp)
    # Resolve only reviewed IDs. The manifest cannot choose a vault item or field.
    auth="$(catalogue_bags | awk -v id="$secret_name" '$1 == id {print $2}')"
    op_item="${secret_name#app-}-app"
    field_refs=("client_id|$op_item/client_id")
    case "$auth" in
      none) field_refs+=("pkce_secret|$op_item/pkce_secret") ;;
      client_secret_post|client_secret_basic) field_refs+=("client_secret|$op_item/client_secret") ;;
      *) echo "Unknown or retired MCP profile" >&2; exit 2 ;;
    esac
    ;;
  app-zoho | app-jira)
    op_item="${secret_name#app-}-app"
    field_refs=(
      "client_id|$op_item/client_id"
      "client_secret|$op_item/client_secret"
    )
    ;;
  app-linear)
    field_refs=(
      "client_id|linear-app/client_id"
      "client_secret|linear-app/client_secret"
      "signing_secret|linear-app/signing_secret"
    )
    ;;
  app-pushover)
    # Platform Pushover application token and subscription code. Read from the
    # system workspace when starting a Pushover connect and sending notifications.
    field_refs=(
      "token|pushover-app/token"
      "subscription_code|pushover-app/subscription_code"
    )
    ;;
  memory-openai)
    # Semantic memory embeddings and single-call fact reconciliation key.
    # Read from the system workspace vault at runtime; no daemon env var needed.
    field_refs=(
      "api_key|mem0/openai-api-key"
    )
    ;;
  analytics-posthog)
    # Product analytics project key; read from the system workspace vault at startup.
    field_refs=(
      "api_key|posthog-${env_name}/credential"
    )
    ;;
  approval-signing)
    # The deployment-level HMAC key. The daemon reads it as a vault row, never
    # from the environment, so this sync is what puts it in reach. The row
    # name and the 1Password item name differ on purpose: the daemon's key is
    # `approval-signing` (`afd_vault::platform::APPROVAL_SIGNING`) while the
    # item has always been `approval-signing-secret`.
    field_refs=(
      "webhook_secret|approval-signing-secret/credential"
    )
    ;;
  decision-typesafe)
    # The decision model's key: a durable task's goal check calls TypeSafe
    # with it. The daemon reads it only from this system-workspace row, named
    # `decision-<api>` (`afd_credential::provider::decision`).
    field_refs=(
      "api_key|typesafe/credential"
    )
    ;;
  storage-r2)
    # The task checkpoint bucket's scoped keys. `[checkpoint.storage]` names
    # this row as its `credential_name`; the reader takes exactly these two
    # fields (`afd_fleet::durable_task::storage::backend`).
    field_refs=(
      "access_key_id|cloudflare-r2/access-key-id"
      "secret_access_key|cloudflare-r2/secret-access-key"
    )
    ;;
  search-parallel | search-exa)
    # The web search vendors' keys. The daemon reads each from the system
    # workspace row `search-<vendor>`, field `api_key`
    # (`afd_fleet::run::web::credential`); without them web search has no key.
    op_item="${secret_name#search-}"
    field_refs=(
      "api_key|$op_item/credential"
    )
    ;;
  model-blazeinfer | model-openrouter | model-anthropic)
    # A platform model provider's key. The daemon resolves the platform
    # default's key from the system workspace by `meta_provider`
    # (`afd_credential::provider::managed`), named `model-<provider>`.
    provider="${secret_name#model-}"
    secret_kind="provider_key"
    field_refs=(
      "api_key|$(provider_item "$provider")/credential"
    )
    field_literals=(
      "provider|$provider"
    )
    ;;
  *)
    echo "ERROR: unsupported platform secret: ${secret_name:-<empty>}" >&2
    exit 2
    ;;
esac

api_key="$(op read "op://$vault/agentsfleet-admin/api-key")"
workspace_id="$(op read "op://$vault/agentsfleet-admin/platform_admin_workspace_id")"

if ! [[ "$api_key" =~ ^ak_[A-Za-z0-9_-]+$ ]]; then
  echo "ERROR: agentsfleet-admin/api-key is missing or malformed" >&2
  exit 1
fi
uuidv7_pattern='^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$'
if ! [[ "$workspace_id" =~ $uuidv7_pattern ]]; then
  echo "ERROR: agentsfleet-admin/platform_admin_workspace_id is not UUIDv7" >&2
  exit 1
fi

umask 077
work_dir="$(mktemp -d)"
pairs_file="$work_dir/pairs"
data_file="$work_dir/data.json"
payload_file="$work_dir/payload.json"
curl_config="$work_dir/curl.conf"
list_file="$work_dir/list.json"
response_file="$work_dir/response.json"

cleanup() {
  unset api_key workspace_id
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

printf 'fail\nsilent\nshow-error\n' >"$curl_config"
printf 'header = "Authorization: Bearer %s"\n' "$api_key" >>"$curl_config"
printf 'header = "Content-Type: application/json"\n' >>"$curl_config"
unset api_key

: >"$pairs_file"
for entry in "${field_refs[@]}"; do
  json_key="${entry%%|*}"
  item_field="${entry#*|}"
  value="$(op read "op://$vault/$item_field")"
  if [ -z "$value" ]; then
    echo "ERROR: empty 1Password field: $item_field" >&2
    exit 1
  fi
  printf '%s\0%s\0' "$json_key" "$value" >>"$pairs_file"
  unset value
done
for entry in ${field_literals[@]+"${field_literals[@]}"}; do
  printf '%s\0%s\0' "${entry%%|*}" "${entry#*|}" >>"$pairs_file"
done

jq -Rs '
  split("\u0000")
  | if .[-1] == "" then .[:-1] else . end
  | . as $parts
  | reduce range(0; ($parts | length); 2) as $index
      ({}; . + {($parts[$index]): $parts[$index + 1]})
' "$pairs_file" >"$data_file"

secrets_url="$api_base/v1/workspaces/$workspace_id/secrets"
curl --config "$curl_config" \
  --output "$list_file" \
  "$secrets_url"

if jq -e --arg name "$secret_name" \
  '(.secrets // []) | any(.name == $name)' "$list_file" >/dev/null; then
  method=PUT
  endpoint="$secrets_url/$secret_name"
  jq -n --slurpfile data "$data_file" \
    '{data: $data[0]}' >"$payload_file"
  outcome=replaced
else
  method=POST
  endpoint="$secrets_url"
  jq -n --arg name "$secret_name" --arg kind "$secret_kind" --slurpfile data "$data_file" \
    '{name: $name, kind: $kind, data: $data[0]}' >"$payload_file"
  outcome=created
fi

curl --config "$curl_config" \
  --request "$method" \
  --data-binary "@$payload_file" \
  --output "$response_file" \
  "$endpoint"

jq -e --arg name "$secret_name" '.name == $name' \
  "$response_file" >/dev/null
echo "✓ $secret_name $outcome in $env_name admin workspace"
