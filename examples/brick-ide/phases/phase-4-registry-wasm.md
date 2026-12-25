# Phase 4 — Community Registry & WASM Sandboxing
**Goal:** Enable decentralized Brick and Distro sharing alongside production-grade WebAssembly sandboxing.

## Key Deliverables
- **Git-Backed JSON Brick & Distro Registry**:
  - Lightweight, Git-backed JSON registry indexing community Bricks and curated
    `pack.toml` Distros (e.g., `@rust-distro/pack`, `@ai-swarm/pack`).
  - Version resolution, discovery, and installation via `brick install` / `brick remove`,
    honoring the `sdk = "^0.1"` compatibility contract introduced in spec 007.
- **WebAssembly (`wasmtime`) Runtime Migration**:
  - Replace the `wasmi` interpreter with `wasmtime` execution for Tier 2 bricks,
    keeping fuel metering, memory limits, and the same capability-gated
    `brick-sdk` host-import surface (evaluate the component model to eventually
    replace the JSON-envelope guest ABI with typed imports).
  - Capability enforcement stays at the host-function boundary so untrusted bricks
    cannot touch undeclared resources.
- **Cross-Platform Distribution**:
  - Compiled `.wasm` bricks run identically across Linux, macOS, and Windows without
    platform-specific native builds.
