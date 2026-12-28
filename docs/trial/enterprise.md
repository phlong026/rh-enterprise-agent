# 企业配对与本机网关试用

企业服务、管理台是配套组件，和桌面安装包分开运行。以下命令在仓库根目录执行。只用合成数据，不接入生产账号、现有库、云模型或付费接口。

## 启动并配对

1. 使用已有 Node.js 24，测试使用 24.14.1。服务直接使用内置 SQLite 和 fetch，无需安装 npm 包。管理员通过受控进程环境提供 `ADMIN_TOKEN`，要求 32 至 256 位高熵随机字符，范围为字母、数字、短横线和下划线。另行安全注入独立的签名口令 `RH_SIGNING_PASSPHRASE` 或原 Ed25519 私钥 `RH_SIGNING_KEY_PEM`，两者只选一个。服务不会输出这些凭据。禁止把令牌、签名口令和私钥放入仓库、命令行参数、浏览器网址或桌面配对信息。
2. 准备独立的空目录。以 POSIX 终端为例，以下命令假设已安全注入管理员令牌和签名配置。Windows 可在启动服务前设置同名进程环境变量，数据库指向有权限保护的专用绝对路径。

```sh
export RH_MODE=trial
export RH_TENANT_ID=acme
export RH_DATABASE="$HOME/.rh-trial-local/enterprise.db"
node services/enterprise-server/src/server.mjs
```

