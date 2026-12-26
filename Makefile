.DEFAULT_GOAL := help

.PHONY: help build test test-real fmt lint check install clean

help: ## Show available targets
	@grep -E '^[a-zA-Z0-9_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  %-10s %s\n", $$1, $$2}'

build: ## Build the command and library
	cargo build --all-targets --locked

test: ## Run the offline tests (needs the Linux and Windows targets installed)
	cargo test --locked

test-real: ## Check published crates that need C code (downloads them)
	cargo test --locked --test cli -- --ignored

fmt: ## Format the source
	cargo fmt --all

lint: ## Check formatting and run clippy with warnings denied
	cargo fmt --all -- --check
	cargo clippy --all-targets --locked -- -D warnings

check: lint test ## Run every local check

install: ## Install the command into ~/.cargo/bin
	cargo install --path . --locked

clean: ## Remove build output
	cargo clean
