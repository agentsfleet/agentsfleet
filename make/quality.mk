.PHONY: check-models lint-all lint-source lint-rustd lint-website lint-app lint-design-system lint-cli lint-shell check-playbooks check-playbooks-refs


# ast-grep source rules (sgconfig.yml). `test` first: each rule must refuse its
# regression before a clean scan means anything. `--no-install` runs only the
# pinned version. `--no-ignore hidden` reaches .github/; .git/ is excluded by glob.
AST_GREP := bunx --bun --no-install ast-grep

lint-source:  ## Source rules over code, docs, tests, workflows and infra (ast-grep test + scan)
	@echo "→ [source] ast-grep rule tests, then the scan..."
	@$(AST_GREP) test --skip-snapshot-tests
	@$(AST_GREP) scan --no-ignore hidden --globs '!.git/**'
	@echo "✓ [source] clean"

lint-website:  ## Lint website only (Oxlint + tsrs)
	@echo "→ [website] Running Oxlint + TypeScript check..."
	@cd ui/packages/website && bun run lint
	@cd ui/packages/website && bun run typecheck
	@echo "✓ [website] Lint passed"

lint-app: lint-source  ## Lint ui/packages/app only (Oxlint + tsrs + source rules)
	@echo "→ [app] Running Oxlint + TypeScript check..."
	@bun scripts/sync-human-app.mjs --check
	@cd ui/packages/app && bun run lint
	@cd ui/packages/app && bun run typecheck
	@echo "✓ [app] Lint passed"

lint-design-system: lint-source  ## Lint ui/packages/design-system only (Oxlint + tsrs + source rules)
	@echo "→ [design-system] Running Oxlint + TypeScript check..."
	@cd ui/packages/design-system && bun run lint
	@echo "✓ [design-system] Lint passed"

lint-cli: lint-source  ## Lint agentsfleet CLI and its public text
	@echo "→ [agentsfleet] Oxlint + runtime/const audits + tsrs..."
	@cd cli && bun run lint
	@echo "✓ [agentsfleet] Lint passed"

# A repository convention rather than compile correctness, so it rides lint-all.
check-models:  ## Check the curated model catalogue: identities, context evidence and exact sourced prices
	@echo "→ [models] Checking curated identities, context evidence and exact sourced prices..."
	@bun run --bun tsrs --project scripts/catalogue/tsconfig.json
	@bun test scripts/model-catalogue scripts/connector-catalogue
	@bun scripts/model-catalogue/check.mjs

# No `lint-source` prerequisite: lint-all already runs it once. `--all-targets`,
# so a test file is no refuge from clippy.
# The version CI installs too (`.github/workflows/test-unit-rustd.yml`).
CARGO_SHEAR_VERSION := 1.14.0

lint-rustd:  ## Lint the Rust workspace (rustfmt + clippy + cargo shear + guffbolt and guffbolt-ai standalone and their docs, warnings are errors)
	@$(_RUSTD_NEED_CARGO)
	@$(call _need,cargo-shear,mise use -g cargo:cargo-shear@$(CARGO_SHEAR_VERSION))
	@python3 scripts/rustd_coverage_test.py
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] rustfmt --check" -- cargo fmt --check
	@# --all-features: `test-util` code compiles only with it, and lint must see it.
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] clippy -D warnings" -- \
	  cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
	@# Dead-code lints stop at a crate's edge; shear fails unused dependencies.
	@# Its unlinked-file notes stay warnings: `#[path]` suites read as unlinked.
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] cargo shear" -- cargo shear --locked
	@# guffbolt and guffbolt-ai ship alone: packaged and built outside the workspace,
	@# from crates.io only. guffbolt is verified against the packaged guffbolt-ai,
	@# which cargo serves from a local registry under target/package.
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] guffbolt standalone" -- cargo publish -p guffbolt-ai -p guffbolt --dry-run --allow-dirty --locked
	@# Both crates are documented for outside readers, and most of their API sits
	@# behind a feature. No other step builds the docs, and a link from
	@# always-built docs to a gated item breaks only with the feature off.
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] guffbolt docs, default features" -- cargo doc --locked --no-deps -p guffbolt-ai -p guffbolt
	@# `reqwest` alone builds the providers module with no provider in it, where a
	@# factory's name in the module's table has nothing to link to.
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] guffbolt-ai docs, no provider" -- cargo doc --locked --no-deps -p guffbolt-ai --features reqwest
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] guffbolt docs, all features" -- cargo doc --locked --no-deps --all-features -p guffbolt-ai -p guffbolt
	@# guffbolt-ai's default build links only the four crates its types are written
	@# in; every wire crate waits behind a feature (M253_004 Dimension 1.3).
	@# The Fireworks live example spends money on a real key, so it runs by hand
	@# only: no workflow or make recipe names it (M253_004 Dimension 13.2,
	@# no_ci_lane_runs_the_fireworks_live_tests). `[_]` keeps this line unmatched.
	@! grep -rnwE 'fireworks[_]live' .github/workflows make Makefile || { echo "a CI lane runs the Fireworks live example"; exit 1; }
	@# A durable task's config sections are `[durable_tasks]` and
	@# `[fleet.durable_tasks]`, and nothing aliases the old `[tasks]`.
	@! git grep --untracked -nE '^\[(fleet\.)?tasks(\.[a-z_]+)?\]' -- '*.toml' || { echo "a config names the retired [tasks] section; it is [durable_tasks]"; exit 1; }
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] guffbolt-ai default build" -- sh -c 'extra=$$(cargo tree -q --locked -p guffbolt-ai -e normal --no-default-features --depth 1 --prefix none --format "{p}" | tail -n +2 | cut -d" " -f1 | sort -u | grep -vxE "bytes|futures-util|serde|serde_json"); test -z "$$extra" || { echo "guffbolt-ai default build links: $$extra"; exit 1; }'
	@# agentsfleet reaches rig only through guffbolt-ai: no other crate links
	@# rig-core but af_observability, whose provider labels are read from rig's
	@# registry. Dev-dependencies are a suite's (M253_004 Dimension 12.1).
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] rig only through guffbolt-ai" -- sh -c 'extra=$$(cargo tree -q --locked --workspace --all-features --target all -e normal,build -i rig-core --depth 1 --prefix none --format "{p}" | tail -n +2 | cut -d" " -f1 | sort -u | grep -vxE "guffbolt-ai|af_observability"); test -z "$$extra" || { echo "rig-core linked directly by: $$extra"; exit 1; }'

