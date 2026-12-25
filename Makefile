.PHONY: build test clippy check demo-create demo-serve demo-dev clean cleanup

CARGO_JOBS ?= -j 4
DEMO_DIR ?= /tmp/forge-demo

build:
	cargo build $(CARGO_JOBS)

test:
	cargo test $(CARGO_JOBS)

clippy:
	cargo clippy $(CARGO_JOBS) -- -D warnings

check: test clippy

demo-create: build
	@if [ ! -d "$(DEMO_DIR)" ]; then ./target/debug/forge create "$(DEMO_DIR)"; fi

demo-serve: demo-create
	cd "$(DEMO_DIR)" && $(CURDIR)/target/debug/forge serve

demo-dev: demo-create
	cd "$(DEMO_DIR)" && WEBKIT_DISABLE_DMABUF_RENDERER=1 $(CURDIR)/target/debug/forge dev

clean:
	cargo clean
	cargo clean --manifest-path examples/todo-app/Cargo.toml
	rm -rf "$(DEMO_DIR)"

cleanup: clean
