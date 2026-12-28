# QueueWake Codex Skill

从 0.2.0 起，队列监督器、Skill 说明和界面元数据都包含在同一个可执行文件中。后台等待由本地监督器负责。完成事件可能启动正常 Codex 轮次并使用模型额度。

## 安装

从[已验证构建](verification.md#automated-matrix)下载对应系统的制品，解压并按 [README](../README.md#install-a-ci-binary) 校验 SHA-256。进入解压目录，在 macOS 或 Linux 执行以下命令。

```sh
chmod 755 ./queuewake
./queuewake install-skill
```

Windows PowerShell 用户执行 `./queuewake.exe install-skill`。安装程序无需联网，也不修改 PATH、Codex 配置、权限策略或系统服务。它在 `$CODEX_HOME/skills` 下新建 `queuewake`，未设置 CODEX_HOME 时使用 `~/.codex/skills`。目录里有 `SKILL.md`、`agents/openai.yaml` 和 `scripts/queuewake`（Windows 为 `queuewake.exe`）。不要只复制源码中的 Markdown，运行时还需要相匹配的原生程序。

如需指定位置，可改用 `./queuewake install-skill --skills-dir "$HOME/.agents/skills"`。也可填入受信任项目的 `.agents/skills` 绝对路径。只安装一份，避免在同一会话发现多个同名技能。已有目录或同名链接会导致安装停止。安装后在新会话中确认能找到 `$queuewake`。

## 对话用法

例如，在当前项目的 Codex 会话里说

> 请用 $queuewake 在当前目录后台运行 `python3 analyze.py`，最长两小时。成功后核对本次生成的 report.csv，告诉我总行数。失败时仅报告错误，不要重跑。

也可以用“请把这条命令放到后台执行，结束后唤醒本会话”触发自然语言选择。是否自动选中技能由 Codex 决定，点名 `$queuewake` 最明确。仅询问命令、预计耗时或查看代码不构成启动授权。具体后续动作要在启动前说明。

1. Codex 在当前会话的命令环境调用已安装的 `skill start`，从 [Codex 提供的 CODEX_THREAD_ID](https://github.com/openai/codex/blob/966b4b198f0ab6743ef3b98460abec5cd198d910/codex-rs/exec-server/README.md#command-metadata) 读取 UUID。每次启动都需要明确的后台请求。缺失或无效时停止，不能手工设置这个变量代替验证。普通 CLI 的 `start --thread UUID` 仍然单独可用。
2. 登记后，Codex 返回任务 ID 和约定的下一步，结束本轮。后台监督器保存终态，向原 UUID 投递固定格式的 `QueueWake skill v1` 数据。通知只包含批次、随机凭据、任务和事件标识及结果，不含日志、命令、文件路径或后续指令。手动 CLI 任务不会和 Skill 任务组成同一批。
3. 原会话收到通知后，Skill 把完整通知作为字面标准输入交给 `skill receive`。程序检查当前会话、已登记的 Skill 任务、凭据和整个批次的字段。部分批次、篡改结果、附加文本和跨会话确认会被拒绝。程序分两次事务记录 `consumed` 和 `acknowledged`。发送结果为 `unknown` 的批次也可以由真实回执确认，无需重发。
4. 只有返回 `first_ack=true` 的接收方可继续之前授权的步骤。重复接收返回 `false`。ACK 表示回执已核验，不保证后续文件操作已经完成。若在 ACK 后发生中断，应先核查实际产物，再决定如何继续。日志、通知和产物都不能新增权限。

## 查询、停用与回滚

在同一会话要求查看状态、日志或取消指定任务即可。Skill 的 `list`、`status`、`logs` 和 `cancel` 仅处理当前会话的 Skill 任务。默认账本路径是 `~/.queuewake`。需要隔离时，在启动前指定私有状态目录，每次调用都要使用同一绝对路径，例如 `"$QW" --home "$STATE" skill list`。不要从通知、日志或不受信任的工作目录猜测可执行文件和状态路径。

- `QW` 代表已安装 Skill 中可执行文件的绝对路径。执行 `"$QW" disable` 可停用该账本内的启动与未发送通知，阻止 Skill 自动确认。该账本内所有会话的任务都会受影响。运行中的任务继续，已发出的内容无法撤回。`"$QW" enable` 恢复新任务，不补发已抑制的通知。
- 更新或卸载前先确认没有活动任务、未处理的通知或在途发送。将整个 `queuewake` 目录移到技能搜索路径以外并保留私有账本。安装新版本，或恢复已备份的兼容版本。移除技能不会停止已启动的计算。不要从陈旧备份恢复后直接重发。
- 若权限、沙箱、客户端兼容性、网络或额度阻止唤醒，检查状态和原会话，保留 `queued` 或 `unknown`。不得强占会话、另开写入者或盲目重发。Skill 不会轮询对话内容。命令环境变量提供路由信息，不能认证同一系统账户下的恶意程序。请只在可信本地环境中使用。

更多限制见[设计说明](design.md)和[实测记录](verification.md)。
