.DEFAULT_GOAL := help

.PHONY: help build test test-integrations test-real fmt lint check install clean differential bench

help: ## Show available targets
	@grep -E '^[a-zA-Z0-9_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  %-10s %s\n", $$1, $$2}'

build: ## Build the command and library
	cargo build --all-targets --locked

test: ## Run the offline tests (needs the Linux and Windows targets installed)
	cargo test --locked

test-integrations: ## Test the GitHub action and VS Code extension with Node.js
	cargo build --locked --bin cargo-offhost --target-dir target
	PATH="$(CURDIR)/target/debug:$$PATH" node --test tests/integrations/offhost.test.cjs

test-real: ## Check published crates that need C code (downloads them)
	cargo test --locked --test cli -- --ignored

fmt: ## Format the source
	cargo fmt --all

lint: ## Check formatting and run clippy with warnings denied
	cargo fmt --all -- --check
	cargo clippy --all-targets --locked -- -D warnings

check: lint test ## Run every local check
	python3 -B tests/portability/test_compare.py

differential: ## Collect native and cross results for this host
	cargo build --locked
	python3 -B tests/portability/compare.py

bench: ## Time cold and warm checks with one and two workers
	cargo build --locked
	cargo fetch --locked --manifest-path tests/portability/Cargo.toml
	python3 -B tests/portability/bench.py

install: ## Install the command into ~/.cargo/bin
	cargo install --path . --locked

clean: ## Remove build output
	cargo clean
