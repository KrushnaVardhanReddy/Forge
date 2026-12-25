# Forge Roadmap

Forge is built incrementally toward **`v0.1.0`** (which includes Phases 1–7), with an **internal MVP** ready after Phase 2.

---

## Internal MVP (Phases 1 & 2)
**Goal:** A working HTML-first Desktop & Web app framework with zero mandatory JS build.

- **Phase 1: Forge Core** — `forge create/dev/serve`, `tao` + `wry` OS WebView, `forge://app/...` custom protocol, `forge.config.toml`.
- **Phase 2: Forge Web & Backend** — `axum` router, `minijinja` + HTMX fragment rendering, `libSQL / Turso`, hot reload.

---

## `v0.1.0` — First Public Release (Phases 1–7)
**Goal:** Complete AI-native Desktop & Web framework with native bridge, MCP inspection, packaging, multi-language backends, and Forge Studio.

- **Phase 1–2:** Core Runtime, WebView, `axum` + `minijinja` + HTMX, `libSQL / Turso`, hot reload
- **Phase 3: Forge Bridge** — Capability-gated native OS APIs (dialogs, notifications, clipboard, windowing) with Web fallbacks
- **Phase 4: Forge MCP** — `forge.runtime.*`, dev-mode UI inspection bridge, `forge.debug.*`, `forge.database.*`
- **Phase 5: Testing & Packaging** — `forge test`, `forge doctor`, `forge package` (Windows, macOS, Linux, Web)
- **Phase 6: Multi-Language Backends** — Managed Go and Python backend adapters
- **Phase 7: Forge Studio** — Dedicated GUI development environment built on Forge itself

---

## Post-`v0.1.0` (`v0.2.0` → `v1.0.0`)
- **Mobile Targets (`v0.2.0`):** iOS and Android WebView support (Rust-only core + `libSQL / Turso` sync).
- **Ecosystem & Hardening (`v1.0.0`):** Plugin/template registry, security audit, API stability, and production benchmarks.
