# Spec 007 — Brick Contract Hardening (Sanitization, CSP, Manifest Versioning, Themes)

## Motivation

Today any mounted brick can inject arbitrary HTML/JS into the shell, the Tauri CSP
allows `unsafe-inline`/`unsafe-eval`, theme bricks are detected by sniffing their HTML
content, and `brick.toml` declares no SDK/ABI compatibility. All four must be fixed
before community bricks are a real story, and the unsafe context plumbing in the
adapters should disappear at the same time.

## Behavior

### 1. Fragment sanitization (`brick-core`, applied before any webview swap)

- `HtmlFragment::sanitize(fragment) -> Result<HtmlFragment, BrickError>` walks the HTML
  and enforces:
  - allowed tags: structural/editor chrome only (`div`, `span`, `section`, `header`,
    `footer`, `h1`–`h6`, `p`, `ul`, `ol`, `li`, `button`, `input`, `select`, `option`,
    `pre`, `code`, `em`, `strong`, `table`, `thead`, `tbody`, `tr`, `td`, `th`,
    `template`, `style` scoped per 3 below);
  - `script`, `iframe`, `object`, `embed`, `link`, `meta`, `form`, event-handler
    attributes (`on*`), `javascript:` URLs, and inline `style="..."` beyond a safe
    subset (`color`, `background`, `display`, `flex*`, `grid*`, `gap`, `margin`,
    `padding`, `font*`, `width`, `height`, `max-height`, `overflow`, `border`,
    `border-radius`, `text-align`) are dropped; a dropped element/attribute is reported
    as a `brick:sanitized` event listing brick id and what was removed;
  - allowed attributes: `id`, `class`, `type`, `value`, `placeholder`, `title`, `style`
    (subset), `x-data`, `x-show`, `x-text`, `x-model`, `x-for`, `x-if`, `x-on:click` /
    `@click` with script text restricted to calling functions defined in the shell
    (denylisted: `window`, `document`, `eval`, `fetch`, `Function`, `import`), and every
    `hx-*` attribute (values validated to start with `/` and contain no scheme or `..`);
  - JS-island bricks (Tier 1 with `[ui].island = true`) are exempt: their fragments are
    marked trusted by the manifest and skipped by sanitization, but their entry file
    must live inside the brick directory (existing `confine_package_path` rule).
- `SlotManager::render_slot` / `render_brick` run sanitize on every brick-rendered
  fragment (core-rendered shell chrome is not sanitized).

### 2. CSP

- `src-tauri/tauri.conf.json` CSP becomes
  `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`
  with the shell's own inline `<script>`/`<style>` served under `'self'` via a build-time
  externalization (`ui/shell.js`, `ui/shell.css`) — no `unsafe-eval` anywhere and inline
  Alpine expressions keep working because Alpine itself stays a `'self'` script asset.
  Vendored ES modules (such as the `008` CodeMirror editor island) must be loaded as
  external `'self'` `<script type="module" src="...">` assets rather than inline module
  blocks.

### 3. Manifest contract (`brick-sdk`)

- `brick.toml` gains:
  - `[brick].sdk = "^0.1"` (semver requirement against `brick-sdk`'s published version;
    missing field rejects loads for tiers `wasm`/`sidecar` and warns for `ui`);
  - `[wasm].abi = 1` — the guest ABI version exported by `brick_sdk::wasm`; the host
    refuses Tier 2 loads whose exported ABI differs;
  - `[theme]` table (`vars = { bg = "#...", ... }`, `name`, optional `slot`) declaring
    themes explicitly; the host applies `[theme].vars` as CSS custom properties
    (`--bg` etc.) on load and reverts them on unload, keeping single-active-theme
    semantics. The HTML content sniffing heuristic is deleted.
- Loader/discovery surfaces contract mismatches as per-brick discovery errors
  (existing `brick:error` isolation path), never as host panics.

### 4. Adapter context plumbing

- `ScopedCtxPtr` unsafe transmutes in `wasm.rs` and `sidecar.rs` are removed. Each
  adapter stores an owned `Arc<dyn BrickContext>` for the duration of a guest call
  (WASM store state field; sidecar scoped state), allocating per call where needed. All
  existing trap/re-entrancy tests must keep passing unchanged.

### 5. Shell

- The webview consumes sanitized fragments only (no change beyond removing the
  `unsafe-inline` script exception). The event drawer shows `brick:sanitized` events so
  users see when a brick was filtered.

## Edge cases

- Sanitizer must not rewrite the shell's own chrome fragments; only brick paths route
  through it.
- Legacy repo bricks (`word-counter`, `welcome-panel`, `file-explorer`,
  `todo-finder`) must pass sanitization unchanged after their `sdk`/`[theme]`/ABI
  fields are added — update their manifests as part of this spec.
- A brick fragment failing sanitization renders nothing for that brick, emits
  `brick:sanitized` + `brick:error`, and never aborts the whole slot render.

## Non-goals

- Full CSS sanitization language, CSP nonces for brick-provided scripts (islands stay
  `'self'` files), and a general allowlist UI for users to trust bricks.
