# Tasks 007: Brick Contract Hardening

**Spec:** [`specs/007-brick-contract-hardening/spec.md`](./spec.md)

## 1. Fragment sanitizer (TDD)
- [x] **Red**: `crates/brick-core/tests/slots_tests.rs` — malicious fragments
      (`<script>`, `onerror=`, `javascript:` href, `hx-get="https://…"`, out-of-subset
      inline styles) are stripped/rejected with `brick:sanitized`; clean Tier 1 fragments
      and island-marked fragments pass through; failing brick does not abort slot render.
- [x] **Green**: implement `HtmlFragment::sanitize` + slot-manager integration
      (minimal HTML tokenizer; no new heavyweight dependency).

## 2. CSP externalization
- [x] **Red**: markup test asserts `index.html` references `./shell.js` / `./shell.css`
      and contains no inline `<script>`/`<style>` bodies; config test asserts the CSP
      string has no `unsafe-eval` and no script-src `unsafe-inline`.
- [x] **Green**: move shell inline script/style into `src-tauri/ui/shell.js|css` and
      tighten `tauri.conf.json`.

## 3. Manifest contract (TDD)
- [x] **Red**: `crates/brick-sdk/tests/sdk_tests.rs` — `sdk` requirement parsing +
      load refusal for wasm/sidecar without it; `[wasm].abi` mismatch refusal;
      `[theme]` table parsing and validation; theme bricks apply/revert CSS vars via the
      table (delete content-sniffing `is_theme_package`).
- [x] **Green**: extend manifest schema, host theme application, and loader checks;
      update repo brick manifests (`sdk`, ABI, `[theme]` for `theme-nord`).

## 4. Adapter unsafe removal
- [x] **Red**: keep existing wasm/sidecar trap, fuel, re-entrancy, and lifecycle tests
      as the safety net (they must fail if behavior regresses).
- [x] **Green**: replace `ScopedCtxPtr` plumbing with owned `Arc<dyn BrickContext>`
      frames in `wasm.rs` / `sidecar.rs`; remove the `unsafe impl Send/Sync` blocks.

## 5. Real E2E, Review, Ship
- [x] `make check` green; repo bricks load and render unchanged after manifest updates.
- [x] Read-only AI review focused on the sanitizer and unsafe removal; fix critical/high
      findings.
- [x] Update this checklist, commit, and push.
