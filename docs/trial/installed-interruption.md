# AC02B 安装版办公子进程中断复验

检查一个已经开始读取合成表格的办公子进程，在工具结果交付前被终止后，宿主能否明确显示中断、拒绝重放，并回收整个试验进程组。这项检查在桌面窗口创建前运行。中断提示显示在命令行和报告里，图形界面的员工操作需另行验收。

## 运行

从与安装包配套的源代码根目录执行[安装观察器](../../scripts/check-installed/interruption.py)。使用已有 Python 3.9 或更新版本，无需额外依赖。输入必须指向当前构建的已安装程序。报告须放在安装目录外，父目录已经存在，文件名尚未使用。不要直接对旧版客户端传入新增开关。

Windows PowerShell 使用以下命令。

```powershell
$install = Join-Path $env:LOCALAPPDATA 'Programs\Ronghe Enterprise Agent Trial'
python -B scripts/check-installed/interruption.py (Join-Path $install 'enterprise-agent.exe') dist/interruption.json
```

macOS 可使用系统提供的进程级禁网。

```sh
python3 -B scripts/check-installed/interruption.py "/Applications/荣赫企业Agent.app/Contents/MacOS/enterprise-agent" "dist/interruption.json" --deny-network
```

`--deny-network` 要求本机有可用的 `/usr/bin/sandbox-exec`。不满足条件时检查失败。该参数只限制本轮进程，报告中的 `network_requests` 保持为空，不代替断网抓包。

## 验收过程

1. 观察器按[安装审核脚本](../../scripts/check-installed/check_installed.py)核对运行时清单和各文件摘要。Windows 另核对安装目录及回执。随包 `agent-host.mjs` 和样例 A 的流水表必须与当前源码一致。观察器只在新建的临时目录运行安装副本，使用空的程序搜索目录和单独的主目录、应用数据及临时目录。
2. 安装副本只接收 `--trial-interruption`。它核对随包 Node、办公脚本和 CSV，排他创建本次目录，给[办公子进程](../../packages/agent-host/agent-host.mjs)发送固定表头检查请求。只有专用验收模式才会在读完样例、返回表头前发出第 1 条开始事件并等待。普通业务工具仍直接处理。
3. [宿主](../../apps/desktop/src-tauri/src/sidecar/interruption.rs)核对请求号、工具名、事件序号和读取字节数，确认子进程仍在运行，再通过它自己持有的子进程句柄取消、终止并等待退出。若提前返回结果、缺少开始事件、重复发送事件、自然退出或超时自退，检查均失败。握手限时 10 秒，开始事件限时 8 秒，专用工具等待超过 15 秒自行失败。观察器对整次运行限时 60 秒。
4. 同一会话分别尝试重放原请求和发起新请求，两者都必须在写入管道前返回中断。检查工作目录只能留有原始合成 CSV，内容必须不变。正常完成后清理临时目录，并再次核对原安装。
5. [进程观察器](../../scripts/check-installed/supervisor.py)在 macOS 检查独立进程组为空。在 Windows 只读取本次专用作业的进程号，打开只读查询句柄后再核对所属作业与完整映像位置。必须恰好有一个随包 `runtime/node.exe`，其进程号须与宿主回执一致。若系统另外启动 `%SystemRoot%\System32\conhost.exe`，仅准许单独核实的一个控制台进程。累计数量必须与逐项观测相符，未知进程、遗漏、重复启动或活动进程未归零均拒绝。不会记录本机路径或根据报告里的进程号关闭其他进程。

## 读取证据

成功时退出码为 0，命令行显示“本机工具执行中断，未重试”。报告需要同时满足以下条件。

| 字段 | 预期 |
| --- | --- |
| `passed`、`synthetic`、`source_unchanged`、`tree_empty` | 均为 `true` |
| `host.status`、`host.message` | `interrupted` 和明确的中文中断提示 |
| `host.start_events`、`host.spawn_count` | 均为 1 |
| `host.replay_blocked`、`host.writes` | `true`、0 份业务成果 |
| `host.pid`、`host.child_pid` | 两个不同的正整数 |
| `observed_node` | Windows 作业内按映像位置观测到的唯一 Node 进程号，应与 `host.child_pid` 相同 |
| `processes`、`system_console` | Windows 为 2 个进程。若另观测到系统控制台则合计为 3。macOS 只核对本组退出，以上两项及 `observed_node` 均为空 |

报告还保留程序、办公脚本、合成输入和原始验收记录的 SHA-256，不保存用户路径、样例正文或子进程日志。该场景不触发真实模型、发布或业务文件另存。写入完成但回执缺失的恢复另见[离线安装与发布中断复验](offline-test.md)。

## 开发回归

```sh
python3 -B -m unittest discover -s scripts/check-installed -p test_interruption.py -v
node --test packages/agent-host/test/agent-host.test.mjs scripts/build-trial.test.mjs
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib -- sidecar:: trial::runtime:: trial::install_tests::
```

Python 回归使用隔离临时文件和模拟安装进程。Node 和 Rust 回归直接启动本轮开发测试的办公子进程。对应平台的安装版通过结论须来自实际安装副本生成的报告。
