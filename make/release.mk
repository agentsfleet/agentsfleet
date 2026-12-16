# The release build: the workflows and a developer compile with these same targets.
.PHONY: release-native-linux release-image

release-native-linux:  ## Build RELEASE_PACKAGE for linux/RELEASE_ARCH inside BUILDER_IMAGE and prove the binary static (CI)
	@RELEASE_BUILDER="$(BUILDER_IMAGE)" bash scripts/build-release.sh linux

release-image:  ## Build the daemon's runtime image from the release binary, prove it loads, save it (CI)
	@bash scripts/build-release.sh image
