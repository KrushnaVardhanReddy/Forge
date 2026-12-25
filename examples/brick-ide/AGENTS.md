# BrickIDE Agent & Contributor Guidelines

This repository follows a **strict Spec-TDD** workflow. Every feature, Brick, or core change must go through the following cycle:

## 1. Spec-TDD-LocalAIReview Workflow

Every feature, Brick, or bug fix follows this loop before committing:

1. **Spec (`specs/NNN-<slug>/`)**:
   - Author `spec.md` (behavior, `brick-sdk` trait contracts, Event Bus messages, `brick.toml` permissions, and edge cases) and `task.md` before writing implementation code.
2. **TDD (Red → Green → Real E2E)**:
   - Write failing tests (`cargo test`) that directly verify the specification.
   - Write the minimal code needed to make the tests pass, keeping core responsibilities strictly limited to: **Text Buffer Engine**, **UI Slot Manager**, and **Event & Command Bus**.
   - Run a real CLI/UI E2E check on actual fixtures.
3. **Local AI Review**:
   - Run a read-only reviewer subagent on `git diff` + new files; fix all valid critical/high-impact findings.
4. **Verify & Ship**:
   - Ensure `cargo clippy` and `cargo test` pass with zero warnings, update `task.md`, commit, and push.

---

## 2. Architecture Rules

- **Microkernel Purity**: Core (`brick-core`) must never hardcode feature-specific logic (e.g., File Explorer, Git, Terminal, AI Agents). All features must be implemented as Bricks using `brick-sdk`.
- **Zero-Build UI**: Standard Bricks use **HTMX + Alpine.js** HTML fragments served from Rust/WASM. Do not introduce Node.js/Webpack/Vite build pipelines into the core.
- **Decoupled Communication**: Bricks communicate exclusively through the **Event & Command Bus**—never by importing or calling each other directly.
- **Explicit Permissions**: Every Brick must declare its required capabilities in `brick.toml`.

---

## 3. Project Structure

- `README.md` — Vision, philosophy, tech stack, and onboarding flow
- `ROADMAP.md` — 2-week MVP plan and long-term phases
- `docs/EXTENDING.md` — 3-tier extension model (UI-only, WASM, Sidecar)
- `specs/NNN-<slug>/` — Feature and SDK specifications (`spec.md` + `task.md`)
- `AGENTS.md` — Spec-TDD workflow and architecture rules
