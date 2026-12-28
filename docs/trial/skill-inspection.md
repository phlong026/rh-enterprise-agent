# 技能风险扫描与恢复验收

对应 T15、AC15A、AC15B、V2-06 和 V2-07。以下操作只使用本机临时目录、合成身份和仓库样例。

## 试用时怎样处理隔离

1. 打开「本地技能」，点「检查扫描器」或「重新检查」。健康检查只说明扫描线程能响应，不会给技能授权。
2. 正常情况下，先预检个人 ZIP 或独立的 `SKILL.md`，核对来源、版本、文件、权限和工作流后「确认安装」。再点「申请生效」并确认。企业技能须在获准的岗位下同步。
3. 扫描器不可用时，个人包只有通过静态格式检查才能「仅保存待审」。隔离副本没有生效回执，不能选用。企业同步无法完成核验时保留原目录。一次升级隔离不会自动替换旧版。停机期间直接运行的版本也会被隔离。
4. 重启客户端，确认扫描器可用。在「已隔离」版本上点「重新核验」，核对版本并「确认重新核验」。这会重新读取原包、核对授权并申请新的生效回执。已有任务绑定的失效回执不能继续沿用。若权限变更，先联系管理员核对岗位、工具和租期，再同步企业目录。
5. 已安装的文件若被替换，或技能包包含受限脚本、活动标签、外部图片声明，即使签名有效也无法通过。重新提供合规原包。已隔离的版本无法通过重复上传同一摘要自动恢复。

## 核验范围

- 客户端启动时创建应用内独立线程 `rh-skill-inspection`。无界面自检在首次使用时初始化。线程只接收所选包字节和策略快照，使用随程序编译的只读规则。它没有执行命令、访问网络或启动外部扫描服务的接口。此处仅检查支持的技能格式，不提供通用杀毒能力。
- 在个人安装、企业同步、申请生效、任务匹配和实际调用时分别检查。周报与对账需要 `inspect_table_header` 和 `validate_office_result`，纪要需要 `validate_office_result`。可读资源限经包解析器核准的 `templates`、`assets`、`references` 子项，细节见[模板资源说明](template-resources.md)。受管工作区还须满足岗位技能、许可工具、撤销序列和租期要求，到期时刻即拒绝。企业包需同时核验目录和整包签名。
- 回执绑定技能、版本、整包摘要、执行器、请求和扫描策略摘要，受管生效操作还记录撤销序列。扫描规则版本、工具、允许根目录或受限文本标记变化时重新核验。升级前缺少扫描策略摘要的旧回执也须重新核验。
- 只读命令 `trial_skill_scan_health` 返回 `ready`、`engine`、`policy_digest`、`checked_at`、`reason`。自检实际运行允许的内置周报、拒绝未许可工具及拒绝外部图片三项检查。队列用 [Rust 有界通道](https://doc.rust-lang.org/std/sync/mpsc/fn.sync_channel.html)，最多排队 4 项。[非阻塞提交](https://doc.rust-lang.org/std/sync/mpsc/struct.SyncSender.html#method.try_send)失败时拒绝放行。健康检查最多[等待响应](https://doc.rust-lang.org/std/sync/mpsc/struct.Receiver.html#method.recv_timeout) 3 秒，单次扫描最多等待 30 秒。
- 本机各工作区独立的 SQLite 元数据 `trial.skills.inspection.v1` 保留最近 64 条安装、隔离、重新批准或拒绝记录。只保留时间、阶段、校验过的摘要、固定工具名、结果、规则摘要和撤销序列。没有可识别包摘要时该字段为空，不保存正文、用户姓名、路径或认证材料。安装前被格式检查拒绝的包不入目录。

## 可复跑的验收

在仓库根目录使用现有 Rust 工具链和 Node 运行。受管脚本只监听本机随机端口。下列命令均不连接外部模型。

```sh
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib inspection_tests::
cargo test --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --lib skill_guard::
node scripts/verify-managed.mjs --scan
node scripts/verify-managed.mjs --offline
node scripts/verify-egress.mjs
```

| 试验 | 本次结果 |
| --- | --- |
| 真实停机与恢复 | 测试通过消息停止扫描线程并[等待其退出](https://doc.rust-lang.org/std/thread/struct.JoinHandle.html#method.join)，再创建新线程。旧回执被拒绝，新回执可用。停机、恢复入口仅编入测试，不向发布版提供停机开关。 |
| 签名包与内容检查 | 对 3 个风险样例分别验过合成签发方的目录签名和整包签名，随后拒绝脚本、外部图片链接和活动图片标签。另覆盖规则变化、隔离副本被替换、升级保留旧版和审计字段。 |
| `--scan` | 两位合成员工完成 3 次配对和 5 次签名包下载。工程周报实际进度 74%，财务对账差异 −8,000 分。跨岗调用和撤下表头工具后调用均被拒绝。服务端模型网关请求和上游调用均为 0，未导出文件。 |
| `--offline` | 切换离线后员工端 HTTP 请求和上游调用均为 0。有效授权下另存 1 次，导入撤权后拦截另存。 |
| 回环观察器 | 另一次独立模型请求检查记录 15 次受确认的本机请求，技能或材料标记命中 0 次。此计数与停机试验分开。 |

这些证据覆盖应用逻辑和指定回环服务的请求计数，不涵盖整机网络抓包、系统级进程监视、真实企业账户、外部付费模型或 Windows 安装验收。
