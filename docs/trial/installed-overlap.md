# 安装版双任务与停止验收

这项可单独运行的 T07、T20 试验检查一件事。周报还在等待规划时，同一窗口能否提交并查看对账，随后仅停止周报，保留原来的对账草稿。全程使用内置技能与随包合成材料，观察器不连接模型或企业服务。

## 运行

从仓库根目录运行[观察器](../../scripts/probe-local-model/overlap.mjs)，使用与当前源码配套、已安装且保留随包运行时的客户端。需要系统允许启动 WebView 的桌面会话。报告父目录须已存在，文件名须全新。与[本机模型试验](local-model-test.md)及六次模型协议对照分开运行，它们都可能使用 `127.0.0.1:18638`。端口被占用时直接退出，不向原有服务发请求，不自动停用其他程序。

Windows PowerShell 可使用随客户端安装的 Node。

```powershell
$install = Join-Path $env:LOCALAPPDATA 'Programs\Ronghe Enterprise Agent Trial'
& (Join-Path $install 'runtime\node.exe') .\scripts\probe-local-model\overlap.mjs --fixture (Join-Path $install 'enterprise-agent.exe') .\dist\ui-overlap-fixture.json
```

macOS 使用已有的 Node.js 24。

```sh
node scripts/probe-local-model/overlap.mjs --fixture "/Applications/荣赫企业Agent.app/Contents/MacOS/enterprise-agent" "dist/ui-overlap-fixture.json"
```

观察器先独占固定回环地址，再以唯一参数 `--trial-ui-overlap` 启动已安装程序。程序沿用隐藏的临时 WebView，使用全新临时目录、独立用户目录和空的程序搜索目录。桌面参数不接收端口、输入文件、账号、外部脚本或预期结果。直接运行该参数缺少本次观察器标记，会在启用模型前失败。

## 验收过程

1. [界面自检](../../apps/desktop/src/desktopCheck.ts)从设置确认默认端口，再选“项目周报”并单独开启本机模型。观察器校验固定请求，只接收一次周报规划，合成输入是零份文档、两张图片和一份表格。连接保持等待，不返回规划。
2. 主面板显示“处理中”、等待模型核对处理方案及 0 / 3 步。回到“新任务”选择“收款对账”，确认本机模型处于关闭状态，提交第二单。预览显示净差 −80.00 元和差异明细。
3. “今日任务”里周报在“处理中”，对账在“待确认”，“已完成”为空。重新打开周报，点击“停止任务”。[宿主](../../apps/desktop/src-tauri/src/trial/ui_check/overlap.rs)在第二次确认前核验两单同时存在，并记住对账草稿的摘要。
4. 点击“确认停止并保留历史”。周报显示“已取消”。从今日任务重开对账，等待观察器确认第一单主动断开，再回首页重开对账。两次都须为同一任务的第 1 版待确认草稿。中断后收到额外请求、超时或程序退出造成的连接关闭，均不能通过。

宿主复读随包材料、SQLite 中的提交顺序和草稿字节。需要同时满足两单、一个草稿、零发布意图、成果目录为空，且停止前后的对账记录和字节摘要保持一致。观察器最长等待主动断开 75 秒，安装进程最长运行 150 秒。

## 阅读报告

成功退出码为 0，报告由观察器独占新建。检查以下字段。

| 字段 | 应有结果 |
| --- | --- |
| `test`、`real_model` | `installed_overlap_fixture`、`false` |
| `confirmed_requests`、`requests`、`client_cancelled` | `1`、`["weekly.plan"]`、`true` |
| `host_report.source`、`host_report.scenario`、`host_report.verified` | `packaged_webview`、`overlap`、`true` |
| `host_report.tasks`、`drafts`、`publications` | 2、1、0 |
| `host_report.weekly` | 已取消，版本 0，完成 0 / 3 步 |
| `host_report.recon` | 待确认，版本 1，完成 3 步，净差 −8000 分，`unchanged` 为 `true` |

失败时不覆盖已有报告。阶段 450 检查观察器和端口，451 和 452 分别开始周报与对账。461 至 463 以及 471 至 473 依次核对技能目录就绪、选择样例与载入材料。464 至 467 检查模型开关、周报提交和等待进度。474 至 475 检查第二单的模型开关和对账预览。453 检查分组及停止前快照，454 检查停止与重开，455 检查连接关闭后的对账状态。若没有阶段号，先检查可执行文件、试装版本、运行环境和报告路径。

## 开发回归

```sh
node --test scripts/probe-local-model/overlap.test.mjs
(cd apps/desktop && node_modules/.bin/vitest run src/desktopCheck.overlap.test.tsx)
cargo test --offline --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --lib trial::ui_check
```

这些测试使用模拟进程、模拟界面通信与临时 SQLite 记录，不启动真实桌面。它们只能验证检查程序和应用组件。安装验收需另取对应构建的安装版报告。真实模型的可用性和质量需另行验证。
