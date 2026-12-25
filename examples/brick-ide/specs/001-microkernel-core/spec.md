# Spec 001: Microkernel Core (`brick-core`) & Extension SDK (`brick-sdk`)

- **Status:** Draft
- **Phase:** Phase 1 — Microkernel & SDK Proof-of-Concept
- **Related Docs:** [`AGENTS.md`](../../AGENTS.md), [`ROADMAP.md`](../../ROADMAP.md), [`docs/EXTENDING.md`](../../docs/EXTENDING.md)

---

## 1. Purpose & Architectural Boundaries

`brick-core` is the minimal microkernel of BrickIDE ("Notepad + Extensions"). Its responsibilities are strictly limited to three subsystems:
1. **Text Buffer Engine** (`brick_core::buffer`)
2. **UI Slot Manager** (`brick_core::slots`)
3. **Event & Command Bus** (`brick_core::bus`)

### Non-Negotiable Constraints
- **Microkernel Purity**: `brick-core` MUST NEVER hardcode feature-specific logic (no File Explorer, Git, Terminal, LSP, or AI Agent logic inside core). All features are implemented as external Bricks via `brick-sdk`.
- **Zero-Build UI**: Standard Bricks render HTML fragments using **HTMX + Alpine.js** served from Rust/WASM. Core MUST NOT introduce a Node.js, Webpack, or Vite build pipeline. Heavy widgets (e.g., editor canvas, `xterm.js`) may mount as self-contained Web Components / ES modules inside a slot.
- **Decoupled Communication**: Bricks MUST NOT import or invoke one another directly. All cross-Brick interaction occurs exclusively via the Event & Command Bus.
- **Explicit Permissions**: Every Brick declares required capabilities in `brick.toml`. `brick-core` enforces declared capabilities at the `BrickContext`, Bus, and Slot boundaries.

---

## 2. Core Component 1: Text Buffer Engine (`brick_core::buffer`)

Manages open text documents, UTF-8 text edits, selection/cursor state, dirty tracking, and undo/redo history.

### Responsibilities & Behavior
- **Buffer Management**:
  - Identify each open buffer by a unique `BufferId` (`u64` or UUID wrapper) and optional canonical `PathBuf`.
  - Support creating untitled buffers, opening buffers from text/path, updating text, saving (marking clean and updating path if needed), and closing buffers.
- **Editing Operations**:
  - Perform UTF-8 safe insertions, deletions, and range replacements using byte offsets or `(line, column)` positions (validated at UTF-8 char boundaries).
  - Track cursor position(s) / selection range and document version counter (`u64`, monotonically incremented on every mutation).
  - Maintain per-buffer **Undo / Redo** stacks. Performing a new edit after an undo clears the redo stack.
  - Normalize or preserve line endings (`\n` / `\r\n`) cleanly during line-index calculations.
- **Dirty State**:
  - Track `is_dirty: bool` relative to the last saved revision (undoing back to the saved revision clears `is_dirty`).
- **Event Bus Integration**:
  - Emit core lifecycle events whenever buffer state changes:
    - `buffer:opened` — `{ buffer_id, path }`
    - `buffer:changed` — `{ buffer_id, version, is_dirty }`
    - `buffer:saved` — `{ buffer_id, path, version }`
    - `buffer:closed` — `{ buffer_id }`

---

## 3. Core Component 2: UI Slot Manager (`brick_core::slots`)

Manages named layout containers where Bricks mount and swap HTMX + Alpine.js HTML fragments.

### Standard Slots (`UiSlot`)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UiSlot {
    LeftSidebar,
    RightSidebar,
    BottomPanel,
    StatusBar,
    MainEditor,
    CommandPalette,
    Modal,
}
```

### Responsibilities & Behavior
- **Slot Mounting**:
  - Bricks register UI contributions targeting a `UiSlot` (typically declared in `brick.toml` under `[ui]`).
  - Multiple Bricks may mount into the same slot (e.g., multiple tabs in `LeftSidebar` or widgets in `StatusBar`), ordered by optional `priority: i32` and deterministic `brick_id` tie-breaking.
  - Each slot tracks an optional `active_brick_id` (for tabbed/exclusive slots like `LeftSidebar` or `BottomPanel`).
- **HTML Fragment Rendering**:
  - Bricks produce `HtmlFragment` values (raw HTML string containing HTMX attributes such as `hx-post`, `hx-get`, `hx-target`, `hx-swap` and Alpine.js attributes such as `x-data`, `x-on:*`).
  - Core sanitizes or isolates slot containers (`id="slot-<slot_name>"` / `id="brick-<sanitized_id>"`) so HTMX swaps update only the targeted Brick or slot without full-page reloads.
- **Dynamic Refresh & Unmount**:
  - A Brick (or core on hot-reload / activation) can request a slot refresh (`ui:slot_refresh`), prompting the Slot Manager to re-render the Brick's HTML fragment and push an update notification to the Tauri webview.
  - Unloading/removing a Brick automatically unmounts all of its slot entries and updates `active_brick_id` if necessary.

---

## 4. Core Component 3: Event & Command Bus (`brick_core::bus`)

Provides decoupled asynchronous/synchronous pub/sub events and command dispatch between `brick-core` and loaded Bricks.

### Event Model (`BrickEvent`)
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrickEvent {
    pub topic: String,
    pub source: String, // "core" or brick id e.g. "@official/file-explorer"
    pub payload: serde_json::Value,
    pub sequence: u64,
}
```

