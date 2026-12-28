# 安装版离线验收

[验收脚本](../../scripts/check-installed/check_installed.py)用于检查已构建的 Mac 应用和已安装的 Windows x64 试用版。它运行安装包里的 `--trial-smoke`，并在首个进程退出后启动第二个进程核对同一工作区的历史成果。全程只使用随包合成资料，不打开桌面界面，不启动模型，不接触企业服务或业务工作区。

## 准备

- 在测试机上使用现成的 Python 3.9 或更高版本，仅用标准库。Python 供验收人员运行脚本，普通员工使用应用无须 Python。无需安装全局 Node。
- 确定应用来源可信，并事先核对分发摘要。随包清单可检查一致性，不能单独证明发行人身份。
- 在仓库根目录运行下文命令，也可把整个 [check-installed 目录](../../scripts/check-installed)放到验收机上，按实际位置调整命令中的脚本路径。临时目录需能存放约三个副本。请保留原始包，脚本只复制指定程序、清单、运行时与样例，不复制用户额外放入安装目录的文件。
- `--out` 可指定安装目录外的**新目录**。上级目录需存在，已有结果不会被覆盖。省略时工具会打印新建的临时证据目录，长期留证请另行归档。

## Mac

在支持 `/usr/bin/sandbox-exec` 的 macOS 上运行下列命令。也可将应用路径换成已经安装到「应用程序」的副本。

```sh
python3 -B scripts/check-installed/check_installed.py \
  "apps/desktop/src-tauri/target/release/bundle/macos/荣赫企业Agent.app" \
  --deny-network --require-workflow
```

`--deny-network` 使用 macOS 本机提供的进程沙箱，规则为 `(version 1)(allow default)(deny network*)`。限制只施加于本次被测程序及其子进程。工具不更改防火墙、代理或网络接口。此系统工具已弃用，若不可用或当前环境不允许施加沙箱，该次验收失败。请改用已完成断网隔离的测试机另行验收。去掉该参数的结果只能证明无全局 Node 路径依赖，需另存环境隔离证据。

## Windows x64

先按 [Windows 安装说明](windows.md) 安装。输入包含 `enterprise-agent.exe`、`trial-install.json`、`trial-files.json` 和 `runtime` 的安装目录。脚本先校验安装回执指向的目录、清单摘要和实际程序文件。以下 PowerShell 示例使用默认路径。

```powershell
$installed = Join-Path $env:LOCALAPPDATA 'Programs\Ronghe Enterprise Agent Trial'
python -B scripts/check-installed/check_installed.py $installed --require-workflow
if ($LASTEXITCODE -ne 0) { throw '安装版验收未通过' }
```

Windows 以挂起状态直接创建被测程序，加入独立的系统 Job Object 后才运行。统计范围仅含程序及其子进程，不含外层 Python 和控制台。若设备策略阻止加入独立作业，该次检查失败。Windows 版本无进程级禁网选项，请在企业已隔离的测试机上运行并附上设备网络证据。安装、重复安装、快捷方式、卸载保护和损坏安装源另由 [Windows 安装脚本测试](../../scripts/windows/Test-Trial.ps1) 覆盖。

## 通过条件

脚本仅接受每次新建的临时工作目录。每次都把 `PATH` 指向空目录，将主目录、应用数据目录和临时目录变量绑定到本次工作区。第一次运行结束后，第二个进程沿用原有目录和同一安装副本，只读核对刚才的三份回执。第三个进程用全新工作区重新生成，随后在两个额外副本中分别省略一个运行时文件。每个进程限时 180 秒。

| 检查 | 成功标准 |
| --- | --- |
| 两次独立启动 | 两次退出码均为 0。各自的报告目录与实际进程号一致。平台、架构、三份成果、六条异常明细全部符合预期，模型字段为空 |
| 异常对账 | B 只生成待复核草稿，净差留空。E1–E5 在生成草稿前逐一阻断并定位行列。六项都不能定稿，没有任何发布意图或回执 |
| 同目录重启 | 初次进程已退出。独立进程从原库读取三份已确认的意图，核对任务号、版本、请求号、技能版本和摘要、草稿、原件、成果及回执。复核前后报告、数据库和成果的内容摘要、文件标识与修改时间均相同 |
| 收款核对 | XLSX 的差额合计公式与缓存值对应，合计净差为负 80 元 |
| 项目周报 | PPTX 共有六页、两张 PNG 现场图片。完成率 74%，较计划落后 5 个百分点。严格模式还检查第 5 页的“现场复核”标题 |
| 会议纪要 | DOCX 包含两项行动、责任人小林、截止日 2026-12-29、缺失信息的待补标记 |
| 技能与回执 | 从原始 SKILL.md 复算个人技能标识和整包摘要。三类任务分别具备 7、8、5 个步骤回执，均有 2 条已确认的审核事项。安装自检自动按测试流程确认，员工实际试用仍需人工核对 |
| 文件验证 | 逐文件比对 SHA-256，检查 ZIP 完整性、XML 可解析性、固定文件名和独立的成果回执。原件和副本内的 19 份合成资料均须保持原始摘要 |
| 两项缺件 | 两个新副本分别缺少 Node 和办公宿主。退出码均应为 2，缺件不得被补齐，不得生成成功报告。能读取标准错误时必须出现对应的运行时缺件提示 |
| 进程退出 | Mac 的专用进程组为空，Windows 的专用作业活动进程数为 0。完整运行需观察到应用及子进程，同目录重启只允许应用一个进程 |

