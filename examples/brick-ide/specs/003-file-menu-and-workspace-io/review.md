# Spec 003 — Local AI Review and Remediation Record

Reviewer output was written read-only to `graphify-out/spec003-review.md` (gitignored
knowledge-graph output), with verdict **FAIL** on first pass. All CRITICAL/HIGH findings
and the actionable MEDIUM/LOW findings were remediated in the same change set; the full
workspace suite (`cargo test --workspace`, now 17 core host tests + 13 bridge tests),
`cargo clippy --workspace --all-targets -- -D warnings`, and `cargo build -p brick-ide`
are green after remediation.

## Findings and dispositions

1. **HIGH — typing/activation race could clobber buffer content.** `syncBuffer()` now
   captures the target buffer id and content at input time and only applies the returned
   snapshot when the active buffer id is unchanged; stale debounced results are dropped.
   (index.html)
2. **MEDIUM — write-path symlink escapes untested.** Added
   `core_save_file_rejects_symlink_escapes_outside_workspace_root` (unix) covering both a
   symlinked target file and a symlinked parent directory resolving outside the root,
   asserting the outside targets stay unmodified. (host_tests.rs)
3. **MEDIUM — Save As prefill could blank on canonical-root mismatch.** The fragment now
   canonicalizes the workspace root before `strip_prefix`; bridge test asserts the input
   is pre-filled with `value="hello.txt"`. (state.rs, bridge_tests.rs)
4. **MEDIUM — dot-file listing contradicted the test's claim.** The walker now skips
   dot-files as well as dot-directories, and the listing fixture gains `.hidden-file` so
   the assertion is no longer vacuous. (host.rs, host_tests.rs)
5. **MEDIUM — orphaned `save_buffer` IPC accepted arbitrary paths.** `AppState::save_buffer`
   now validates any provided path (relative, non-traversing, parent/target containment
   under the canonical workspace root) and resolves it inside the root before marking the
   buffer saved; the bridge test was retargeted from an absolute `/tmp` path to a
   workspace-relative save plus explicit rejection assertions for `../` and absolute
   paths. (state.rs, bridge_tests.rs)
6. **MEDIUM — Save As prefill correctness untested.** Covered by the `value="hello.txt"`
   assertion above.
7. **LOW — empty Save As path failed silently.** `/files/open` and `/files/save` POST
   handlers render the modal error fragment for missing/empty path payloads instead of
   returning `Err` that only reached the console. (state.rs)
8. **LOW — degenerate save path surfaced as Internal.** `write_workspace_file` now
   rejects `"."`, trailing-separator, and file_name-less spellings as `InvalidInput`;
   the rejection test list includes `"."` and `"out/"`. (host.rs, host_tests.rs)
9. **LOW — close-path activation asymmetry and post-mutation publish error.**
   `BufferManager::close` emits `buffer:active_changed` for the fallback buffer when the
   active buffer is closed (new core test pins it), and `set_active_buffer` treats the
   activation-event publish as best-effort so activation never reports failure after
   mutating state. (buffer.rs, host_tests.rs)

## Accepted residuals (non-blocking, tracked elsewhere)

- Canonicalize→write TOCTOU on symlink swap remains accepted under the single-user
  desktop threat model; revisit with spec 007 hardening.
- Repeated `core.open_file` of the same path opens duplicate buffers; dedupe is queued
  as an explicit spec 004 task item (buffer tabs make it user-visible).
- Follow-up test ideas recorded by the reviewer (oversize-save rejections on both
  helpers, explicit `buffer_id` precedence, `workspace:file_saved` payload field
  assertions, walker determinism/depth/truncation) are folded into the spec 004/011
  test checklists where they naturally belong.
