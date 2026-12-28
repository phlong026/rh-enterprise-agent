# 企业配套包与安装版桌面联验

使用同一次构建的[企业配套包](enterprise-kit.md)和已安装桌面程序，验证受管周报发布、停用拦截、隔离对账和离线撤权。全部身份和业务文件均为本次合成样例。企业服务只在本机回环临时端口监听。默认不启用模型，预期模型请求与预算流水均为零。只有显式传入 `--mlx` 才在在线周报中验收一次本机模型复核。

## 执行条件

- 在仓库根目录使用已有 Node.js 24，以及项目构建与验收脚本使用的 Python 3。Windows 的命令名为 `python`，macOS 为 `python3`。不下载依赖。
- 先核对试用包来源及安装记录。企业 ZIP 旁必须保留同名 `.sha256`，压缩包需与当前仓库[构建清单](../../scripts/enterprise-kit/build.py)逐文件一致。桌面路径须指向实际安装目录中的 `enterprise-agent.exe` 或 `enterprise-agent`，保留其原有资源和随包运行时。桌面程序运行前后均会重算摘要，来源仍须单独核对。
- 使用可写的验收目录保存 ZIP 和新报告。报告必须是尚不存在的 `.json` 文件。工具不会覆盖已有报告。下列命令中的安装目录和报告名应换成本次构建实际使用的位置。

Windows PowerShell 示例

```powershell
node scripts/enterprise-kit/verify-installed.mjs "dist/Ronghe-Enterprise-Kit.zip" "$env:LOCALAPPDATA\Programs\Ronghe Enterprise Agent Trial\enterprise-agent.exe" "dist/enterprise-installed-windows.json"
```

macOS 示例

```sh
node scripts/enterprise-kit/verify-installed.mjs "dist/Ronghe-Enterprise-Kit.zip" "/Applications/荣赫企业Agent.app/Contents/MacOS/enterprise-agent" "dist/enterprise-installed-macos.json" --deny-isolated
```

`--deny-isolated` 使用 macOS 现有的 `/usr/bin/sandbox-exec` 限制后面三次桌面启动的网络访问。首轮允许回环配对，配套服务本身不在此限制内。缺少该工具或平台不支持时，指定此选项会失败。未指定时报告中的 `isolated_network_denied` 为 `false`，不能据此声称操作系统已断网。Windows 的离线撤权复验会先关停本次配套服务。

## 可选的本机模型复核

只有本次验收已准备好本机 MLX 兼容服务时才使用 `--mlx`。脚本不会启动模型、拉取权重、安装依赖或改用其他地址。配套服务固定使用 `http://127.0.0.1:18638/v1/chat/completions` 及已加载的 `default_model`。该地址和模型配置只传给配套服务。桌面在线启动使用 `--trial-managed-model-check`，仅收到一次性配对信息，仍按企业策略选择 `intranet-qwen`。

macOS 下可以组合两项开关，顺序不限。请为这一轮指定独立报告。

```sh
node scripts/enterprise-kit/verify-installed.mjs "dist/Ronghe-Enterprise-Kit.zip" "/Applications/荣赫企业Agent.app/Contents/MacOS/enterprise-agent" "dist/enterprise-installed-mlx.json" --mlx --deny-isolated
```

- 只对工程周报执行一次模型复核。合成汇总为计划 79%、实际 74%。桌面应查询同一请求的回执并拒绝重做。线上步骤等待首份成果的上限由 35 秒增至 120 秒，进程上限由 90 秒增至 180 秒。其余三次隔离启动仍无模型权限。
- `online.model_review` 仅保留结算状态、企业路由、授权模型、正整数令牌用量、100 试用点、两项合成数字、16 位请求指纹和拒绝重复执行的结果。`gateway` 记录本机路由、同一指纹、一次预占和一次结算。指纹采用原请求号 SHA-256 摘要的前 16 位小写十六进制字符。
- 在线步骤和隔离处理后分别核对企业流水。整次联验只能有一笔已结算请求，剩余试用额度恰好减少 100 点，无在途预占和待核对单。试用点不产生实际付款。路由错误、指纹不一致、状态未知、重复结算或未阻止重做均会失败。报告不含模型正文、原请求号或凭据。

## 四次启动

| 步骤 | 操作和独立检查 |
| --- | --- |
| 在线工程周报 | 为工程成员的单台设备试投 `s-weekly` 1.0.0。只给这次桌面进程传一次性配对信息。收到首份周报已完成、第二次确认已准备的标记后，核对登录和实际下载记录，停用设备并验证拒绝配对，再通知桌面继续。检查跨岗位访问、撤权后确认均被拒绝。 |
| 隔离财务登记 | 另建财务成员。先通过独立进程环境提供本次服务公钥，设备生成企业、成员、设备、挑战码四字段登记。由同一个配套服务核对后明确只签发 `s-recon` 2.0.0。 |
| 隔离设备打开 | 在同一临时根目录打开签名介质，核对收款并导出工作簿。核对越岗访问和模型调用被阻止，确认这份回执与在线成果不同。 |
| 撤权与复读 | 停用财务设备并签发更高序号的撤权介质。确认企业服务正常退出，再次启动桌面，复读原回执并导入撤权介质。检查无法重放旧授权、原报告和工作簿内容、文件标识和修改时间保持不变。 |

每次桌面启动都使用独立试验目录中的空 `PATH`、临时用户目录以及相同的绝对 `TEMP`、`TMP` 和 `TMPDIR`。管理员令牌及签名口令只传给配套服务。隔离三次启动均不传在线配对信息。业务程序必须按时退出，超时会停止当前试验进程。工具在结束后清理本次临时目录，不读取或修改既有企业库。

[单独合成签发脚本](../../scripts/enterprise-kit/isolated-fixture.mjs)每次使用新的临时签名身份，适合验证固定协议样例。它不能替已固定其他公钥的桌面设备签发授权。实际联验使用同一实例先交付公钥、后验证设备登记，详见[离线介质说明](offline-media-server.md)。

## 证据与失败处理

成功时退出码为 0，并生成一份独立 JSON 报告。报告含平台、架构、Node.js 版本、时间、ZIP 和程序摘要、企业签名身份摘要、两份成果与回执摘要、技能版本、授权检查和撤权结果。没有原始回执、公钥、令牌、挑战码、正文、用户绝对路径或数据库。退出码非 0 时请先核对构建版本、运行时、临时目录权限和错误阶段，再使用全新的输出路径复验。

- 每份成果重新计算 SHA-256，回执须为 `receipt-` 加 64 位小写十六进制字符。未知报告字段、错误版本、跨岗位或撤权检查失败、模型请求次数与模式不符都会阻止交付。
- 调用[既有 Office 验收器](../../scripts/check-installed/check_installed.py)独立核对压缩包、CRC、XML 和业务样例。工程周报必须有六页、两张现场图片、74% 完成率和负 5 个百分点偏差。对账表必须包含净差合计、求和公式和 -80.00。
- 服务器仅启动本次 ZIP 中的入口。请勿将管理令牌、测试口令、配对内容或原始控制台输出附到验收报告。报告不能证明生产授权、真实岗位数据、外网封闭、真实模型效果或用户手工验收。

以下命令只检查[编排程序](../../scripts/enterprise-kit/verify-installed.mjs)和协议。测试使用真实企业 ZIP、独立临时服务及模拟桌面进程。模型账本测试仅使用进程内合成响应，不连接 MLX 端口。测试不能代替上述安装版联验。

```sh
node --test scripts/enterprise-kit/verify-installed.test.mjs
```
