#!/usr/bin/env bash
# Publish the model prices to one environment. Customers are charged these prices.
#
#   ENV=dev|prod ACTION=diff|apply ALLOW_VAULT_READS=1 [ALLOW_MODEL_WRITES=1] ./00_gate.sh
set -euo pipefail

# shellcheck source=playbooks/lib/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../lib/common.sh"

playbooks_publish_list models ALLOW_MODEL_WRITES
