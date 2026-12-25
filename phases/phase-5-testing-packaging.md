# Phase 5: Testing & Packaging

**Goal:** Automate testing, diagnostics, and cross-platform distribution for Desktop and Web.

## Deliverables

1. **Testing (`forge test`)**
   - Unit, integration, and automated UI/HTMX flow testing.
2. **Diagnostics (`forge doctor`)**
   - Checks Rust toolchain, WebView2/WebKitGTK/WKWebView dependencies, `libSQL` state, and config validity.
3. **Packaging (`forge build`, `forge package`)**
   - Windows (`.exe`/`.msi`), macOS (`.app`/`.dmg`), Linux (`.deb`/`.AppImage`), and Web container/binary output.

## Exit Criteria

- `forge doctor` accurately diagnoses missing system dependencies.
- `forge package` produces runnable artifacts for the host OS and Web.
