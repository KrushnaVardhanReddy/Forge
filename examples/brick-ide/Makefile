.DEFAULT_GOAL := help
.PHONY: help test clippy check build run graph

help: ## Show available targets
	@echo "BrickIDE Makefile targets:"
	@awk 'BEGIN {FS = ":.*?## "} /^[a-zA-Z0-9_-]+:.*?## / {printf "  %-10s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

test: ## Run all workspace tests
	cargo test --workspace

clippy: ## Run clippy across all workspace targets with warnings denied
	cargo clippy --workspace --all-targets -- -D warnings

check: test clippy ## Run test and clippy

build: ## Build the brick-ide desktop app
	cargo build -p brick-ide

run: ## Launch the brick-ide Tauri desktop app
	cargo run -p brick-ide

graph: ## Update the graphify-rs knowledge graph
	graphify-rs build
