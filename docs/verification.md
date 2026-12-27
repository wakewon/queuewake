# Verification record

Only synthetic workloads belong in public CI. The native GUI procedure below is separate and opt-in. No private messages, identifiers, challenges, queue databases, screenshots, login data or raw local logs are published.

## Automated matrix

[Run 52147872836](https://github.com/wakewon/queuewake/actions/runs/52147872836) passed on Linux x86-64, macOS arm64 and Windows x64. It includes the Windows standard-handle inheritance correction. Before that change, two Windows checks observed already-finished commands when a caller captured CLI stdout. The same cancellation and descendant assertions passed without being weakened.

The matrix runs rustfmt, Clippy with warnings denied, unit and integration tests, and a release build on each runner. The test-only executable implements both synthetic workloads and a mock queue. It is excluded from release artifacts. No Codex login, real session, model or subscription is used.

Coverage includes immutable events, transactional rollback, unsupported ledger versions, lost ownership during command execution and queue submission, concurrent claims and recovery, isolated batches, actual child and grandchild termination, timeouts, disabled delivery, invalid UUIDs, missing executables, failure codes, marker and log-write failures, capped binary output, malicious log text, malformed queue responses, warning handling, late confirmation, wrong proof and thread, and duplicate ACK.

## Native checks

The manual checks use only CI binaries and disposable state. The delivery target is a newly created, isolated Codex GUI session. A mock queue result cannot establish a GUI wake-up.

### Reproduction protocol

1. Extract the CI artifact for the host, verify the checksum and install the executable into a private temporary directory. Set an absolute private state path for the whole trial. Check `doctor`, `--version` and `codex queue --help`.
2. Use an isolated synthetic UUID and `--no-notify` for local process-only cases. Inspect a success marker, a controlled failure, a timeout and a process tree. Request cancellation, then independently verify that the test grandchild is gone. Force exit only of a test supervisor you own, recover twice and inspect a one-shot counter. Check suppression via `disable` and restore via `enable`.
3. For definitive send failure, point `--codex` to a nonexistent absolute executable. For ambiguous acceptance, use a local stub that exits zero without a queue receipt. Check that recovery and an explicit retry cannot resend the unknown event.
4. Only with permission to use a live model, create an isolated, disposable GUI conversation. Pre-authorize it to return a short receipt containing the batch, proof and outcome for incoming test events. Do not direct the tests at any existing work. One trial should start while idle. Another should overlap an active turn. Use distinct jobs, never a replay of an ambiguous submission.
5. Check the actual assistant reply in the original GUI thread against the batch and terminal event. Use the received proof with `consume`, inspect the intermediate stage, then `ack`. A queue receipt or successful CLI exit alone cannot pass this test. Archive the disposable conversation after the check. Do not restart unrelated sessions or change global settings.

Native Windows and Linux Codex GUI behavior has not been verified. The hosted runner process tests do not establish desktop compatibility, session routing, network availability, or behavior after a user logs out.
