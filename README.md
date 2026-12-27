# QueueWake

A cross-platform local background job supervisor and event-driven session wake-up adapter for Codex.

This project is under development. It is an independent tool, not an official OpenAI product.

## Goals

- Start and monitor long-running jobs without model polling, preserve logs and exit status, and deliver bounded completion events to the originating session.
- Support explicit enrollment by session UUID, durable task and event IDs, safe cancellation, deduplication, and verified delivery.
- Prefer documented Codex interfaces, including `codex queue`. Evaluate App Server tool output and MCP Tasks as optional adapters.
- Build and run automated Rust tests on GitHub Actions across Windows, macOS, and Linux. Perform separate local end-to-end tests with CI-built artifacts and disposable sessions.
- Never embed user-specific paths, credentials, personal information, session IDs, or private job logs in tracked files.

No production installation is available yet.
