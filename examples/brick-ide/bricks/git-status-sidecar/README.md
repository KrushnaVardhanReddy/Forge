# `@official/git-status-sidecar` (Tier 3 Sidecar Brick)

Displays the current Git branch and modified/untracked files inside `RightSidebar` using JSON-RPC 2.0 over stdio (`server.py`).

## Commands & Subscriptions
- Subscribes to `buffer:saved` and `workspace:*`
- Registers `git_status.refresh`
