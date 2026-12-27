# QueueWake reliability and trust model

## Process ownership

Each successful registration has one independent supervisor. The CLI re-executes the same binary with detached stdio and a bounded request over stdin. It waits for the SQLite row belonging to that worker before returning. The worker holds a per-job OS file lock before registration and through the terminal transaction. A caller can supply a stable non-nil job UUID with `--id`. The primary key refuses duplicate launches, including concurrent attempts. In an uncertain launch, inspect that ID before deciding what to do. Without a supplied ID, inspect `list`.

The registered command inherits its launch directory and environment. It runs directly with null stdin, using UTF-8 arguments. It must be a noninteractive foreground program that waits for its descendants. The CLI never constructs a shell script. An explicitly invoked shell can interpret its own arguments, so keep untrusted input out of shell commands. Use absolute paths to trusted executables. No policy, sandbox or approval boundary is changed.

On Unix the supervisor starts a new session, then creates a separate process group for its command. Cancellation and timeout signal that group with SIGKILL while the leader is still owned and unreaped. On Windows a Job Object contains the suspended child before it resumes. Cancellation terminates the job. There is no machine-wide PID or process-name search. The recorded PIDs are historical diagnostics only. Cancellation is asynchronous and races with natural exit. There is no graceful checkpoint or rollback of a partially written output. A task that creates its own Unix session or detaches can escape group control. A killed Unix supervisor may leave live processes. Interrupted is an observation about supervision, never a guarantee that computation stopped.

The owner checks native exit status, the cancellation bit and a monotonic deadline at approximately 150 ms intervals. No model is used. Stdout and stderr share a pipe. The retained prefix is bounded and later bytes are still drained. A literal success marker is matched across read boundaries, even after truncation. A matching marker alone cannot turn a nonzero exit into success. A write failure or an inherited pipe still open three seconds after exit prevents reporting success. A marker is evidence about bytes, not verification of scientific results.

## Delivery protocol

The private local ledger uses SQLite FULL synchronization, immediate write transactions, one unique job key and one unique terminal event per job. Only QueueWake owns this database. There is no dependency on internal Codex storage. A coalescing delay of 450 ms allows up to eight pending events with exactly the same thread, executable, resume setting and queue timeout to share a submission. No batch contains arbitrary command output, filenames, arguments or exception text. A local event exists even if notification fails.

| Stage | Durable evidence and allowed next action |
| --- | --- |
| `waiting` | Active job with notification enabled. |
| `pending` | A terminal receipt is committed and awaiting a send attempt. |
| `sending` | Batch and random challenge are committed, and the sender holds its own lock. Never automatically replay a lost claim. |
| `queued` | A zero exit and an exact, target-bound Codex queue receipt. Any stderr sets a separate warning flag. |
| `unknown` | Lost sender, timeout, nonzero queue exit or unrecognized stdout. Inspect the original conversation. No retry, including after restart. |
| `failed` | Queue executable missing or unable to start, or a local preflight failure. Explicit retry only. |
| `consumed` | Receiver or trusted observer supplied the matching thread, batch and proof. Can resolve an unknown result or race the queue return. |
| `acknowledged` | Explicit acknowledgement after consumption. Duplicate confirmations are idempotent. |
| `disabled` | Suppressed before submission. Enabling does not replay it. |

A queue process is started **outside** the transaction. A crash in the gap after committing the claim may lose a notification. This is the deliberate cost of refusing to guess whether the external side effect happened. No exactly-once transport guarantee is possible with this interface. A late queue response cannot downgrade confirmation. The CLI exposes submission metadata, never the proof in job status. The proof is an unpredictable correlation value conveyed in the batch. It is visible to the recipient, local command-line observers and the ledger owner. It does not authenticate a person or attest that a model did useful work. Never let a message expand permissions.

`recover` checks ownership using the same lock files. It marks abandoned active tasks interrupted and abandoned in-flight sends unknown. It then attempts only pending work that has no unresolved send. It may invoke the previously registered Codex binary. No task argv is saved for replay. There is no startup service. Run recovery explicitly after an unexpected restart. Keep the directory on a local filesystem supporting process locks, with private permissions and an intact database and lock files. Do not edit rows, remove active files, share a directory between machines, or restore a stale backup and send pending work without first reconciling external effects.

## Interface decisions

- The [Codex CLI reference](https://developers.openai.com/codex/cli/reference/) documents text queueing and optional resume. The [official queue implementation](https://github.com/openai/codex/blob/fbcfc5c19f3a8a77f6c282f4ef7a792c1849fc16/codex-rs/tui/src/session_queue_commands.rs) and [CLI tests](https://github.com/openai/codex/blob/fbcfc5c19f3a8a77f6c282f4ef7a792c1849fc16/codex-rs/cli/tests/queue.rs) establish the human-readable receipt and warning behavior for that revision. A changed output format fails closed to unknown. Queue text can appear as user input. The fixed message identifies automation and grants no authority.
- The `Adapter` trait receives a bounded batch and returns evidence. [App Server toolOutput](https://developers.openai.com/codex/app-server/), [SDK ExternalMessage](https://github.com/openai/codex/blob/fbcfc5c19f3a8a77f6c282f4ef7a792c1849fc16/sdk/python/examples/16_external_message/sync.py) and [MCP Tasks](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/tasks) remain design options. None is enabled or a fallback. Each needs a public routing contract, explicit ownership, failure and duplicate semantics, and compatible native-session tests. A task protocol alone cannot prove that a Codex GUI consumed anything.
- [codex-long-jobs](https://github.com/zycdev/codex-long-jobs/tree/1e65722f9c971a6161b2928ba7d534aa5bb4d224) was a design reference for detached supervision and distinguishing queue acceptance from wake-up. It is an [MIT-licensed](https://github.com/zycdev/codex-long-jobs/blob/1e65722f9c971a6161b2928ba7d534aa5bb4d224/LICENSE) Python project primarily tested on Linux. QueueWake implements its own Rust supervisor, with no copied source, daemon RPC or compatibility helper.
