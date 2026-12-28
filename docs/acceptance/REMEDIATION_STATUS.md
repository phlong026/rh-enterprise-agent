# 整改与端到端接线核查记录（2026-12-28）

分支：`feat/remediation-and-wiring`（基于审计报告整改）。

## 本轮已真实完成并验证

1. **修复 Codex 全部 12 条 P1/P2 问题**
   - `commands.rs` / `progress.rs` / `bridge.ts` / `TodayBoard.tsx`：按唯一 `task_id` 推进任务（修复同名任务误推进 P1）；空事件流不再回退为标题；透传 SQLite 打开/读取错误不再伪装为空看板。
   - `App.tsx` / `HomeView.tsx` / `TodayBoard.tsx`：提交任务后触发 `refreshToken` 自动刷新看板；提交期间编辑草稿不再被异步响应清空。
   - `SearchView.tsx`：引入请求世代号 `searchGenRef`，清除选择或新搜索时丢弃迟到响应。
   - `SkillsView.tsx`：统一拉取完整目录并按当前 `tab` / `query` 渲染过滤；`reqGenRef` 丢弃旧 tab 响应与过期的 `busy` 解锁。
   - `skills.rs`：停用技能时清空 `activation_request`，`confirm_receipt` 强制要求 `state == pending_activation`，拒绝迟到回执重新激活已停用技能。
   - `PreviewView.tsx`：引入 `activeReqRef` 忽略连续翻页与文件替换后的过期响应。
2. **安全基线与真实密码学**
   - `tauri.conf.json`：将 `"csp": null` 替换为严格策略（禁外联、禁 `unsafe-eval`、禁 `object-src`、`frame-ancestors 'none'`），并补充 `bundle.resources` 声明打包 `packages/agent-host/agent-host.mjs`。
   - 新增 `apps/desktop/src-tauri/src/crypto.rs`：真实 **SHA-256**（`sha2 0.10`）、**Ed25519** 非对称签验（`ed25519-dalek 2`）、**OS CSPRNG 256 位随机令牌**（`getrandom 0.3`）。
   - **彻底移除源码硬编码对称密钥**：删除 `DEV_ENTERPRISE_KEY`、`POLICY_SIGNING_KEY`、`DIST_SIGNING_KEY`；`source_isolation.rs` / `policy.rs` / `distribution.rs` 改为受信 Ed25519 公钥验签（未配置公钥 fail-closed）；`gateway.rs::issue_credential` 改用 256 位 CSPRNG；`skillpack.rs` 与 `publish.rs` 摘要升级为 SHA-256。
3. **T02 + T24–T25 真正端到端接入桌面端**
   - `packages/agent-host/agent-host.mjs` 与 `sidecar.rs`：`office` 角色新增只读工具 `inspect_table_header`（防路径穿越，仍严格拒绝 `pi` 工具）。
   - `commands.rs` / `lib.rs` / `bridge.ts`：新增并注册 IPC 命令 `sidecar_probe`、`list_real_samples`、`parse_real_sample`、`reconcile_real_sample`（强制 V2-01 关模型不启动 Pi、防路径穿越）。
   - 新增 `apps/desktop/src/views/ProjectsView.tsx`（接入主导航“项目”视图），可直接在桌面端执行 T02 子进程探测、T24 真实读取 `samples/` 解析（含 E1–E5 错误定位）与 T25 样例 A/B 收款差异对账。
   - 新增 Rust 集成测试真实读取磁盘 `samples/A_*`、`B_*`、`E1–E5` 与真实拉起 Node 子进程探测。
4. **移除 T42 硬编码假通过**
   - `isolated.rs::run_delivery` 不再写死 `cold_start_ok: true` / `network_requests: 0` 等字段，改为如实返回 `contract_ok: true`、`runtime_verified: false`、`Option::None` 及 `pending_evidence` 清单。
