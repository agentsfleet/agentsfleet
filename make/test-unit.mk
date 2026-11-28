.PHONY: test-unit-rustd test-unit-rustd-runner test-unit-rustd-daemon test-unit-rustd-daemon-libs build-test-unit-rustd test-coverage-cli test-coverage-website test-coverage-app test-coverage-design-system test-coverage-all

# Three shards, which CI runs at once; test-unit-rustd runs all three in order.
# A shard is a list of folder globs under rustd/, never of crate names, so a
# crate joins the shard of the folder it sits in with no edit here, and a move
# changes its shard rather than dropping it. af_e2e's tests/layers.rs proves
# every member lands in exactly one. `_rust_lane` fails a shard that selects
# nothing.
RUSTD_UNIT_RUNNER_DIRS := crates/harness/* crates/runner/* crates/guest/* guffbolt guffbolt-ai
RUSTD_UNIT_DAEMON_DIRS := crates/daemon/main crates/e2e/*
RUSTD_UNIT_DAEMON_LIBS_DIRS := crates/foundation/* crates/protocol/* crates/daemon/afd_*
_RUSTD_UNIT_RUNNER = $(call _rustd_dirs,$(RUSTD_UNIT_RUNNER_DIRS))
_RUSTD_UNIT_DAEMON = $(call _rustd_dirs,$(RUSTD_UNIT_DAEMON_DIRS))
_RUSTD_UNIT_DAEMON_LIBS = $(call _rustd_dirs,$(RUSTD_UNIT_DAEMON_LIBS_DIRS))
# --all-features: the `test-util` mocks reach failure paths a real datastore
# will not produce on demand.
# --no-fail-fast: one run names every failing test binary, not only the first.
_RUSTD_UNIT_TEST = cargo test --locked --all-features --no-fail-fast

test-unit-rustd: test-unit-rustd-runner test-unit-rustd-daemon test-unit-rustd-daemon-libs  ## Run the Rust workspace unit tests (cargo), shard by shard

test-unit-rustd-runner:  ## Rust unit shard: the harness/, runner/ and guest/ layers, guffbolt and guffbolt-ai
	@$(_RUSTD_NEED_CARGO)
	@$(call _rust_lane,rustd-unit-runner.log,[rustd] unit: runner,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_RUNNER)))

test-unit-rustd-daemon:  ## Rust unit shard: agentsfleetd, the daemon binary, and the e2e/ layer
	@$(_RUSTD_NEED_CARGO)
	@$(call _rust_lane,rustd-unit-daemon.log,[rustd] unit: daemon,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON)))

test-unit-rustd-daemon-libs:  ## Rust unit shard: the foundation/ and protocol/ layers, and the daemon/ libraries
	@$(_RUSTD_NEED_CARGO)
	@$(call _rust_lane,rustd-unit-daemon-libs.log,[rustd] unit: daemon libraries,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON_LIBS)))

# Cache warm-up for warm-cache.yml: the shards' selections, compiled once with --no-run.
build-test-unit-rustd:  ## Compile the Rust unit shards' test binaries without running them (main-branch cache warm-up)
	@$(_RUSTD_NEED_CARGO)
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_RUNNER))
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON))
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON_LIBS))

# Each is the exact command its CI job (.github/workflows/test.yml) and pre-push run.
test-coverage-cli:  ## agentsfleet CLI unit tests with the 100% coverage floor (scripts/enforce-coverage.mjs)
	@echo "→ [agentsfleet] Enforcing the 100% coverage floor (scripts/enforce-coverage.mjs)..."
	@cd cli && bun run test

test-coverage-website:  ## Website unit tests with coverage (vitest --coverage)
	@echo "→ [website] Running Vitest with --coverage..."
	@cd ui/packages/website && bun run test:coverage

test-coverage-app:  ## App unit tests with coverage (vitest --coverage)
	@echo "→ [app] Running Vitest with --coverage..."
	@cd ui/packages/app && bun run test:coverage

test-coverage-design-system:  ## Design-system unit tests with coverage (vitest --coverage)
	@echo "→ [design-system] Running Vitest with --coverage..."
	@cd ui/packages/design-system && bun run test:coverage

# Called in sequence rather than listed as prerequisites, so `make -j` cannot
# run four coverage suites at once; the first red stops the rest.
test-coverage-all:  ## Run coverage gates across app, website, agentsfleet, and design-system
	@$(MAKE) --no-print-directory test-coverage-app
	@$(MAKE) --no-print-directory test-coverage-website
	@$(MAKE) --no-print-directory test-coverage-cli
	@$(MAKE) --no-print-directory test-coverage-design-system
	@echo "✓ All package coverage gates passed"
