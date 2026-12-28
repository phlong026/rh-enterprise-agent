# 安装副本中的技能升级与回退复验

这项检查只使用随包的项目周报和缺少依赖示例，覆盖 T08、T11、T13、T14 和 T16 的部分安装验收。它会从已安装程序所在的完整目录复制经过清单核对的程序、运行时与样例，启动两个独立进程。整个过程使用新建的临时个人工作区，不进入员工已有的任务库。

## 运行

从仓库根目录使用 Python 3.9 或更高版本。第一个参数是**包含本次自检入口的试用版可执行文件**，第二个参数是安装目录外尚不存在的 JSON 报告。报告的父目录需已存在。请保留完整的安装结构。

macOS 上将应用路径替换为实际安装路径。此命令要求系统提供进程级禁网，无法启用时会失败。

```sh
python3 -B scripts/check-installed/skill_lifecycle.py "/Applications/荣赫企业Agent.app/Contents/MacOS/enterprise-agent" "./skill-lifecycle-mac.json" --deny-network
```

Windows PowerShell 中将程序路径替换为实际安装路径。程序不依赖全局 Node。Windows 这条命令没有施加进程级禁网。

```powershell
python -B scripts/check-installed/skill_lifecycle.py "$env:LOCALAPPDATA\Programs\Ronghe Enterprise Agent Trial\enterprise-agent.exe" ".\skill-lifecycle-win.json"
```

两次启动的 PATH 都指向空目录，用户目录、应用数据和临时目录都指向本次合成环境。脚本核对进程退出状态、残留子进程和安装文件摘要。macOS 使用独立进程组，Windows 使用作业对象。此项不需要启动模型、企业服务、图形窗口或 Office。

## 如何验收

| 阶段 | 可核对的行为 |
| --- | --- |
| 首次启动 | 从 `weekly-v1/SKILL.md` 安装同一份个人周报两次。只保留一个版本，生效前既不能调用，也不进入匹配结果。 |
| 固定和生效 | 明确启用并固定 1.0.0。与内置周报同名时，匹配清单同时标注来源冲突。第 5 页标题为「现场复核」，进度偏差阈值为 3 个百分点。 |
| 重新打开 | 第二个进程核对首次进程号、报告摘要、同一份合成数据库与原件。固定状态和装载回执仍有效。重复导入不新增版本。 |
| 根许可待确认 | 只将周报合成副本的根许可改成「待确认」。预检和直接安装均应拒绝，保持原有版本、回执和文件。复验报告须有 `placeholder_license_rejected` 且值为 `true`。 |
| 缺少依赖 | `needs-adaptation.zip` 在预检和安装时都应明确报告缺少专用宿主。原版本仍可调用。 |
| 升级 | 导入 `weekly-v2.zip` 后，在明确生效前仍用旧版本。启用后匹配 2.0.0，第 5 页改为「纠偏安排」，阈值为 5 个百分点。按原快照仍可解析 1.0.0 及其步骤。 |
| 回退 | 未确认的回退请求被拒绝，2.0.0 继续生效。明确回退后 1.0.0 取得新回执，2.0.0 保留为历史版本。 |

脚本从同一临时目录中先后读取 `report.json` 和 `recheck.json`，分别从 SQLite 只读核对版本、固定状态与装载回执，并用随包原件复算技能摘要。成功后输出报告中的 `passed` 为 `true`，`first.active` 与 `recheck.restored` 相同，`recheck.upgraded`、`recheck.rollback` 的回执摘要分别不同。汇总报告不包含原始装载令牌、绝对路径、完整业务正文或子进程日志。脚本退出时清理自己的临时目录。

初次检查使用 `--trial-skill-check`。第二次使用 `--trial-skill-recheck=<初次进程号>` 和由脚本提供的首份报告摘要 `RH_TRIAL_SKILL_SHA256`。两次调用只接受固定随包样例，目标目录固定为临时目录下的 `Ronghe-Skill-Check-<初次进程号>`。检查失败时先核对版本及安装文件，再用新的报告名从头运行。不要编辑、迁移或覆盖已有的用户数据库。

## 证据范围

本项核对技能解析、实际版本/回执和工作流步骤。业务成果生成、真实用户操作、企业岗位限制及网络抓包需要另行验收。即使使用 macOS 禁网策略，`network_requests` 仍为 `null`，因为脚本没有测量请求次数。其他安装试验见[离线验收范围](offline-test.md)。

开发复测可运行以下命令。Rust 测试覆盖两次真实测试进程、错误的进程号、替换数据库和无效目录。Python 测试使用模拟进程和合成 SQLite，覆盖报告与原件不符、重复回执、额外字段及安装目录保护。

```sh
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib skill_runtime::lifecycle::
python3 -B -m unittest discover -s scripts/check-installed -p 'test_skill_lifecycle.py'
```
