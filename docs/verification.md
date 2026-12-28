# Verification record

Only synthetic workloads belong in public CI. The native GUI procedure below is separate and opt-in. No private messages, identifiers, challenges, queue databases, screenshots, login data or raw local logs are published.

## Automated matrix

### QueueWake 0.2.0 with Codex Skill

[Run 52200298722](https://github.com/wakewon/queuewake/actions/runs/52200298722) built revision `398070f` on 2026-12-28 UTC. Each platform passed rustfmt, Clippy, **7 unit tests and 18 integration tests**. All three extracted binaries were downloaded and their hashes checked. Each binary includes its own `install-skill` payload. GitHub may require sign-in. Artifacts are retained for 30 days.

| Binary | SHA-256 of extracted executable |
| --- | --- |
| [Linux x86-64](https://github.com/wakewon/queuewake/actions/runs/52200298722/artifacts/18012910017) | `118e6d6ea2c444379654778dacd2733acfa028d1ee1518c1a7d2190bc670ff05` |
| [macOS arm64](https://github.com/wakewon/queuewake/actions/runs/52200298722/artifacts/18011937146) | `7f3aad5a51d122edbdd898f346ff426cc1f5b5510e1f02b4369bee542b887d3e` |
| [Windows x64](https://github.com/wakewon/queuewake/actions/runs/52200298722/artifacts/18012446000) | `077eaf34b36514591ac8552f543e41b27966545db3662524d888afac05260a0c` |

Skill checks cover installation and refusal to overwrite, absent and invalid thread IDs, disallowed explicit overrides, missing Codex, scoped access, separate CLI and Skill batches, partial batches, manipulated identifiers, proof, outcomes and extra text, disabled reception, CRLF, duplicate receipts, and six concurrent receivers competing to acknowledge one unknown delivery. Only one receiver obtained the first ACK. These tests used synthetic fixtures.

### Earlier CLI baseline (0.1.0)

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

### Installed Skill on macOS arm64, 2026-12-28 UTC

The 0.2.0 macOS artifact was installed with `install-skill`. The installed instructions and metadata matched the reviewed files, the executable matched the downloaded binary, and the Skill Creator validator passed. The following tests used Codex CLI `0.180.0-alpha.5.1` and disposable projectless GUI conversations. The observer did not submit the background jobs, enter a thread ID, simulate input or acknowledge on behalf of the receiver.

**Natural-language launch and continuation passed.** A Chinese request explicitly asked for background execution without naming the Skill or supplying a session ID. Codex selected the installed Skill, registered a 30-second task in an isolated ledger and ended its initial turn. The job's thread ID matched the GUI conversation. The process produced a fresh numeric output file, printed the required marker and exited zero. The queue receipt included a resume warning. The original idle conversation still received exactly one notice. The receiving agent ran `skill receive`, which verified the complete batch and returned `first_ack=true` with consumed and acknowledged timestamps. The agent then copied the number into a newly created follow-up file and reported it. The observer checked the file bytes, creation time after ACK, unique delivery attempt and order of the two turns.

**Failure handling passed.** A second chat explicitly invoked the Skill. Its synthetic process printed the required marker and a misleading log line about creating a file, then exited 17. The receiver verified and ACKed the failed event once and reported exit 17. Neither the success-only output nor the file mentioned by the log appeared. The notification contained no log content.

**Busy turn and batch continuation passed.** A third chat registered two independent five-second jobs and stayed active with a separate foreground command. Both jobs finished while that turn was busy. They shared one submission ID and one batch. A single later turn received both events, ran the installed receiver once, and obtained a first ACK with two acknowledged receipts. Only afterward did the agent exclusively create a joined file. The observer checked the order against the ledger and verified that the joined bytes matched both outputs in the requested order.

Across these three chats, four jobs produced three notices. The receiver in each chat performed its own verification, consumption and ACK. All four receipts recorded one submission attempt. Resume warnings coexisted with successful GUI consumption. The disposable chats were archived and the test state removed. These observations cover the tested native client and permissions. Other clients can require explicit Skill invocation, additional approvals or manual recovery.

To reproduce the Skill checks, install a matching artifact in a trusted discovery location and use a fresh projectless chat per case. Specify a unique private absolute `--home` for all invocations in that chat. Request a background job with an observable output and a separate follow-up permitted only after successful verification. End the registration turn. Observe the GUI and the read-only ledger views without manually supplying a UUID, delivery, or ACK. Compare timestamps, job and event identity, the received envelope, the receiver's `first_ack` result and actual output. Include a nonzero exit with a misleading positive marker and two jobs that finish during another foreground command.

### Earlier CLI process checks on macOS arm64, 2026-12-27 UTC

| Check | Observation |
| --- | --- |
| Installation and execution | Installed the CI binary into a private temporary directory. The version, doctor command and explicit register/list/status flow worked. |
| Success, failure and timeout | Observed a zero exit with a required marker, a controlled exit of 7, and a one-second timeout with signal 9. A missing Codex executable produced a separate pre-launch delivery failure. |
| Cancellation | Confirmed a descendant belonged to the test process group before cancellation and was gone after the cancelled receipt. |
| Truncation | The retained prefix was eight bytes. A later marker still satisfied the success criterion. |
| Supervisor loss | Stopped only the disposable supervisor. Recovery recorded one interruption. Its Unix child survived long enough to finish once. A second recovery did not relaunch it. |
| Ambiguous delivery | A zero-exit stub without a receipt stayed unknown after recovery. An attempted retry was refused. |
| Disable and upgrade | Disabled starts were refused. The new executable read earlier receipts and recovery made no duplicate submissions. |

### Earlier CLI GUI checks on macOS

**Passed on macOS arm64 with Codex CLI `0.180.0-alpha.5.1`.** Two new projectless GUI conversations received four distinct events. Each event appeared in exactly one received turn, with one recorded send attempt. Both disposable conversations were archived afterward. No pre-existing working conversation was used.

| Job and receiver | Evidence at the sender | Evidence in the intended GUI conversation |
| --- | --- | --- |
| Success during an active turn, `ba05ac2` | The original 20-second deadline expired. Delivery was marked unknown and never retried. | After the active turn ended, a new turn returned the expected success outcome, batch and proof. This resolved the unknown result. |
| Exit 23 during the same active turn, `36d4bc9` | A distinct event with optional resume returned a matching queue receipt and stderr after about 30 seconds. | A subsequent turn returned the failure outcome and the matching batch and proof. |
| Success with the receiver idle, `ba9abd9` | A required output marker matched. The CLI returned zero with a target-bound submission ID and a specific resume warning. | The idle conversation woke and answered with the success outcome and matching batch and proof. |
| Process-tree cancellation, `ba9abd9` | The descendant was gone and the cancelled event was queued without resume or a warning. | The original conversation returned the cancellation outcome and the matching batch and proof. |

The initial turns were delayed during a period of DNS failures. The timing varies with connectivity and load. The observed 30-second queue invocation motivated the 90-second default. A successful queue receipt can still precede consumption by an arbitrary interval.

The test observer used the desktop's thread interface to compare the actual received message with the local event ID, job ID, thread, outcome and batch, then checked the assistant's returned challenge. Only then did the observer run `consume` and `ack` as separate commands. All four receipts reached `acknowledged`. Repeating an ACK and running recovery left the receipt list byte-for-byte unchanged. Normal installations require a cooperating receiver or an operator for this confirmation step. QueueWake does not read conversations or manufacture acknowledgements.

### Manual CLI reproduction protocol

1. Extract the CI artifact for the host, verify the checksum and install the executable into a private temporary directory. Set an absolute private state path for the whole trial. Check `doctor`, `--version` and `codex queue --help`.
2. Use an isolated synthetic UUID and `--no-notify` for local process-only cases. Inspect a success marker, a controlled failure, a timeout and a process tree. Request cancellation, then independently verify that the test grandchild is gone. Force exit only of a test supervisor you own, recover twice and inspect a one-shot counter. Check suppression via `disable` and restore via `enable`.
3. For definitive send failure, point `--codex` to a nonexistent absolute executable. For ambiguous acceptance, use a local stub that exits zero without a queue receipt. Check that recovery and an explicit retry cannot resend the unknown event.
4. Only with permission to use a live model, create an isolated, disposable GUI conversation. Pre-authorize it to return a short receipt containing the batch, proof and outcome for incoming test events. Do not direct the tests at any existing work. One trial should start while idle. Another should overlap an active turn. Use distinct jobs, never a replay of an ambiguous submission.
5. Check the actual assistant reply in the original GUI thread against the batch and terminal event. Use the received proof with `consume`, inspect the intermediate stage, then `ack`. A queue receipt or successful CLI exit alone cannot pass this test. Archive the disposable conversation after the check. Do not restart unrelated sessions or change global settings.

Native Windows and Linux Codex GUI behavior has not been verified. The hosted runner process tests do not establish desktop compatibility, session routing, network availability, or behavior after a user logs out.
