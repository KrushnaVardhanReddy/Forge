# Phase 3: Forge Bridge

**Goal:** Provide controlled native OS integrations (dialogs, notifications, filesystem, windowing) behind a capability/permission system with graceful Web fallbacks.

## Deliverables

1. **Native IPC & Capability Layer (`forge-bridge`)**
   - Explicit permission declarations in `forge.config.toml` / `native/permissions/`.
   - Origin validation and strict separation from untrusted WebView content.
2. **Core Native APIs**
   - File open/save dialogs (`rfd`), native notifications, clipboard, and window controls.
   - Graceful Web fallbacks (e.g., `<input type="file">`, Web Notifications API) when running via `forge serve`.

## Exit Criteria

- Unauthorized native calls are rejected and logged.
- A sample app uses file dialogs and notifications on Desktop and falls back cleanly on Web.