5. **T11 真实 `.zip` 解包 + T14 本机匹配 + T21 SQLite 持久化 + T25–T29 真实 OOXML 二进制导出**
   - `Cargo.toml` 将 `zip = "9"` 提升为正式依赖；`skillpack.rs::extract_zip_entries` 支持真实 `.zip` 安全解包（`is_symlink` + `S_IFLNK` 双重拦截符号链接、拦截路径穿越、按真实解压字节限额防压缩炸弹）；IPC 新增 `import_skill_zip`。
   - 新增 `store.rs` `SCHEMA_V3`（`recovery_intents` 表），`record_intent`/`get_intent`/`update_intent_status`/`list_intents` 实现真实 SQLite 持久化幂等查单与防重发（重启可查单、同键异载荷拒绝）。
   - 新增 `apps/desktop/src-tauri/src/ooxml.rs`（ECMA-376 标准 OOXML 打包）：生成真实 `.xlsx`（含明细与 `=SUM(F2:F5)` 公式与缓存值 `-80.0`，样例 B 待复核留空）、真实 6 页 `.pptx`、真实 `.docx`（含「待补」标记），`deck_publish.rs::compose_deck_bytes` 已彻底替换为真实 `.pptx` 生成（不再输出 JSON）。
   - IPC 新增 `match_skills_local`（T14）与 `export_office_artifact`（T21 + T25–T29），`ProjectsView.tsx` 已接入 4 个导出按钮并展示回执与 SHA-256。
   - 新增 `apps/desktop/src-tauri/examples/export_samples.rs`、`scripts/verify-ooxml.py`（`openpyxl` + `ElementTree` 独立交叉校验）与 `scripts/prepare-offline-bundle.sh`（严格 fail-closed，缺随包 Node/字体/公钥即报错）。

## 实测验证结果

- `cargo test --lib`：**195 passed, 0 failed**（`dead_code` 告警由 369 降至 311）
- `pnpm test`：Vitest **38 passed, 0 failed** + `agent-host` (`node --test`) **5 passed, 0 failed**
- `pnpm --filter @rh/desktop build`：**通过**（保留既有 Tailwind v4 + Vite 8/lightningcss `@theme`/`@tailwind` 告警）
- `cargo run --example export_samples` + `python3 scripts/verify-ooxml.py`：**4 份真实 OOXML 文件全部通过独立校验**（样例 A `.xlsx` 公式 `=SUM(F2:F5)` / 缓存 `-80.0`；样例 B `.xlsx` 标注「待复核（净差留空）」；样例 C `.pptx` 6 页 21 个 XML 部件；样例 D `.docx` 5 个 XML 部件）
- `scripts/prepare-offline-bundle.sh`：验证缺项时严格 fail-closed 返回非零

## 仍未完成、需后续阶段真实落地的项

| 范围 | 缺口 |
|---|---|
| T02 / T41 打包 | 需备齐随包 Node 二进制、获准离线中文字体与企业 Ed25519 公钥，运行 `scripts/prepare-offline-bundle.sh` 并完成 `tauri build` 清洁机断网首开验证 |
| T13 / T15–T16 | 将 `upgrade`/`skill_guard` 接入宿主 IPC 与真实扫描器；填报 Excel《技能迁移盘点》S01–S30 |
| T17–T20 / T22–T23 | 将授权/网关/外发控制/批审/路由接入宿主与 SQLite、构建本地模拟 HTTP 网关服务 |
| T26–T30 图片与签认 | 补齐样例 C 两张真实合成照片嵌入 PPTX、`openpyxl` 样式表补齐默认样式（消 warning）、完成 Windows/macOS 双端 Microsoft Office / WPS 实际打开与人工签认 |
| T31–T36 企业服务 | 建设独立 `NestJS + PostgreSQL` 内网服务与 React 管理台、Docker/TLS 部署脚本与备份恢复演练 |
| T37–T39 扩展 | 持久化检索索引、可控记忆落库与 UI、真实定时器与 MCP 连接器 |
| T40 / T42 隔离交付 | 真实 `vLLM` / `llama.cpp` 硬件推理适配实验、真机隔离环境冷启/重启/禁网抓包取证 |