SHELLCHECK ?= shellcheck

lint-shell:  ## shellcheck scripts/*.sh at error level, and the agentsfleet.dev installer and its test at every level
	@echo "→ [shell] Running shellcheck on scripts/*.sh and the installer..."
	@$(call _need,$(SHELLCHECK),mise install shellcheck)
	@# Error level is the floor for scripts/ until its warnings are fixed;
	@# `-x` follows `source` into sibling scripts.
	@$(SHELLCHECK) --severity=error -x scripts/*.sh
	@# The installer is what `curl | bash` runs, so it meets every severity.
	@$(SHELLCHECK) -s bash ui/agentsfleet.dev/dist/install.sh ui/agentsfleet.dev/install_test.sh
	@echo "✓ [shell] shellcheck passed (scripts/ at error level, installer at every level)"

lint-all: lint-rustd lint-source check-models lint-website lint-app lint-design-system lint-cli lint-shell check-gh-actions-valid check-playbooks check-deploy-safety  ## Run all linters + quality gates
	@echo "✓ All lint checks passed"

# Deployment inputs dropped before each playbook suite, so a developer's shell
# cannot change a result (AGENTSFLEET_API_URL and VAULT_DEV both have). CI sets
# none of them.
PLAYBOOK_TEST_SCRUB = -u ENV -u STAGE -u ACTION -u PUSH -u REVISION \
  -u VAULT -u VAULT_DEV -u VAULT_PROD -u RUNNER_ITEM -u AGENTSFLEET_API_URL \
  -u RUNNER_STREAM_CA_CERTIFICATE -u RUNNER_STREAM_SERVER_NAME -u RUNNER_STREAM_WIREGUARD_CONFIG

# Split by cost: check-playbooks-refs is the cheap half a Makefile, make-fragment
# or workflow edit can break, and .githooks/pre-commit runs only that half for
# those edits; the full check-playbooks runs when playbooks/ or deploy/ changes.
check-playbooks: check-playbooks-refs check-vault-gate-parity  ## Validate playbooks/ — vault-gate parity + shellcheck + regression tests + reference integrity
	@echo "→ [playbooks] shellcheck on playbooks/**/*.sh..."
	@$(call _need,$(SHELLCHECK),mise install shellcheck)
	@find playbooks -name '*.sh' -print0 | xargs -0 $(SHELLCHECK) --severity=error -x
	@echo "→ [playbooks] focused shell regression tests (bounded parallel)..."
	@PLAYBOOK_TEST_SCRUB="$(PLAYBOOK_TEST_SCRUB)" bash scripts/run-playbook-tests.sh

check-playbooks-refs:  ## playbooks/ reference integrity only (cheap; what a Makefile edit can break)
	@echo "→ [playbooks] reference integrity — every playbooks/ path resolves..."
	@# docs/v2/ is excluded: specs cite moved paths on purpose.
	@FAIL=0; \
	REFS=$$(git grep -h -E 'playbooks/[A-Za-z0-9_./-]+' -- . ':(exclude)docs/v2/**' | \
	awk '{ text = $$0; while (match(text, /playbooks\/[A-Za-z0-9_.\/-]+/)) { ref = substr(text, RSTART, RLENGTH); sub(/[.,):]*$$/, "", ref); print ref; text = substr(text, RSTART + RLENGTH); } }' | sort -u); \
	if [ -z "$$REFS" ]; then echo "✗ [playbooks] reference scan matched nothing"; exit 1; fi; \
	for ref in $$REFS; do \
	  [ -e "$$ref" ] || { echo "✗ broken playbooks/ reference: $$ref"; FAIL=1; }; \
	done; \
	if [ $$FAIL -eq 1 ]; then echo "✗ [playbooks] reference integrity failed"; exit 1; fi; \
	echo "✓ [playbooks] all references resolve"
