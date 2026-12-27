# Verification record

Only synthetic workloads belong in public CI. The native GUI procedure below is separate and opt-in. No private messages, identifiers, challenges, queue databases, screenshots, login data or raw local logs are published.

## Automated matrix

[Run 52148317176](https://github.com/wakewon/queuewake/actions/runs/52148317176) built revision `ba9abd9` on 2026-12-27 UTC. All three platforms passed 6 unit and 13 integration tests each. The downloaded executables matched the packaged SHA-256 checksums. The artifacts below require GitHub access and expire after 30 days.

| Binary | SHA-256 of extracted executable |
| --- | --- |
| [Linux x86-64](https://github.com/wakewon/queuewake/actions/runs/52148317176/artifacts/17992020818) | `1c4a80cd5b7394a1a00611659f48d6d68ce3f91185223ced2d114e8fe4093a7a` |
| [macOS arm64](https://github.com/wakewon/queuewake/actions/runs/52148317176/artifacts/17991652780) | `8444b91c11816e75b842052a1ea9346b945fd1a7e77948d9d2c5c63153e49633` |
| [Windows x64](https://github.com/wakewon/queuewake/actions/runs/52148317176/artifacts/17991312691) | `0b721f181658e04b9adec67ec082821825063575cbafe9312404daf46380d73e` |

[Run 52147872836](https://github.com/wakewon/queuewake/actions/runs/52147872836) passed on Linux x86-64, macOS arm64 and Windows x64. It includes the Windows standard-handle inheritance correction. Before that change, two Windows checks observed already-finished commands when a caller captured CLI stdout. The same cancellation and descendant assertions passed without being weakened.

The matrix runs rustfmt, Clippy with warnings denied, unit and integration tests, and a release build on each runner. The test-only executable implements both synthetic workloads and a mock queue. It is excluded from release artifacts. No Codex login, real session, model or subscription is used.

Coverage includes immutable events, transactional rollback, unsupported ledger versions, lost ownership during command execution and queue submission, concurrent claims and recovery, isolated batches, actual child and grandchild termination, timeouts, disabled delivery, invalid UUIDs, missing executables, failure codes, marker and log-write failures, capped binary output, malicious log text, malformed queue responses, warning handling, late confirmation, wrong proof and thread, and duplicate ACK.

## Native checks

The manual checks use only CI binaries and disposable state. The delivery target is a newly created, isolated Codex GUI session. A mock queue result cannot establish a GUI wake-up.

### macOS arm64, 2026-12-27 UTC

| Check | Observation |
| --- | --- |
| Installation and execution | Installed the CI binary into a private temporary directory. The version, doctor command and explicit register/list/status flow worked. |
| Success, failure and timeout | Observed a zero exit with a required marker, a controlled exit of 7, and a one-second timeout with signal 9. A missing Codex executable produced a separate pre-launch delivery failure. |
| Cancellation | Confirmed a descendant belonged to the test process group before cancellation and was gone after the cancelled receipt. |
| Truncation | The retained prefix was eight bytes. A later marker still satisfied the success criterion. |
| Supervisor loss | Stopped only the disposable supervisor. Recovery recorded one interruption. Its Unix child survived long enough to finish once. A second recovery did not relaunch it. |
| Ambiguous delivery | A zero-exit stub without a receipt stayed unknown after recovery. An attempted retry was refused. |
| Disable and upgrade | Disabled starts were refused. The new executable read earlier receipts and recovery made no duplicate submissions. |

### Native Codex GUI on macOS

**Passed on macOS arm64 with Codex CLI `0.180.0-alpha.5.1`.** Two new projectless GUI conversations received four distinct events. Each event appeared in exactly one received turn, with one recorded send attempt. Both disposable conversations were archived afterward. No pre-existing working conversation was used.

| Job and receiver | Evidence at the sender | Evidence in the intended GUI conversation |
| --- | --- | --- |
| Success during an active turn, `ba05ac2` | The original 20-second deadline expired. Delivery was marked unknown and never retried. | After the active turn ended, a new turn returned the expected success outcome, batch and proof. This resolved the unknown result. |
| Exit 23 during the same active turn, `36d4bc9` | A distinct event with optional resume returned a matching queue receipt and stderr after about 30 seconds. | A subsequent turn returned the failure outcome and the matching batch and proof. |
| Success with the receiver idle, `ba9abd9` | A required output marker matched. The CLI returned zero with a target-bound submission ID and a specific resume warning. | The idle conversation woke and answered with the success outcome and matching batch and proof. |
| Process-tree cancellation, `ba9abd9` | The descendant was gone and the cancelled event was queued without resume or a warning. | The original conversation returned the cancellation outcome and the matching batch and proof. |

The initial turns were delayed during a period of DNS failures. The timing varies with connectivity and load. The observed 30-second queue invocation motivated the 90-second default. A successful queue receipt can still precede consumption by an arbitrary interval.

The test observer used the desktop's thread interface to compare the actual received message with the local event ID, job ID, thread, outcome and batch, then checked the assistant's returned challenge. Only then did the observer run `consume` and `ack` as separate commands. All four receipts reached `acknowledged`. Repeating an ACK and running recovery left the receipt list byte-for-byte unchanged. Normal installations require a cooperating receiver or an operator for this confirmation step. QueueWake does not read conversations or manufacture acknowledgements.

### Reproduction protocol

1. Extract the CI artifact for the host, verify the checksum and install the executable into a private temporary directory. Set an absolute private state path for the whole trial. Check `doctor`, `--version` and `codex queue --help`.
2. Use an isolated synthetic UUID and `--no-notify` for local process-only cases. Inspect a success marker, a controlled failure, a timeout and a process tree. Request cancellation, then independently verify that the test grandchild is gone. Force exit only of a test supervisor you own, recover twice and inspect a one-shot counter. Check suppression via `disable` and restore via `enable`.
3. For definitive send failure, point `--codex` to a nonexistent absolute executable. For ambiguous acceptance, use a local stub that exits zero without a queue receipt. Check that recovery and an explicit retry cannot resend the unknown event.
4. Only with permission to use a live model, create an isolated, disposable GUI conversation. Pre-authorize it to return a short receipt containing the batch, proof and outcome for incoming test events. Do not direct the tests at any existing work. One trial should start while idle. Another should overlap an active turn. Use distinct jobs, never a replay of an ambiguous submission.
5. Check the actual assistant reply in the original GUI thread against the batch and terminal event. Use the received proof with `consume`, inspect the intermediate stage, then `ack`. A queue receipt or successful CLI exit alone cannot pass this test. Archive the disposable conversation after the check. Do not restart unrelated sessions or change global settings.

Native Windows and Linux Codex GUI behavior has not been verified. The hosted runner process tests do not establish desktop compatibility, session routing, network availability, or behavior after a user logs out.
