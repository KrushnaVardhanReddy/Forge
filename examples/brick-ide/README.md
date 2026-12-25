# BrickIDE

A lightweight, ultra-modular desktop IDE built on a strict microkernel architecture (**"Notepad + Extensions"**) using **Rust**, **Tauri**, **HTMX**, and **Alpine.js**.

---

## Philosophy & Why BrickIDE Exists

**Keep the core tiny, and make everything else a swappable Brick.**

BrickIDE is built around a strict microkernel philosophy: your editor shouldn't ship with features you don't use, and core features shouldn't have special privileges over community extensions.

The core shell (`brick`) is intentionally minimal—almost like Notepad—handling only three things:
1. **Text Buffer Engine**: Fast text editing, state management, and undo/redo.
2. **UI Slot Manager**: Empty layout containers (sidebars, bottom panels, status bar, tabs) where **Bricks** render their interfaces.
3. **Event & Command Bus**: A decoupled pub/sub messaging layer so Bricks can react to each other without tight coupling.

Everything else—File Explorer, Terminal, Git client, LSP support, and AI Coding Agents—is an optional, replaceable **Brick** built against the public `brick-sdk` crate.

---

## Tech Stack

- **Core & Extensions**: **Rust** (`brick-core`, `brick-sdk`) + **Tauri**
- **UI & Dynamic Slots**: **HTMX** (backend-driven HTML fragments swapped into slots) + **Alpine.js** (lightweight client-side state like toggles, tabs, and modals) with **zero Node.js build step** required for standard Bricks.
- **Rich JS Islands**: Heavy interactive widgets (e.g., CodeMirror / Monaco for the editor, `xterm.js` for the terminal) mount as self-contained Web Components / ES modules inside their slots.

---

## Onboarding Flow

1. **Pure Core (`brick`)**: Downloads in seconds. Contains only the text buffer, slot manager, and built-in Command Palette / Package Manager.
2. **One-Command Starter Pack**: On first launch, run `brick install @official/essentials` (or click the welcome prompt) to install the standard library of Bricks (File Explorer, Terminal, Search, Starter AI Chat) into `~/.brick/plugins/`.
3. **Total Swap Freedom**: Official features use the exact same `brick-sdk` as community Bricks. Swap anything (`brick remove @official/file-explorer` → `brick install @community/vim-tree`) with zero leftover bloat.
4. **Community "Distros"**: Share curated `pack.toml` bundles (e.g., `brick install @rust-distro/pack` or `brick install @ai-swarm/pack`) to configure an entire workflow in one command.

---

## High-Level Architecture

```mermaid
flowchart TB
    subgraph Core["BrickIDE Microkernel (Rust + Tauri)"]
        Buffer["Text Buffer Engine"]
        Slots["UI Slot Manager (HTMX + Alpine.js)"]
        Bus["Event & Command Bus"]
    end

    subgraph Bricks["Bricks (Extensions via brick-sdk)"]
        FE["@official/file-explorer"]
        Term["@official/terminal"]
        AI["AI Coding Agent"]
        Custom["Community Bricks"]
    end

    FE <--> Bus
    Term <--> Bus
    AI <--> Bus
    Custom <--> Bus

    FE --> Slots
    Term --> Slots
    AI --> Slots
    Custom --> Slots
```

---

## How to Extend Easily (`brick-sdk`)

Building a Brick doesn't require learning a custom GPU graphics engine or wrestling with heavy frontend bundlers:

1. **Implement `BrickExtension` in Rust**:
   ```rust
   pub trait BrickExtension: Send + Sync {
       fn id(&self) -> &'static str;
       fn on_load(&self, ctx: &BrickContext);
       fn on_file_saved(&self, path: &str, content: &str);
       fn on_command(&self, command: &str, payload: serde_json::Value);
   }
   ```
2. **Render UI with HTML Fragments**: Return simple HTML (with HTMX attributes for actions and Alpine.js for local UI state) to render into any UI slot (`LeftSidebar`, `BottomPanel`, `StatusBar`, etc.).
3. **Communicate via the Event Bus**: When an AI Agent Brick creates a file, it emits `"workspace:file_created"`. The File Explorer and Git Bricks listen and refresh independently.
4. **Declare Permissions (`brick.toml`)**: Bricks explicitly declare required capabilities (`fs:read`, `net:fetch`, `terminal:exec`) for transparent security.

See [docs/EXTENDING.md](./docs/EXTENDING.md) for the full 3-tier extension model (UI-only, WASM, and Sidecar Bricks).

---

## Roadmap

See [ROADMAP.md](./ROADMAP.md) for the 2-week MVP vertical slice plan and long-term phases.
