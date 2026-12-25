# Forge Agent & Contributor Guidelines

This repository follows a **strict Spec-TDD-LocalAIReview** workflow. Every feature, crate, or core change must go through the following cycle:

## 1. Spec-TDD-LocalAIReview Workflow

Every feature, crate, or bug fix follows this loop before committing:

1. **Spec (`specs/NNN-<slug>/`)**:
   - Author `spec.md` (behavior, trait contracts, HTTP/IPC/MCP interfaces, `forge.config.toml` permissions, and edge cases) and `task.md` before writing implementation code.
2. **TDD (Red → Green → Real E2E)**:
   - Write failing tests (`cargo test`) that directly verify the specification.
   - Write the minimal code needed to make the tests pass.
   - Run a real CLI/Web/Desktop E2E check on actual fixtures.
3. **Local AI Review**:
   - Run a read-only reviewer subagent on `git diff` + new files; fix all valid critical/high-impact findings.
4. **Verify & Ship**:
   - Ensure `cargo clippy` and `cargo test` pass with zero warnings, update `task.md`, commit, and push.

---

## 2. Architecture Rules

- **HTML-First, Zero Mandatory JS Build**: Standard Forge apps use **HTML + CSS + HTMX** served from the backend. Do not require Node.js, Webpack, or Vite for basic applications.
- **Desktop + Web First (Mobile-Ready)**: Prefer in-process routing / custom WebView protocols on Desktop (and future Mobile) and standard HTTP on Web, avoiding hardcoded `localhost` port assumptions.
- **Capability-Based Native Bridge**: All native OS APIs (dialogs, filesystem, notifications, windowing) must go through `Forge Bridge` with explicit permissions and graceful Web fallbacks.
- **Local-First Data**: Default to **libSQL / Turso** for local-first storage with optional embedded replicas and remote sync.
- **MCP-Native**: Expose runtime lifecycle, UI/WebView inspection, logs, and database inspection through `Forge MCP`, complementing—not duplicating—an agent's built-in filesystem/shell tools.
- **Cargo Parallelism**: Always pass `-j 4` (or `-j 6` max) to `cargo` commands (`cargo build -j 4`, `cargo test -j 4`, `cargo clippy -j 4`) to avoid saturating the machine.

---

## 3. Project Structure

- `README.md` — Vision, philosophy, architecture, and roadmap
- `ROADMAP.md` — Release milestones (`Internal MVP`, `v0.1.0`, `v0.2.0`+)
- `docs/CONTRACT.md` — Canonical crate, transport, template, config, Bridge, and MCP contracts (read before implementing any phase)
- `phases/` — Phased implementation plans (`phase-1-core.md` through `phase-7-studio.md`)
- `specs/NNN-<slug>/` — Feature and crate specifications (`spec.md` + `task.md`)
- `AGENTS.md` — Spec-TDD-LocalAIReview workflow and architecture rules
