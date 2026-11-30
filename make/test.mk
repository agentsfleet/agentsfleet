include make/test-unit.mk
include make/test-infra.mk
include make/test-integration.mk
include make/acceptance.mk
include make/dry.mk
include make/bench.mk

.PHONY: test-unit

test-unit: test-unit-rust test-unit-ts  ## Run all unit lanes (Rust workspace + multi-package coverage)
	@echo "✓ All unit lanes passed"
