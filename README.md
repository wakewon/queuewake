# QueueWake

[![CI](https://github.com/wakewon/queuewake/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wakewon/queuewake/actions/workflows/ci.yml)

QueueWake is an independent Rust CLI for running noninteractive local jobs and reporting their completion to one explicitly named Codex session. The same executable runs a detached supervisor per job. It checks native processes without polling a model. A queued message can start a normal Codex turn and use subscription quota.

[中文快速上手](docs/quickstart.zh-CN.md) · [安装 Codex Skill](docs/skill.md) · [Verification](docs/verification.md) · [Reliability and trust model](docs/design.md)

The [verified build and checksums](docs/verification.md#automated-matrix) cover Linux x86-64, Windows x64 and macOS arm64. Native Codex Skill discovery, wake-up, automatic ACK and authorized continuation were separately verified on Apple silicon, including an idle conversation, an active turn and a resume warning. Windows and Linux GUI delivery remain unverified.

## Install a CI binary

Use the latest successful **main** [Actions run](https://github.com/wakewon/queuewake/actions/workflows/ci.yml?query=branch%3Amain) for your platform. Download the corresponding artifact and extract it to a new directory. GitHub may require sign-in. The archives contain one executable and `SHA256SUMS`, with 30-day retention. No package manager, Rust toolchain, system service or global configuration change is necessary.

| Runner target | Artifact |
| --- | --- |
| Linux x86-64, glibc | `queuewake-linux-x86_64` |
| macOS Apple silicon | `queuewake-macos-arm64` |
| Windows x64 | `queuewake-windows-x86_64` |

For example, from a fresh directory with GitHub CLI already configured, on macOS or Linux choose the appropriate artifact.

```sh
repo=wakewon/queuewake
run=$(gh run list -R "$repo" --workflow ci.yml --branch main --event push --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download -R "$repo" "$run" -n queuewake-macos-arm64
shasum -a 256 -c SHA256SUMS   # Linux can use sha256sum -c SHA256SUMS
mkdir -p "$HOME/.local/bin"
install -m 755 queuewake "$HOME/.local/bin/queuewake"
"$HOME/.local/bin/queuewake" doctor
```

On Windows, after extracting the Windows artifact in a fresh directory, use PowerShell.

```powershell
$expected = ((Get-Content .\SHA256SUMS -Raw) -split '\s+')[0]
if ((Get-FileHash .\queuewake.exe -Algorithm SHA256).Hash -ne $expected) { throw "Checksum mismatch" }
$bin = Join-Path $env:LOCALAPPDATA QueueWake
New-Item -Type Directory -Force $bin | Out-Null
Copy-Item .\queuewake.exe $bin
& "$bin\queuewake.exe" doctor
```

Use the full executable path if it is outside PATH. Verify the run and commit you downloaded. A bundled checksum checks file integrity only. These builds are unsigned. Respect your host's security policy. The `doctor` command reports local configuration and executable discovery. It does not check authentication, open a conversation, or send a test message.

## Install the Codex Skill

From a verified 0.2.0 or newer download, run `./queuewake install-skill` (use `.\queuewake.exe install-skill` in PowerShell). On Unix, first make the extracted executable runnable with `chmod 755 ./queuewake`. The installer embeds the matching instructions, UI metadata and executable. It creates a fresh `queuewake` folder under `$CODEX_HOME/skills` or `~/.codex/skills` without modifying PATH, configuration or existing installations. To choose a [different discovery scope](https://developers.openai.com/codex/skills/), pass an absolute parent directory such as `--skills-dir "$HOME/.agents/skills"`.

In a new Codex conversation try a request like this one, using a command appropriate for the project.

> Use $queuewake to run `python3 analyze.py` in the background here, with a two-hour timeout. On success, verify the new report.csv and count its rows. On failure report the error without rerunning.

The Skill can also be selected by an explicit natural-language background request. Naming `$queuewake` makes the choice clear. The installed helper binds the current shell's `CODEX_THREAD_ID` automatically. It refuses missing or invalid identities. No thread ID needs to be pasted. The first turn reports the job ID and ends. A later notice triggers full batch verification and ACK in that same conversation. Only the first ACK can lead to previously authorized follow-up work. The receiving client must load the Skill and be able to execute its helper under normal permissions. See [how the Skill confirms delivery](docs/design.md#skill-receiver).

To upgrade or uninstall, finish or cancel running jobs and reconcile pending confirmations. Move the installed folder outside all skill search paths, keeping the private ledger. Run the new installer or restore a compatible backup. Avoid mixing old and new writers on the same active ledger.

## Run a job manually

Use a trusted native executable, an explicit thread UUID and a literal argument vector after `--`. Manual `start` still requires `--thread` and rejects names. The working directory and environment come from the caller. The default state location is a private `~/.queuewake` directory. To isolate a run, use the same absolute `--home` option or `QUEUEWAKE_HOME` on **every** invocation. Directory permissions must be private (0700 on Unix).

```sh
# Set THREAD to the intended existing Codex session UUID first.
queuewake start --thread "$THREAD" --timeout 60 --success-text READY -- /usr/bin/printf '%s\n' READY
queuewake list --thread "$THREAD"
# Set JOB to the job_id from start or list.
queuewake status "$JOB"
queuewake logs "$JOB" --bytes 4096
queuewake cancel "$JOB"   # only while active
```

```powershell
# Set $ThreadId to the intended session UUID first.
& "$bin\queuewake.exe" start --thread $ThreadId --timeout 60 --success-text READY -- powershell.exe -NoProfile -Command "Write-Output READY"
& "$bin\queuewake.exe" list --thread $ThreadId
```

Commands return JSON on stdout. A successful `start` means registration. Inspect `state`, `event` and `delivery` separately for the actual outcome. Each terminal event has a unique UUID. Times are Unix milliseconds. `cancel` requests a hard stop of the owned process group or Windows Job Object. Check the final receipt for races with natural exit. A task that daemonizes, needs interactive stdin, moves to another session or depends on descendants after its own exit is outside the supported contract.

- Supply `--id` with your own fresh job UUID when your caller might submit twice. Reuse is rejected. Keep the same ledger.
- `--no-notify` records the result locally without invoking Codex. It still requires an explicit thread binding.
- `--log-bytes` bounds the merged stdout/stderr prefix (default 1 MiB, maximum 64 MiB). `logs` returns a JSON-escaped tail of that retained prefix. Invalid UTF-8 is replaced for display. Treat logs as untrusted and potentially sensitive.
- `--timeout` sets a command deadline in seconds. The default is unlimited. A required literal `--success-text` is matched over the entire merged stream. Zero exit and complete logging are also required for success.
- `--codex` pins an absolute executable. Otherwise QueueWake searches absolute PATH entries for `codex` or `codex.exe`. Confirm `codex queue --help` is supported. Optional `--resume` requests daemon resume. A warning may coexist with an accepted queue entry. `--queue-timeout` defaults to 90 seconds.

## Receive and verify manual jobs

Only the fixed completion envelope goes to `codex queue --thread … --message …`. It carries a batch ID, a random proof, and up to eight event IDs, job IDs and outcomes. No command text, paths or log content is sent. Treat the message as automated data. Only act within the original user's instructions. Loading, consuming and acknowledging a queue entry depend on the receiving client and session.

A matching queue receipt yields `queued`. Exit zero alone is insufficient. To record independent evidence, the intended receiver or trusted operator reads the actual **received** batch, verifies its IDs against local status, then supplies its batch and proof. Use an explicitly authorized receiver for unattended confirmation.

```sh
queuewake consume --thread "$THREAD" --batch "$BATCH" --proof "$PROOF"
# After reviewing or accepting the batch
queuewake ack --thread "$THREAD" --batch "$BATCH" --proof "$PROOF"
```

These are separate, idempotent, batch-wide actions. QueueWake never generates a receiver ACK for itself. Protect the proof from shell history and unauthorized observers. Without a cooperating receiver the ledger can stay queued indefinitely. See the [state transitions and limitations](docs/design.md).

## Recovery, disable and rollback

- After an interrupted supervisor or host restart, inspect `list`, then run `queuewake recover`. This can send pending events. It never restarts a computation. A lost supervisor leaves an interrupted receipt. Check for surviving Unix processes using independent evidence. Never kill a PID just because it appears in an old receipt.
- Only a definite failure before queue launch can be retried, with `queuewake retry "$JOB" --codex /absolute/path/to/codex`. The event ID stays fixed. `unknown` covers lost senders, nonzero returns, timeouts and unrecognized receipts. Inspect the original session. Unknown and queued events cannot be resent through this CLI.
- `queuewake disable` blocks new jobs and suppresses unsent events in that state directory, including those from running jobs. Commands keep running. An in-flight send can finish. `queuewake enable` permits future jobs without replaying suppressed work.
- Before replacing or removing the executable, disable it and let existing commands finish or explicitly cancel them. Wait for in-flight sends. Back up the **entire** inactive state directory privately. Restore an earlier compatible binary if needed. Unsupported database versions fail closed. Do not replay a stale backup. Uninstall by removing the installed executable. Retain the ledger for deduplication and audit, or delete it only when you deliberately intend to discard all local receipts and logs. There is no automatic retention cleanup.

## Development

Rust dependency resolution, formatting, linting, tests and release builds run in [GitHub Actions](.github/workflows/ci.yml). The optional manual `prepare` job produces a reviewable formatting patch and lockfile. It does not write back to the repository. Matrix checks use the committed lockfile and synthetic fixtures with no real Codex service. See [AGENTS.md](AGENTS.md) before contributing.
