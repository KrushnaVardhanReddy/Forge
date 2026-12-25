# Spec 005 — Core Command Palette and Keybindings

## Motivation

The README positions the Command Palette as core chrome, but nothing renders it, and
the shell has no keybindings. Bricks already register commands on the bus, so a palette
over registered commands makes every brick feature discoverable with zero extra wiring.

## Behavior

### 1. Core command introspection (`brick-core`)

- `EventCommandBus::registered_commands() -> Vec<CommandInfo>` where `CommandInfo` is
  `{ "command": <name>, "owner": <brick id or "core"> }`, sorted by command name.
- Core-owned commands (`core.open_file`, `core.save_file`, `core.list_buffers`,
  `core.close_buffer`, `core.revert_buffer`) report owner `core`.

### 2. Shell palette routes (`src-tauri`)

- `GET /palette` → palette fragment bound to the `CommandPalette` slot host:
  - an Alpine-managed filter input;
  - a list of all registered commands as buttons `hx-post="/commands/<command>"` with
    `hx-target="#slot-command-palette-host"`, `hx-swap="innerHTML"`, so executing a
    palette entry dispatches the command and clears the palette (closing it);
  - commands whose names contain the filter string (case-insensitive) are shown;
    empty filter shows the full list capped at 50 rows with a "… more" hint.
- `POST /palette/close` → empty string (clears the palette host).
- Command dispatch failures render an error fragment inside the palette host naming the
  failed command and message; the palette stays open until closed or an entry executes.

### 3. Shell chrome (`src-tauri/ui/index.html`)

- Ctrl+P (Cmd+P on macOS) opens the palette by loading `/palette` into the palette host;
  Escape closes it via `/palette/close`; both handlers swallow the event default.
- Keybindings dispatch bus commands, not bespoke IPC:
  - Ctrl+S → `core.save_file` (falls back to the Save As modal exactly like the File
    menu Save entry from spec 003);
  - Ctrl+O → opens the `/files/open` modal (spec 003 route);
  - Ctrl+W → `core.close_buffer` on the active buffer (spec 004);
  - Ctrl+Z / Ctrl+Shift+Z keep calling the existing undo/redo IPC (they are pure
    editor operations, not bus commands).
- Typing in the editor textarea must not trigger palette navigation keys; the palette
  filter input consumes its own keystrokes.

### 4. Bricks

- No brick changes. Bricks that want palette exposure already get it by registering
  commands; a later convention may add short descriptions via
  `ctx.register_command` payload extensions (non-goal here).

## Edge cases

- Palette with zero bricks still lists core commands.
- Duplicate command registration keeps failing loudly (existing bus rule), and the
  palette list never shows duplicates.
- Opening the palette while a modal is open closes the modal first (single overlay rule).

## Non-goals

- User-configurable keybinding files, fuzzy scoring, and recent-command memory; these
  move to a Phase 3 settings/UX spec.
