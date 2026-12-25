# `@official/mini-terminal` (Tier 3 Sidecar Brick)

Provides an interactive command runner inside `BottomPanel` backed by a JSON-RPC 2.0 stdio sidecar (`server.py`).

## Commands & Subscriptions
- Registers `mini_terminal.exec` and `mini_terminal.clear`
- Subscribes to `workspace:*`
