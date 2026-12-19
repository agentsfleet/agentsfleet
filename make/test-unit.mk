.PHONY: test-unit-rust test-unit-rust-runner test-unit-rust-daemon test-unit-rust-daemon-libs build-test-unit-rust test-unit-cli test-unit-website test-unit-app test-unit-design-system test-unit-ts

# Three shards, which CI runs at once; test-unit-rust runs all three in order.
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
# `--profile unit` runs every test not named `integration_*`, so this lane needs
# no datastore (rustd/.config/nextest.toml); the profile also never stops at the
# first failing test, so one run names every failure.
_RUSTD_UNIT_TEST = cargo nextest run --profile unit --locked --all-features
# Nextest runs no doctests, so each shard hands its packages to rustdoc too.
_RUSTD_UNIT_DOCTEST = cargo test --doc --locked --all-features --no-fail-fast

test-unit-rust: test-unit-rust-runner test-unit-rust-daemon test-unit-rust-daemon-libs  ## Run the Rust workspace unit tests (cargo), shard by shard

test-unit-rust-runner:  ## Rust unit shard: the harness/, runner/ and guest/ layers, guffbolt and guffbolt-ai
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@$(call _rust_lane,rustd-unit-runner.log,[rustd] unit: runner,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_RUNNER)))
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] doctests: runner" -- $(_RUSTD_UNIT_DOCTEST) $(call _rustd_packages,$(_RUSTD_UNIT_RUNNER))

test-unit-rust-daemon:  ## Rust unit shard: agentsfleetd, the daemon binary, and the e2e/ layer
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@$(call _rust_lane,rustd-unit-daemon.log,[rustd] unit: daemon,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON)))
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] doctests: daemon" -- $(_RUSTD_UNIT_DOCTEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON))

test-unit-rust-daemon-libs:  ## Rust unit shard: the foundation/ and protocol/ layers, and the daemon/ libraries
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@$(call _rust_lane,rustd-unit-daemon-libs.log,[rustd] unit: daemon libraries,$(_RUSTD_UNIT_TEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON_LIBS)))
	@cd $(RUSTD_DIR) && $(WITH_PROGRESS) "[rustd] doctests: daemon libraries" -- $(_RUSTD_UNIT_DOCTEST) $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON_LIBS))

# Cache warm-up for warm-cache.yml: the shards' selections, compiled once with --no-run.
build-test-unit-rust:  ## Compile the Rust unit shards' test binaries without running them (main-branch cache warm-up)
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_RUNNER))
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON))
	@cd $(RUSTD_DIR) && $(_RUSTD_UNIT_TEST) --no-run $(call _rustd_packages,$(_RUSTD_UNIT_DAEMON_LIBS))

# Each is the exact command its CI job (.github/workflows/test.yml) and pre-push run.
test-unit-cli:  ## agentsfleet CLI unit tests (100% coverage floor) + deterministic CLI binary specs
	@echo "→ [agentsfleet] Enforcing the 100% coverage floor (scripts/enforce-coverage.mjs)..."
	@cd cli && bun run test
	@echo "→ [agentsfleet] Running deterministic CLI binary acceptance specs..."
	@cd cli && bun run test:acceptance:deterministic:run

test-unit-website:  ## Website unit tests with coverage (vitest --coverage)
	@echo "→ [website] Running Vitest with --coverage..."
	@cd ui/packages/website && bun run test:coverage

test-unit-app:  ## App unit tests with coverage (vitest --coverage)
	@echo "→ [app] Running Vitest with --coverage..."
	@cd ui/packages/app && bun run test:coverage

test-unit-design-system:  ## Design-system unit tests with coverage (vitest --coverage)
	@echo "→ [design-system] Running Vitest with --coverage..."
	@cd ui/packages/design-system && bun run test:coverage

# Called in sequence rather than listed as prerequisites, so `make -j` cannot
# run four coverage suites at once; the first red stops the rest.
test-unit-ts:  ## Run coverage gates across app, website, agentsfleet, and design-system
	@$(MAKE) --no-print-directory test-unit-app
	@$(MAKE) --no-print-directory test-unit-website
	@$(MAKE) --no-print-directory test-unit-cli
	@$(MAKE) --no-print-directory test-unit-design-system
	@echo "✓ All package coverage gates passed"
