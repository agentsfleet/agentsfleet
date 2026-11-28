# Checks on the tree rather than the product. check-deploy-safety rides lint-all,
# check-release-candidate rides check-gh-actions-valid and check-vault-gate-parity
# rides check-playbooks, so CI's lint jobs run all three.

.PHONY: check-vault-gate-parity check-deploy-safety check-runner-collector-admission
.PHONY: check-release-candidate check-gh-actions-valid

ACTIONLINT ?= actionlint

check-release-candidate: ## Prove candidate promotion rejects untrusted, mismatched and tampered artifacts
	@python3 scripts/test_release_candidate.py

check-gh-actions-valid: check-release-candidate  ## Validate .github/ — actionlint (YAML + run: shellcheck), make-target refs in workflows and actions, check-release-candidate
	@echo "→ [gh-actions] Running actionlint on workflows..."
	@$(call _need,$(ACTIONLINT),mise install actionlint)
	@$(ACTIONLINT) .github/workflows/*.yml
	@# What workflows run that actionlint cannot see is ast-grep's (lint-source).
	@echo "→ [gh-actions] Verifying make targets referenced in workflows and actions..."
	@# A self-reference is filtered out: $(MAKE) recurses even under -n, so it
	@# would fork-bomb. `make -C`/`-f` names another tree and is skipped. Existence
	@# is read from "No rule to make target" on stderr, not the exit code, because
	@# a recipe with $(MAKE) executes under -n and may fail for other reasons.
	@FAIL=0; \
	TGTS=$$(awk '{ \
	    if (!match($$0, /^[[:space:]]*(-[[:space:]]+)?(run:[[:space:]]*)?make[[:space:]]/) && \
	        !match($$0, /(sudo|\$$\()[[:space:]]*make[[:space:]]/)) next; \
	    rest = substr($$0, RSTART + RLENGTH); \
	    sub(/[0-9]*[;|&)<>#].*/, "", rest); \
	    n = split(rest, word, /[[:space:]]+/); \
	    for (i = 1; i <= n; i++) { \
	      if (word[i] == "") continue; \
	      if (word[i] ~ /^(-C|-f|--directory|--file|--makefile)/) break; \
	      if (word[i] ~ /^-/) continue; \
	      if (word[i] !~ /^[A-Za-z0-9_][A-Za-z0-9_.\/-]*$$/) break; \
	      print word[i]; \
	    } \
	  }' $$(find .github/workflows -name '*.yml' -o -name '*.yaml') $$(find .github/actions -type f) \
	  | grep -v '^check-gh-actions-valid$$' | sort -u); \
	if [ -z "$$TGTS" ]; then echo "✗ [gh-actions] make-target scan matched nothing — the scan is broken, not the tree"; exit 1; fi; \
	for tgt in $$TGTS; do \
 err=$$($(MAKE) -n "$$tgt" 2>&1 >/dev/null || true); \
 if echo "$$err" | grep -qE "No rule to make target [\`']?$$tgt[\`']?"; then \
 echo "✗ '.github/' references 'make $$tgt' which is not a known target"; \
	    FAIL=1; \
 fi; \
	done; \
	if [ $$FAIL -eq 1 ]; then echo "✗ workflow target reference check failed"; exit 1; fi; \
	echo "✓ [gh-actions] actionlint + make-target refs all green"

check-vault-gate-parity:  ## Every playbooks/operations/ script that reads the vault calls both approval + auth gates
	@echo "→ [playbooks] vault-gate parity — every operations script that reads the vault passes both gates..."
	@# A vault reader is found by its `op://` reference, the one thing every read
	@# spelling shares; only whole-line comments are dropped. A scan that matched
	@# nothing proved nothing, so it fails.
	@FAIL=0; \
	READERS=$$(for f in $$(find playbooks/operations -name '*.sh' | sort); do \
	  grep -vE '^[[:space:]]*#' "$$f" | grep -qF 'op://' && echo "$$f"; \
	done); \
	if [ -z "$$READERS" ]; then echo "✗ [playbooks] vault-gate parity scan matched no vault readers — the scan is broken, not the tree"; exit 1; fi; \
	for f in $$READERS; do \
	  for sym in 'lib/common.sh' 'playbooks_require_vault_read_approval' 'playbooks_require_op_auth'; do \
	    grep -q "$$sym" "$$f" || { echo "✗ $$f reads the vault but never calls: $$sym"; FAIL=1; }; \
	  done; \
	done; \
	if [ $$FAIL -eq 1 ]; then echo "✗ [playbooks] vault-gate parity failed — add the common.sh preamble (see playbooks/operations/ip_allowlisting/01_egress_inventory.sh)"; exit 1; fi; \
	echo "✓ [playbooks] every vault-reading operations script passes both gates"
	@echo "→ [playbooks] vault-gate self-tests..."
	@bash playbooks/operations/credential_rotation/vault_gate_test.sh

check-deploy-safety: check-runner-collector-admission  ## shellcheck + every *_test.sh suite under deploy/baremetal/ + the local-development suites + the Fly deploy proofs + the Docker receiver-admission proof
	@# deploy/ is outside lint-shell's glob. Suites are found by name; a case
	@# needing a Linux tool skips locally and hard-fails when CI is set.
	@$(call _need,$(SHELLCHECK),mise install shellcheck)
	@$(SHELLCHECK) --severity=error -x deploy/baremetal/*.sh
	@PLAYBOOK_TEST_SCRUB="$(PLAYBOOK_TEST_SCRUB)" bash scripts/run-playbook-tests.sh deploy/baremetal
	@bash scripts/local-dev-test.sh
	@bun test deploy/local/bootstrap.test.ts
	@bash deploy/local/linux_test.sh
	@python3 scripts/deploy_fly_test.py

check-runner-collector-admission:  ## Prove the root-only receiver boundary in an isolated network namespace
	@docker build --tag agentsfleet-runner-collector-admission-test --file scripts/fixtures/runner-collector-admission.Dockerfile scripts/fixtures
	@docker run --rm --network=none --cap-add=NET_ADMIN --env NO_PROXY=127.0.0.1,localhost --mount "type=bind,src=$(CURDIR),dst=/repository,readonly" agentsfleet-runner-collector-admission-test
