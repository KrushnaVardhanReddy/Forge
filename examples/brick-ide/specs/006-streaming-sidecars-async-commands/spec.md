# Spec 006 — Sidecar Notifications and Async Command Completion

## Motivation

Tier 3 is request/response only. A terminal brick cannot stream stdout chunks, and an
LSP or AI brick cannot run a multi-second command without blocking the synchronous bus
(and anything that dispatches it). Two protocol additions fix both without changing the
microkernel boundaries.

## Behavior

### 1. Sidecar → host notifications (`brick-core`)

- The sidecar transport accepts unsolicited JSON-RPC 2.0 notification lines (no `id`)
  of the form `{"method": "<method>", "params": {...}}`:
  - `brick/event` with params `{ "topic": "...", "payload": {...} }` publishes onto the
    Event Bus with source set to the sidecar's brick id (requires `events:publish`
    capability; denial publishes `brick:error` and drops the notification);
  - `brick/log` with params `{ "message": "..." }` publishes `brick:log` for debugging.
- Unknown notification methods are ignored (logged as `brick:error` with the method name).
- Notifications are processed on the existing stdout reader thread; request/response
  correlation is untouched, and a notification storm cannot starve pending responses
  (bounded notification queue of 1024, overflow drops oldest and emits `brick:error`).
- Host → sidecar direction is unchanged (`brick/on_event`, `brick/on_command`,
  `brick/render_slot`, `brick/shutdown` requests plus responses to sidecar host calls).

### 2. Async command completion (`brick-core` + adapters)

- `EventCommandBus::dispatch_command_async(command, payload)` returns a `request_id`
  (u64) immediately and publishes `command:accepted { "request_id", "command" }`.
- Completion arrives as events published by the executing side: `command:progress`
  (`{ "request_id", "stage", "percent?" }`) and `command:completed`
  (`{ "request_id", "ok": true, "value" }` or `"ok": false, "error" }`). The core keeps
  a bounded registry of pending requests (1024) and expires entries never completed
  after 60 s by publishing `command:completed { "ok": false, "error": "timeout" }`.
- The sidecar adapter maps `brick/notify` requests — sidecars call the host with
  `method: "command/progress"` / `"command/complete"` carrying `request_id` — into
  those bus publishes, so a sidecar can accept a long command synchronously over its
  own thread and complete it later.
- `dispatch_command` stays fully synchronous; async dispatch is opt-in per call site.
- No async runtime is introduced: completion is event-driven on the existing bus
  (`spawn_blocking` only where the sidecar adapter already owns threads).

### 3. Shell

- `POST /commands-async/<command>` mirrors `/commands/<command>` but returns the
  `command:accepted` payload fragment; the event drawer already displays
  `command:progress` / `command:completed` events without changes.
- No menu/UI additions in this spec beyond the route (terminal/LSP bricks land in
  Phase 2C and consume it).

### 4. Example bricks

- `@official/mini-terminal` demonstrates streaming: its Python sidecar emits
  `brick/event` notifications (`terminal:output` topic carrying chunk text) and
  completes `terminal.run` asynchronously via `command/complete`. Its rendered fragment
  subscribes to `terminal:output` and appends chunks into an `<pre>` block.

## Edge cases

- Notification with malformed JSON or non-UTF-8 lines logs `brick:error` and continues.
- Sidecar publishes an event topic it lacks `events:publish` for → denied + `brick:error`.
- Async dispatch of an unregistered command fails synchronously at the call site.
- Duplicate `command:completed` for the same `request_id` is ignored (idempotent close).

## Non-goals

- Cancellation tokens, backpressure protocols, and PTY allocation; PTY lands with the
  Phase 2C terminal brick, cancellation with the async follow-up in Phase 3.
