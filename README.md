# 荣赫企业 Agent（RH Enterprise Agent）

荣赫企业 Agent 是面向收款对账、工程周报和会议纪要的本地办公工作台。0.1.0 用于合成资料试用。先打开[试用范围与验收步骤](docs/trial/status.md)，按平台选择 [Windows x64](docs/trial/windows.md) 或 [Apple 芯片 Mac](docs/trial/macos.md)。管理员另有[企业配套包](docs/trial/enterprise-kit.md)。

## 试用版实际使用的组件

| 模块 | 当前实现 |
|---|---|
| 桌面程序 | Tauri 2、Rust、React 19、TypeScript、Vite 和 Tailwind CSS |
| 任务执行 | 宿主按已生效的声明式技能调度随包 Node 工具，使用标准输入输出传递版本化消息 |
| 业务文件 | Rust 读取本机 CSV、XLSX、文本、DOCX 和图片，使用现有 calamine、ZIP 等组件生成和复核可编辑 OOXML 文件 |
| 数据 | 本机 SQLite，按企业与账号分开存储，草稿和回执保留版本 |
| 企业服务 | Node.js 24、浏览器管理台和专用 SQLite 试用库。另有通过现成 psql 使用 PostgreSQL 16 的[试验路径](services/enterprise-server/deploy/HANDOVER.md) |
| 本机模型 | 使用获准的本机回环服务。Mac 复验采用现成 MLX 与 Qwen3.5-9B，权重单独提供。停服不自动切换到外部服务 |

原规划中的 Pi SDK、ExcelJS、PptxGenJS、docx、NestJS、vLLM 与 llama.cpp 未引入本次试用版。新任务默认使用本机规则，接入模型前请核对[发送内容与限制](docs/trial/egress.md)。个人技能只支持[既定步骤和可核实的资源](docs/trial/skills.md)，随包演示技能不计入客户 30 份技能迁移。

## 交付阶段

| 阶段 | 里程碑 | 任务 | 说明 |
|---|---|---|---|
| P0 | 桌面底座 | T01–T04 | 独立客户端、按需子进程、本地存储、任务状态 |
| P1 | 四页交互 | T05–T10 | 工作台、搜索、任务进度、技能中心、预览、设置 |
| P2 | 本地技能 | T11–T16 | 离线导入、来源隔离、升级回退、匹配、复核、迁移 |
| P3 | 授权与模型 | T17–T23 | 一次性授权、最小网关、外发控制、预审、恢复、路由 |
| P4 | 办公试点 | T24–T30 | 表格解析、收款对账、周报、预览、定稿、纪要、双端签认 |
| P5 | 企业管理 | T31–T36 | 组织身份、策略撤权、技能分发、预算、管理台、部署 |
| P6 | 知识与扩展 | T37–T39 | 检索、可控记忆、定时任务 |
| P7 | 隔离交付 | T40–T42 | 内网推理、断网安装、隔离交付 |

## 开发

在仓库根目录使用 Node.js 24、pnpm 11 和现有 Rust 工具链。依赖以锁文件为准。

```bash
pnpm install --frozen-lockfile
pnpm test
pnpm --filter @rh/desktop build
cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
python3 -B -m unittest discover -s scripts/check-installed -p 'test_*.py'
pnpm desktop:dev
pnpm desktop:build
```

最后两项分别用于开发运行和组装平台应用，开发进程结束后再执行构建。安装包分别按 [Windows 安装与复验](docs/trial/windows.md) 和 [Mac 镜像与复验](docs/trial/macos.md) 生成。需要额外授权材料的交付场景见[离线素材整理](docs/trial/offline-materials.md)。

## 验收口径

- [需求与用例映射](docs/requirements-mapping.md)对应 v2.0 的 42 个任务、正反例、增补用例和跨阶段复验。
- 本机真实模型、回环合成应答、禁网文件处理和企业配对各有独立证据。Windows CI 运行合成端点，不包含付费模型或客户材料。
- [早期阶段记录](docs/acceptance/REMEDIATION_STATUS.md)保留当时的分支结论。当前能力与差距以[试用说明](docs/trial/status.md)、交付物版本、CI 记录及签认表为准。

## License

[MIT](LICENSE)