3. 访问 [本机管理台](http://127.0.0.1:8787/admin/)。确认页头显示“持久试用”，输入管理员令牌。首次启动没有默认成员。进入“成员与设备”，填写成员编号、部门、岗位、设备编号后保存。标识符使用 1 至 100 位字母、数字、短横线或下划线。
4. 在相应设备点“生成配对”。使用受信渠道交付“复制配对信息”的 JSON，包含 `tenant_id`、`subject`、`device_id`、`public_key_hex`、`pairing_code`。请另行核对 64 位公钥。配对码仅有效 5 分钟且只能用一次，重发后原码立即失效。复制后及时清除剪贴板。
5. 在桌面端使用企业配对入口粘贴该 JSON，服务端口默认为 8787。配对后凭证仅保留在当前进程，30 分钟到期。岗位、技能、成员变更会刷新全企业策略序号，原在线会话和未使用的配对码失效。停用账号可阻断其全部设备，停用设备只影响其自身的重新配对资格。
6. 管理台可按岗位收窄技能、模型、工具，设置 0 至 30 分钟的签名离线租期。工程和财务默认获准本地复核，模型规划默认关闭。工程可使用周报和纪要，财务可核对收款。管理员可选 2.0.0 或 1.0.0 预置签名版本、暂停和恢复分发。离线租期不允许绕过网关的在线授权检查。

### 运行参数

| 环境变量 | 用法 |
| --- | --- |
| `RH_MODE` | 默认 `trial`。只有显式 `demo` 允许内存模拟，且须移除租户、数据源、企业签名及上游配置。演示数据在关闭后清空，无法用作桌面企业授权。 |
| `PORT` | 默认 8787，仅监听 127.0.0.1。不要把管理接口直接暴露到局域网或公网。 |
| `RH_TENANT_ID` | 单实例单企业，禁止复用其他企业的数据目录。 |
| `RH_DATABASE`、`RH_PG_SERVICE` | 二选一。前者为专用 SQLite 路径。后者是已配置的 libpq 服务名，需本地现有 psql 客户端、独立 PostgreSQL 16 空库或本产品的试用库。 |
| `RH_SIGNING_PASSPHRASE` | 推荐用于新试用库。通过受控环境注入 32 至 256 位随机字母、数字、加号、下划线或短横线，独立于管理员令牌。首次启动生成 Ed25519 身份，独立流水只存加密的 PKCS#8 和公钥。之后每次启动都需要原签名口令。 |
| `RH_SIGNING_KEY_PEM` | 已有固定签名的管理员可改用此项，单独注入原 Ed25519 签名私钥。数据库仅绑定公钥，每次启动都需要匹配的私钥。不要同时设置签名口令。 |
| `RH_SIGNING_EXPECTED_PUBLIC_KEY` | 首次启动后从受信渠道核对并单独留存 64 位小写十六进制公钥。后续部署建议指定此值，避免意外指向新空库。升级有固定私钥的旧版专用库时必填。 |
| `RH_MODEL_ENDPOINT` | 仅支持 `http://127.0.0.1:端口/v1/chat/completions`，禁止重定向和环境代理。 |
| `RH_MODEL_NAME` | 与上项共同设置，使用该本机服务已经加载的模型标识。未配置时仅能进行账号、策略、技能和查单操作，新推理返回 503。 |
| `RH_MODEL_TIMEOUT_MS` | 默认 60000，最大 180000。桌面请求有独立时限，建议不超过默认值。 |

### 重启和身份恢复

桌面工作区按企业、成员和公钥隔离。服务重启后会话失效，使用同一账号和原公钥重新配对即可返回原工作区。管理员令牌可独立轮换。请将签名口令或外部私钥与数据库备份分开保管。缺少签名配置、口令错误、签名记录损坏或主库与流水中的公钥不一致时，服务拒绝监听。不要清空数据库或另设口令处理该问题。

旧版专用库未绑定可信公钥。若当时已使用固定私钥，先冷备主库和独立流水，再在隔离副本中同时注入原 `RH_SIGNING_KEY_PEM` 与事先留存的 `RH_SIGNING_EXPECTED_PUBLIC_KEY`，服务将核对后事务升级。若旧版使用临时签名且进程退出时没有保留私钥，无法仅凭公钥恢复原身份。保留原工作区和备份，联系管理员处理。试用服务不会自动重签或合并两套工作区。

### 授权、请求与对账

员工端发起 `POST /v1/auth/issue`，使用配对 JSON 中除公钥外的四个字段。公钥由客户端与响应独立核对。随后请求使用 Bearer 令牌。策略、模型名单和目录分别由 `GET /v1/policy`、`GET /v1/model-policy`、`GET /v1/skills/catalog` 提供，`GET /v1/skills/package?skill_id=...&digest=...` 逐次核验岗位和摘要。退出时调用 `POST /v1/auth/logout`。

`POST /v1/gateway/infer` 使用全企业唯一请求号。支持合成进度百分比、差额分或行动项数量三类汇总，每次只能提交一类。服务从批准字段重建模型输入，禁止原文、日志、路径或历史对话进入上游。保密请求只走显式配置的本机模型。计划和实际进度为 0 至 100 的数字，最多两位小数。使用整数基点判定进度状态，超出精度直接拒绝。

模型名单返回 `allowed_models`、`role`、`revocation_seq`、`signature`。签名原文为 `rh-model-policy-v1|岗位|撤权序号|按字典序排列并以逗号连接的模型名单`。客户端需同时核对签名公钥、岗位和策略序号。管理员可仅保留 `local-llama` 或 `intranet-qwen`。两者均映射到实例所配置的同一本机模型端点和模型标识。仅内存演示可明确批准 `cloud-approved`，且仅对非保密任务返回模拟响应，不会连接公网。

以下为一笔工程岗示例。

```json
{"request_id":"trial-001","model":"intranet-qwen","confidential":true,"summary_fields":{"plan_pct":79,"actual_pct":74.25}}
```

每次预占 100 虚拟分，成功后按试用费率结算，不涉及实际付款。重复请求只返回已有回执，模型原文不落库。请求号复用于其他账号或不同授权摘要时返回 409。超时、断网、重定向和不完整响应进入待核对状态。若返回 202 或连接中断，使用原账号查 `GET /v1/budget/query?request_id=trial-001` 或 `GET /v1/requests/trial-001`，请勿更换请求号重新执行。管理员可冻结新请求并核对原请求摘要、上游证据编号和应结算的虚拟分，未发生执行时确认 0 分。重复提交同一核对结果不会重复计费。

管理台为同源静态页面，只用当前页内存中的管理员令牌。接口前缀为 `/v1/admin/`。查询使用 `GET overview` 和 `GET audit`，可指定 `limit` 及 `offset`。变更使用 `POST members`、`pair`、`revoke`、`role`、`catalog`、`quota`、`budget-db-status` 和 `resolve`。审计记录只保留时间、事件、状态或关联标识摘要。账号及设备绑定和查单必需的请求标识保存于受保护的业务库。

### 手动下载脱敏诊断

管理员在“操作记录”中点击“下载脱敏诊断 JSON”，浏览器会请求生成 `ronghe-diagnostics-v1.json` 并保存到本机。进入页面、刷新、查看审计和页面脚本模拟点击均不触发下载。请核对文件后按企业约定交付，服务不会自动上传。

专用接口为 `POST /v1/admin/diagnostics`。只有管理员令牌可访问，正文须严格为 `{"manual":true}`。不接受查询参数、部门筛选、用户标识或跨企业选择。这个字段声明了手动导出意图，持有管理员令牌的程序也能显式请求接口。服务按企业整体统计，无成员、部门或单笔流水明细。

| JSON 字段 | 含义 |
| --- | --- |
| `format_version`、`schema_version`、`revocation_seq` | 导出格式版本、数据结构版本、当前策略序号 |
| `users`、`devices`、`denied_requests` | 成员总数、设备总数、已记录的拒绝请求次数 |
| `ledger.frozen` | 是否冻结新的网关请求 |
| `ledger.reserved`、`ledger.needs_review`、`ledger.settled` | 在途预占、待核对和已结算的笔数 |

文件只包含上述数字和布尔值。服务器直接统计数据，管理台再核对字段、类型和版本。若出现额外字段或无效计数，管理台拒绝下载。诊断不含企业和员工标识、设备编号、部门名、请求号、正文、路径、令牌、签名、模型回复、金额或审计明细。审计事件 `admin.diagnostics` 表示服务已生成诊断，浏览器是否成功保存需以本机文件为准。[浏览器合成验收记录](../../services/enterprise-server/deploy/evidence/admin-diagnostics.json)的 `download` 对象是实际下载并复读的内容。外层是测试信息，不属于下载文件。

## 复验与交接

```sh
cd services/enterprise-server
node --test ../../apps/admin-web/app.test.js test/*.test.mjs
node deploy/check-postgres.mjs
```

- [服务用例](../../services/enterprise-server/test/trial.test.mjs)、[启动用例](../../services/enterprise-server/test/cli.test.mjs)、[演示契约](../../services/enterprise-server/test/server.test.mjs)、[管理台用例](../../apps/admin-web/app.test.js)覆盖跨进程保留签名、旧库升级、密钥错配拒绝、模型策略及进度精度、登录过期、配对重放拒绝、岗位撤权、在途撤权、版本回退、12 路同号并发、回环模型合成 HTTP、冻结与恢复。此命令不调用真实模型。
- [PostgreSQL 演练](../../services/enterprise-server/deploy/check-postgres.mjs)只使用本机已有的 `postgres:16-alpine` 镜像。每次新建无网络、无宿主挂载的临时容器，数据写入内存文件系统。脚本核对隔离条件和主版本，结束后核对容器已移除。两次合成模型调用分别产生已结算和待核对的原单，其中已结算原单的 8 路并发只调用一次。备份流程使用 [pg_dump](https://www.postgresql.org/docs/16/app-pgdump.html)，将旧主表和最新独立流水恢复至第二个新空库。
- 恢复后保持冻结，按原身份先查待核对和已结算两笔原单，逐字段比对恢复前回执。核对旧账号仍被拒绝、签名身份不变、余额与预占未变。随后用同一份合成凭证重复确认一笔结算，冲突凭证被拒绝。系统仅新增 1 条核对审计，未重发模型请求。脚本输出不含数据库内容、凭证或原始请求号的 JSON。参见[本机 PostgreSQL 16 恢复记录](../../services/enterprise-server/deploy/evidence/postgres-16-recovery.json)和[交接清单](../../services/enterprise-server/deploy/HANDOVER.md)。
- 以上为单机试用。尚未在真实企业身份中心、KMS、企业 CA、生产数据库高可用与异地恢复环境验收。双库同时回退无法由本地数据自证，须由外部受控备份和独立水位记录核对。
