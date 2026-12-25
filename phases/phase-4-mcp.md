# Phase 4: Forge MCP

**Goal:** Give AI agents structured, real-time access to the running application—runtime lifecycle, WebView UI inspection, logs, and `libSQL / Turso` database inspection.

## Deliverables

1. **MCP Server (`forge-mcp`)**
   - Read/write tool separation and permission controls.
2. **Runtime & Debug Tools**
   - `forge.runtime.start`, `forge.runtime.stop`, `forge.runtime.reload`, `forge.runtime.status`
   - `forge.debug.logs`, `forge.debug.errors`, `forge.debug.stacktrace`
3. **Cross-Platform UI Inspection Bridge**
   - Dev-only JS bridge injected in `forge dev` streaming `console.*`, `window.onerror`, `htmx:responseError`, and DOM snapshots.
   - `forge.ui.inspect`, `forge.ui.screenshot`, `forge.ui.console`, `forge.ui.network`, `forge.ui.interact`
4. **Database Tools**
   - `forge.database.inspect`, `forge.database.schema`, `forge.database.query`, `forge.database.migrate`

## Exit Criteria

- An MCP client can start a Forge app, inspect the live DOM/console, query `libSQL`, and verify UI changes end-to-end.