### Standard Core Topics
- `buffer:opened`, `buffer:changed`, `buffer:saved`, `buffer:closed`
- `workspace:opened`, `workspace:file_created`, `workspace:file_modified`, `workspace:file_deleted`
- `ui:slot_refresh`, `ui:slot_activated`
- `brick:loaded`, `brick:unloaded`, `brick:error`

### Command Dispatch
- Bricks may register named commands (e.g., `"file_explorer.refresh"`, `"word_counter.recount"`).
- Any authorized caller (UI HTMX action, Command Palette, or another Brick via `BrickContext`) may dispatch a command with a `serde_json::Value` payload.
- Command dispatch routes to the owning Brick's `on_command` handler; core never hardcodes Brick command implementations.
- **Subscription & Lifecycle**:
  - Subscriptions match exact topics or prefix wildcards (e.g., `"buffer:*"`, `"workspace:*"`, or `"*"`).
  - Unloading a Brick automatically removes all of its subscriptions and registered commands.
- **Cycle / Re-entrancy Protection**:
  - Event dispatch uses bounded queue depth or maximum hop count (e.g., max depth 32) to prevent infinite recursive event loops between Bricks.

---

## 5. `brick-sdk` Traits & Interfaces

`brick-sdk` is the sole public Rust crate defining the contract between `brick-core` and Bricks (native in-process Rust Bricks during MVP, compiled WASM Bricks, and JSON-RPC sidecar adapters).

### Core Extension Trait
```rust
pub trait BrickExtension: Send + Sync {
    /// Unique Brick identifier matching `brick.toml` (e.g. "@official/word-counter").
    fn id(&self) -> &'static str;

    /// Called once when the Brick is loaded and capabilities are granted.
    fn on_load(&self, ctx: &BrickContext) -> Result<(), BrickError>;

    /// Called before the Brick is unloaded; clean up any external resources.
    fn on_unload(&self, _ctx: &BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    /// Called when an event matching one of this Brick's subscriptions is published.
    fn on_event(&self, _ctx: &BrickContext, _event: &BrickEvent) -> Result<(), BrickError> {
        Ok(())
    }

    /// Convenience hook invoked when any buffer is saved.
    fn on_file_saved(&self, _path: &str, _content: &str) {}

    /// Called when a command registered by this Brick is invoked.
    fn on_command(
        &self,
        _ctx: &BrickContext,
        _command: &str,
        _payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        Ok(serde_json::Value::Null)
    }

    /// Returns an HTMX + Alpine.js HTML fragment for the requested UI slot.
    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        Ok(None)
    }
}
```

### `BrickContext` API
`BrickContext` is a capability-scoped handle passed to a Brick by `brick-core`:
- `brick_id(&self) -> &str`
- `has_capability(&self, cap: Capability) -> bool`
- `subscribe(&self, topic_pattern: &str) -> Result<SubscriptionId, BrickError>` *(requires `events:subscribe`)*
- `emit_event(&self, topic: &str, payload: serde_json::Value) -> Result<(), BrickError>` *(requires `events:publish`)*
- `register_command(&self, command: &str) -> Result<(), BrickError>` *(requires `commands:register`)*
- `dispatch_command(&self, command: &str, payload: serde_json::Value) -> Result<serde_json::Value, BrickError>` *(requires `commands:execute`)*
- `read_active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError>` *(requires `buffer:read`)*
- `read_buffer(&self, id: BufferId) -> Result<BufferSnapshot, BrickError>` *(requires `buffer:read`)*
- `apply_buffer_edit(&self, id: BufferId, edit: TextEdit) -> Result<u64, BrickError>` *(requires `buffer:write`)*
- `request_slot_refresh(&self, slot: UiSlot) -> Result<(), BrickError>` *(requires `ui:slot`)*

