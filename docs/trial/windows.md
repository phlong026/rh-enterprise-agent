# Windows x64 本机试用

## 安装

安装器会按 [Microsoft WebView2 运行时检测说明](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution) 核对计算机和当前用户的运行时版本。若两处都没有可用版本，安装会在写入目标目录前停止，设备不会自动下载组件。

从本项目已通过构建和安装验收的 CI 作业取得 `Ronghe-Trial-windows-x64.zip` 和对应 SHA-256。请核对下载来源和可信渠道中的摘要。随包清单用于检查完整性，不能替代可信数字签名。

1. 准备 64 位 Windows、Windows PowerShell 5.1 和已安装的 Microsoft Edge WebView2 运行时。不需要另行安装 Node.js。当前 ZIP 未做商业代码签名，脚本遵守系统执行策略。若组织策略禁止运行，需经管理员审核和批准部署，安装脚本不修改设备策略。
2. 在文件资源管理器中把 ZIP **全部解压**到短路径，双击 `Install.cmd`。默认安装到当前用户的 `%LOCALAPPDATA%\Programs\Ronghe Enterprise Agent Trial`，并在当前用户的开始菜单添加“荣赫企业 Agent 试用版”。不需要管理员权限。
3. 从开始菜单或安装目录的 `enterprise-agent.exe` 启动。先用包内合成样例试用收款核对、工程周报和会议纪要。本机规则不依赖外接模型。[企业配对和模型网关](enterprise.md)需要另行配置，本包不含模型权重、管理员凭证或数据库服务。

也可在解压目录打开命令提示符进行静默并行试装。指定本机固定磁盘上的全新或空目录，路径含空格时加双引号。

```bat
Install.cmd -Silent -InstallDir "%LOCALAPPDATA%\Programs\Ronghe Trial Next" -NoShortcut
```

`-Silent` 关闭交互提示，`-NoShortcut` 阻止创建开始菜单快捷方式。安装目录始终包含卸载入口。默认和静默安装都拒绝覆盖非空目录、其他安装或已有同名快捷方式。遇到路径过长、重解析点、清单异常或摘要不匹配时停止安装。

如果看到“缺少或无法读取安装包组件”，请按提示中的相对文件名检查解压目录。比如 `runtime/node.exe` 是随包运行时，`runtime/agent-host.mjs` 是办公工具。安装器会在创建目标目录和快捷方式前停止，不会联网下载或改用系统 Node。请核对原始 ZIP 的摘要，将整个包重新解压到新的本机目录，确认组件可读后重试。如果组件受设备管理策略限制，请交由管理员核对。

## 更新、回退和卸载

先关闭应用，冷备份本机工作目录。不同版本共用当前用户的应用数据，首次启动新版本可能升级数据库。将新版本装入新空目录并保留旧安装，使用 `-NoShortcut` 避免争用原始快捷方式。先通过 `enterprise-agent.exe --trial-clean-session` 使用临时独立数据验收。若需回退，先退出新版本，保留最新工作区，核对旧版本支持的数据格式，必要时在独立副本恢复经验证的兼容备份。禁止直接用旧库覆盖新成果。

卸载时退出程序，在**已安装目录**双击“卸载荣赫企业 Agent”并输入 Y。静默卸载时请从安装目录外的 PowerShell 运行 `powershell.exe -NoProfile -File "安装目录\Uninstall-Trial.ps1" -Silent`，把安装目录替换为实际绝对路径。卸载会核对产品标识、安装路径、安装清单和文件摘要。只移除与安装时一致的程序文件和本安装创建的未改动快捷方式。工作区、另存成果、后加文件和修改过的程序文件会保留。若安装记录缺失或变更，卸载会停止，请保留现场进行人工核对。

## 构建和验收

在 CI 的 Windows x64 节点先构建桌面前端和 Rust release。准备 `apps\desktop\src-tauri\target\release\enterprise-agent.exe` 及同级 `runtime`，包含 `node.exe`、`LICENSE`、`agent-host.mjs`、`manifest.json` 和完整的 `samples`。节点使用已有 Windows PowerShell、.NET ZIP 与系统快捷方式组件，脚本不下载打包工具，不写入系统注册表。

在仓库根目录执行以下命令。使用独立的空输出目录以保留已有构建及报告。

```powershell
& .\scripts\windows\Build-Trial.ps1 -SourceDir .\apps\desktop\src-tauri\target\release -OutputZip .\dist\Ronghe-Trial-windows-x64.zip
& .\scripts\windows\Test-Trial.ps1 -ZipPath .\dist\Ronghe-Trial-windows-x64.zip
```

- [构建脚本](../../scripts/windows/Build-Trial.ps1)校验主程序和运行时的 x64 文件头，打包指定文件及合成样例，生成文件清单、ZIP 和相邻的 `.zip.sha256`。
- [Windows 验收脚本](../../scripts/windows/Test-Trial.ps1)使用带中文及空格的独立临时目录。先验证非空目录拒绝、安装和重复安装保护，再运行**安装后的可执行文件**并传入 `--trial-smoke`。在 GitHub Actions 环境中还校验当前用户的开始菜单快捷方式。脚本要求进程成功退出、报告显示 Windows x64、三类成果各一份、六个异常样例拦截，并逐个复算工作目录下 XLSX、PPTX 和 DOCX 的 SHA-256。
- CI 在卸载前还会对接[同次构建的企业包](installed-enterprise.md)，独立生成 `installed-enterprise.json`。卸载入口用系统的 Unicode 快捷方式直接指向 Windows PowerShell，工作目录在安装目录外。脚本回读并严格核对可执行文件、工作目录和参数，然后在相同参数上附加 `-Silent` 验证。
- 脚本还验证卸载后改动的文件、新增资料和业务成果均保留，清洁安装可完整卸载，缺损安装源会被拒绝。全程成功才把应用原始报告复制到 ZIP 所在目录的 `report.json`。验收命令使用独立的合成资料，不覆盖当前用户真实工作区。
- AC41B 缺件验收只在临时解压副本里分别移走 `runtime/node.exe` 和 `runtime/agent-host.mjs`，保留清单。每次都核对中文提示和组件相对名、`Install.cmd` 失败退出码、目标目录未创建及组件未被自动补写。每项结束后恢复原件并复算 SHA-256，再继续正常试装。篡改 `LICENSE` 的摘要失败检查独立保留。
- 运行 `node --test scripts/windows/scripts.test.mjs scripts/windows/preflight.test.mjs` 可检查入口、编码及安装顺序。[缺件测试](../../scripts/windows/preflight.test.mjs)在 Windows 上还会运行两组合成安装源，非 Windows 节点跳过这些实际安装用例。实际交付以对应提交的 Windows CI 状态和上传制品为准。WebView2 图形交互、真实企业设备安全策略、长时间运行及打印效果仍需设备试用。

## 安装后模型协议对照

Windows CI 使用试装目录内的 Node 运行 [独立观察器](../../scripts/probe-local-model/installed.mjs)。临时服务先独占 127.0.0.1 的 18638 端口，再以 `--trial-ui-model` 打开一份隔离的已安装界面。如果端口已被其他程序使用，验收立即中止。观察器仅对三种合成材料分别接受一次规划、一次复核。返回的计数各不相同，须与相应界面回执逐笔吻合。证据文件 `ui-loopback-fixture.json` 中的 `real_model` 固定为 false。这一项能验证安装后的请求内容和交互，不能说明 Windows 上已有模型或模型推理质量。真实回环试验另见[本机模型复验](local-model-test.md)。