本轮验收应保留 `--require-workflow`，强制要求三种工作流及同目录重启记录。仅在对照早期版本时可省略它。三类声明均未包含工作流时，工具按兼容模式校验基础成果和旧版个人周报。若部分缺失则拒绝。缺少任务号时跳过同目录重启，`restart` 为 `null`，不能列为重启通过。两种模式均要求异常明细，只有异常总数的旧报告不能通过本轮验收。

## 异常样例逐项核对（AC30A）

每份 `report.json` 的 `negative_cases` 取自实际验证通过的 `negative_evidence` 长度。脚本依据[固定样例](../../samples/README.md)独立核对下表，要求六项按顺序各出现一次。每项的 `can_finalize` 必须是布尔值 `false`，`publish_intents` 必须是整数 `0`。

| 样例 | 任务状态 | 应核对的内容 |
| --- | --- | --- |
| B | `review` | `needs_review` 为真，`group_status` 为 `needs_review`，流水第 3、5 行与台账第 3 行属于同一待复核组。`net_difference_cents` 必须存在且为 `null`，不得填 0 |
| E1 缺表头 | `failed` | 金额，第 1 行 |
| E2 混合币种 | `failed` | 币种，第 3 行 |
| E3 空单据号 | `failed` | 单据号，第 2 行 |
| E4 金额精度错误 | `failed` | 金额，第 2 行 |
| E5 无效日期 | `failed` | 日期，第 2 行 |

[安装自检与重启复核](../../apps/desktop/src-tauri/src/trial/jobs/negative.rs)从合成库重读任务、草稿数量和发布意图，核对随包原件、B 的三条待复核明细及各异常表格的具体错误。报告只保留样例代号、状态、行列定位和检查结果。表格原文、单据号、金额、文件路径及错误全文不写进异常明细。脚本会拒绝缺项、重复、顺序错误、额外字段或用数字替代布尔值的记录。

## 如何核对旧回执

[只读复核入口](../../apps/desktop/src-tauri/src/trial/jobs/restart.rs)只接受 `--trial-recheck=<首次进程号>`，数字必须是规范的正整数。脚本同时以环境变量 `RH_TRIAL_REPORT_SHA256` 提供首次报告的 SHA-256。只从独立临时目录下固定的 `Ronghe-Trial-Check-<首次进程号>` 读取报告、本产品合成任务库和三个约定文件。拒绝链接、未完成的数据库日志和报告不匹配。复核通过 SQLite 只读模式读取已关闭的数据库，不调用任务生成、模型或回执补写入口。

发布中断另由 [Rust 进程测试](../../apps/desktop/src-tauri/src/trial/jobs/restart/interrupt.rs)覆盖。测试父进程等待 XLSX、PPTX 和 DOCX 各自写完，在回执提交前终止对应测试子进程。重新打开数据库，移走成果或临时换成其他内容都必须保留待查状态。恢复原文件后只补一次回执，重复查询不再次写入。中断同步点只在测试构建中存在。

[另存失败回归](../../apps/desktop/src-tauri/src/trial/jobs/tests/publication_failure.rs)在临时工作区模拟目标未生成、写完后应答丢失、失败事件写入中断三种情形。确认未产生目标且本机事务成功时，原请求归为失败，保留草稿。须重新选位置并确认。结果不明或状态记录中断时按原请求核对，未查清前不再写入。测试没有填满真实设备磁盘。

```sh
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib -- trial::jobs::restart:: trial::jobs::negative::
```

## 读取报告

- 命令退出码为 0 且 `audit.json` 中 `passed` 为 `true`、`phase` 为 `done`，表示上面的自动检查通过。失败时请保留已生成的证据，按 `phase` 和 `error` 定位，换新目录复测。
- `first/` 与 `relaunch/` 各自保留应用生成的原始 `report.json`，以及 `com.ronghe.enterprise-agent/artifacts/` 下三份经二次校验的办公文件。可逐一打开核对版式。主报告记录各份文件摘要、运行时版本、进程号、退出码、耗时和原始安装文件摘要。`matching_artifacts` 展示两次同类成果的字节是否一致。
- `restart` 记录同目录复核前后的进程号、首次报告摘要、进程跟踪信息和三组任务回执。`synthetic: true` 和 `unchanged: true` 分别表示使用合成工作区和原始数据保持不变。验收库不随报告分发。
- Mac 的 `max_rss_bytes` 来自本次被测进程的系统资源统计，单位为字节，不可用来推算桌面常驻总内存或多个子进程同时工作时的合计峰值。Windows 的 `processes` 是作业内累计启动的进程数。GUI 进程无继承的标准错误句柄，缺件时核对退出码 2 和无成功报告，`explicit_error` 为 false。
- Windows 图形子系统有时不返回标准错误。`explicit_error: false` 表示只验证了缺件退出状态、未补件和无成功报告，仍须人工检查界面提示。

## 证据边界

此检查覆盖 AC30A 及 T41、T42 的部分自动化证据。进程级禁网可以验证受限条件下是否完成任务，不记录尝试发起过多少次网络请求。`network_requests` 保持 `null`。同目录重启只验证合成工作区中的任务记录与成果，`restored_user_state` 保持 `null`。清洁机安装、中文界面首开、真实 Office 软件打开、员工操作、真实模型、许可过期与时钟异常、断网抓包及真实业务数据恢复仍需对应设备上的独立验收。脚本不会修改这些验收状态。

可单独运行[脚本回归测试](../../scripts/check-installed/test_installed.py)。测试使用临时合成文件，不需要安装包。

```sh
python3 -B -m unittest discover -s scripts/check-installed -v
```
