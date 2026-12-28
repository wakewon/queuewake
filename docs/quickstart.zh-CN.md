# QueueWake 快速上手

QueueWake 用本地进程监督长任务。只有你明确绑定会话 UUID 并启动的命令才会受它管理。监督器不会定期询问模型。Codex 消费完成事件时可能启动正常轮次并消耗额度。

[已验证的构建及校验和](verification.md#automated-matrix)覆盖 Linux、Windows 和 macOS。Mac 原生 Codex GUI 已实测 Skill 自动绑定、空闲唤醒、忙碌轮次结束后批量消费、自动 ACK、成功后续做和失败时停止。Windows 与 Linux 的原生 GUI 尚未验证。

## 安装与首次试跑

在 Codex 对话里使用时，建议直接[安装 QueueWake Skill](skill.md)。从 0.2.0 起，只需一次安装，明确要求后台执行即可绑定当前会话、核验通知并 ACK。下面介绍手动 CLI 操作，适用于在终端指定会话 UUID 的场景。

从 [GitHub Actions](https://github.com/wakewon/queuewake/actions/workflows/ci.yml?query=branch%3Amain) 选择主分支上一次成功的推送构建，下载与你系统匹配的制品，解压到新目录并校验 SHA256SUMS。具体安装命令见 [README](../README.md#install-a-ci-binary)。程序未签名，遵循系统安全策略。无需修改系统服务、Codex 配置或其他会话。

先运行 `queuewake doctor` 和 `codex queue --help`。前者只检查本地配置和是否找到可执行文件。请使用可信的绝对路径，尤其是在 Windows 只有命令包装脚本的环境中。所有命令默认使用私有目录 `~/.queuewake`。也可以在每次调用时使用相同的绝对路径 `--home`，或设置当前终端的 `QUEUEWAKE_HOME`。Unix 目录应属于本人且权限为 0700。

下面的例子适用于 macOS 和 Linux。先把 `THREAD` 设置成你明确选择的现有 Codex 会话 UUID。首次可加 `--no-notify`，只验证本地任务。

```sh
queuewake start --thread "$THREAD" --no-notify --timeout 60 --success-text READY -- /usr/bin/printf '%s\n' READY
queuewake list --thread "$THREAD"
```

用返回的 `job_id` 设置 `JOB`。去掉 `--no-notify` 并启动新任务即可在完成时投递。使用 `--id` 指定自己生成的任务 UUID，可防止调用方重复启动同一个任务。每个任务都有独立的后台监督进程，启动返回只表示登记完成。

```sh
queuewake status "$JOB"
queuewake logs "$JOB" --bytes 4096
queuewake cancel "$JOB"
```

仅在确实需要时取消运行中的任务。取消和超时都会强制结束受管进程组或 Windows 作业对象，无法撤销已经写出的文件。只支持能在前台等待子进程结束的非交互程序。Unix 上自行脱离进程组的子进程可能继续运行。

## 看懂结果

- `state` 表示任务状态，`event` 保存终态、退出码、信号、成功标记和日志截断信息。日志合并标准输出与错误，默认只保留前 1 MiB。超出限制后仍检查成功标记。日志可能含私密或恶意内容，不应直接执行。
- `delivery.stage` 表示投递证据。入队凭据匹配时为 `queued`。即使附加的 `--resume` 产生告警，原会话仍可能消费。没有接收端确认时，程序不会自行标记已消费。
- 收到批次后，由授权的接收端或实际观察到原会话回复的人，核对批次内的事件和任务。将消息里的 `batch` 与 `proof` 作为下列参数。确认覆盖整个批次。只有消费成功后才可 ACK。凭据只用于关联，不能证明操作者身份，也不授予新权限。

```sh
queuewake consume --thread "$THREAD" --batch "$BATCH" --proof "$PROOF"
queuewake ack --thread "$THREAD" --batch "$BATCH" --proof "$PROOF"
```

## 异常和停用

- `queuewake recover` 依靠文件锁检查失去监督器的任务，可能投递尚未尝试的事件。它不会重启旧计算。Unix 上监督器丢失时，原任务可能仍在运行，应独立核查。不要仅按历史 PID 杀进程。
- `failed` 表示可确认的投递前失败。修复后可用 `queuewake retry "$JOB" --codex /absolute/path/to/codex`。若状态为 `unknown`，请查看原会话，程序不会重发。
- `queuewake disable` 禁止新任务，抑制未发送的通知。已运行的任务继续执行，正在投递的批次可能完成。`queuewake enable` 恢复接受新任务，已抑制的事件不补发。
- 卸载或回滚前先停用，等任务与投递结束，或显式取消任务。私下备份整个静止的状态目录，再移除可执行文件或换回兼容版本。保留账本有助于排重。不要直接从过期备份重发事件。限制与实测情况见[设计说明](design.md)和[验证记录](verification.md)。
