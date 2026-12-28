# 企业内网部署、升级与备份恢复交接清单（T36）

## 1. 部署前准备
- 准备独立 PostgreSQL 16 实例（单企业实例强隔离，见 `schema.sql`）。
- 准备内网 TLS 证书（默认 `Caddyfile` 示例使用 `tls internal`，生产须替换为企业 CA 签发证书）。
- 在环境变量文件 `.env` 中注入 `POSTGRES_PASSWORD`、`ADMIN_TOKEN`、`UPSTREAM_MASTER_KEY`（严禁入库或下发客户端）。
- 启动后从 `/health` 记录服务端 `public_key_hex`（Ed25519 受信公钥），并通过 MDM / 离线介质分发给桌面客户端（`meta.trusted_enterprise_pubkey`）。

## 2. 独立流水与备份恢复（AC36B）
- `revocation_journal`（撤销流水）与 `budget_ledger`（结算流水）必须独立于主快照增量备份。
- 恢复演练顺序：
  1. 在隔离测试库恢复主快照；
  2. 先重放 `revocation_journal` 确保已停用账号与设备仍被拒绝；
  3. 再对账 `budget_ledger` 处理 `reserved` / `needs_review` 未决项，严禁直接重复扣费；
  4. 无法核实时保持冻结新付费请求，人工签认后解冻。

## 3. 已知边界（诚实声明）
- 当前 `services/enterprise-server/src/app.mjs` 为可直接运行与测试的内存态参考服务（用于验证真实 HTTP + Ed25519 签名 + 网关白名单 + 管理台联调）；接入生产 PostgreSQL 驱动池（`pg`）与正式密钥托管（KMS/Vault）属现场上线前必做项。
