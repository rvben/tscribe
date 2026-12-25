# The minimum supported Rust version, as a rustup toolchain name.
MSRV = $(shell sed -n 's/^rust-version = "\([0-9]*\.[0-9]*\)"$$/\1.0/p' Cargo.toml)

.PHONY: init build test lint fmt fmt-check clippy nextest deny licenses ci clean release-patch release-minor release-major

init:
	@which cargo > /dev/null || (echo "cargo not found, install from https://rustup.rs" && exit 1)
	@which cargo-nextest > /dev/null 2>&1 || cargo install cargo-nextest --locked
	@which cargo-deny > /dev/null 2>&1 || cargo install cargo-deny --locked

build:
	cargo build --release

test: nextest

nextest:
	cargo nextest run --no-fail-fast

lint: fmt-check clippy

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all --check

clippy:
	cargo clippy --all-targets --all-features -- -D warnings

deny:
	cargo deny check

licenses:
	@which cargo-about > /dev/null 2>&1 || cargo install cargo-about --locked
	cargo about generate about.hbs -o THIRD_PARTY_LICENSES.md

ci: fmt-check clippy nextest deny

clean:
	cargo clean

release-patch:
	vership bump patch

release-minor:
	vership bump minor

release-major:
	vership bump major

.PHONY: prepare-dependency-ci
prepare-dependency-ci:
	cargo install --locked --version 0.9.152 cargo-nextest

# Check that the crate builds on the declared minimum supported Rust version.
.PHONY: msrv
msrv:
	cargo +$(MSRV) check --locked --all-targets
