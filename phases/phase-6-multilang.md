# Phase 6: Multi-Language Backends

**Goal:** Support Go and Python backends for Desktop and Web deployments through a standardized managed-process adapter contract.

## Deliverables

1. **Backend Adapter Contract**
   - Standardized HTTP/health-check/logging protocol between Forge Core and external backend processes.
2. **Go & Python Adapters**
   - Managed child-process lifecycle, crash recovery, and unified `forge logs` streaming.
   - Clear documentation of Mobile constraints (Rust-only core or remote backend).

## Exit Criteria

- A Go or Python backend serves HTMX fragments through Forge Core on Desktop and Web with unified logging.