### `BrickError`
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrickError {
    PermissionDenied { brick_id: String, capability: Capability },
    NotFound(String),
    AlreadyExists(String),
    InvalidInput(String),
    InvalidUtf8Boundary { offset: usize },
    EventLoopLimitExceeded { max_depth: usize },
    ManifestInvalid(String),
    Internal(String),
}
```

---

## 6. `brick.toml` Manifest & Capability Permissions

Every Brick directory (`~/.brick/plugins/<name>/`) includes a `brick.toml` manifest validated by `brick-core` before loading.

### Schema
```toml
[brick]
id = "@community/my-brick"
version = "0.1.0"
tier = "wasm" # "ui" | "wasm" | "sidecar"

[ui]
slot = "LeftSidebar" # Optional; omitted for headless Bricks
title = "My Brick"   # Optional display title
priority = 100       # Optional sort order

[permissions]
capabilities = ["fs:read", "events:subscribe", "ui:slot"]
```

### Capability Set (`Capability`)
| Capability string | Meaning |
|---|---|
| `fs:read` | Read workspace files |
| `fs:write` | Create, modify, or delete workspace files |
| `buffer:read` | Read open text buffer contents and metadata |
| `buffer:write` | Apply edits to open text buffers |
| `events:subscribe` | Subscribe to Event Bus topics |
| `events:publish` | Emit events onto the Event Bus |
| `commands:register` | Register executable commands on the bus |
| `commands:execute` | Dispatch commands owned by core or other Bricks |
| `ui:slot` | Mount and refresh HTML fragments in UI slots |
| `net:fetch` | Outbound network requests (for WASM/sidecar hosts) |
| `terminal:exec` | Spawn interactive PTY sessions |
| `sidecar:spawn` | Spawn external JSON-RPC sidecar processes |

### Permission Enforcement Rules
1. Any `BrickContext` call lacking its required `Capability` MUST return `Err(BrickError::PermissionDenied { .. })` immediately without mutating core state.
2. Tier 1 (`"ui"`) Bricks cannot request `sidecar:spawn` or `terminal:exec`; manifest validation rejects invalid tier/capability combinations.
3. Unknown capability strings fail manifest parsing (`BrickError::ManifestInvalid`) rather than being silently ignored.

---

## 7. Edge Cases & Failure Modes

- **Text Buffer UTF-8 & Bounds**: Insert/delete/replace at non-UTF-8 byte boundaries or out-of-range offsets MUST return `BrickError::InvalidUtf8Boundary` or `BrickError::InvalidInput` without panicking.
- **Empty Undo/Redo**: Calling `undo()` or `redo()` on an empty stack returns `Ok(false)` / no-op cleanly.
- **Duplicate Registrations**: Loading two Bricks with the same `id` or registering an already-claimed command name returns `BrickError::AlreadyExists`.
- **Brick Handler Errors / Panics**: If a Brick returns `Err(...)` during `on_event` or `render_slot`, core logs/emits `brick:error` and continues operating normally for all other Bricks and the editor buffer.
- **Reentrant Event Storms**: Dispatching events beyond `MAX_EVENT_DEPTH` aborts the chain with `BrickError::EventLoopLimitExceeded` instead of overflowing the stack.
- **Clean Unload**: Unloading a Brick removes its slot registrations, Event Bus subscriptions, and registered commands atomically so no dangling references remain.

---

## 8. Acceptance Criteria & Verification

1. **Unit & Integration Tests (`cargo test`)**:
   - Text Buffer Engine: insert, delete, replace, multi-byte UTF-8 safety, line/col mapping, undo/redo, dirty flag tracking, and buffer lifecycle events.
   - Event & Command Bus: pub/sub delivery, wildcard topic matching, command registration/dispatch, cycle depth guard, and cleanup on unload.
   - UI Slot Manager: multi-Brick mounting, priority ordering, active tab switching, HTML fragment retrieval, and unmount cleanup.
   - `brick.toml` & Permissions: valid/invalid manifest parsing, capability enforcement returning `PermissionDenied` on unauthorized `BrickContext` calls.
2. **Real E2E Check**:
   - Launch the minimal Tauri shell with a working text buffer, active `EventBus`, and at least one Brick rendered into `LeftSidebar` via HTMX + Alpine.js.
3. **Code Quality**:
   - `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass with zero warnings.
