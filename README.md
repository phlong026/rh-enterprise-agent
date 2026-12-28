# 荣赫企业 Agent（RH Enterprise Agent）

本地优先的企业办公工作台。员工在干净的 Windows / macOS 上使用独立桌面端，离线导入自己的技能，
核对收款差异、生成工程周报与会议纪要；云端模型受控接入，内网与完全离线场景分别验收。

> 本仓库依据《荣赫企业 Agent 需求与架构设计 v2.0》与《开发与验收清单 v2.0》逐项实施，
> 任务编号 T01–T42 与验收编号 ACxxA/B、V2-xx 在两份文档中定义，交付记录见 `docs/`。

## 技术路线（已锁定）

| 模块 | 选型 |
|---|---|
| 桌面宿主 | Tauri 2 + Rust，命令式 IPC 与受限事件通道 |
| 桌面界面 | React 19 + TypeScript + Vite + Tailwind CSS + Zustand |
| 任务执行 | 按需启动的随包 Node 子进程（Pi Agent Core），stdio 交换有版本的结构化消息 |
| 文档工具 | ExcelJS（XLSX/CSV）、PptxGenJS（PPTX）、docx（DOCX） |
| 终端数据 | 按企业与用户分库的 SQLite，独立文件目录 |
| 内网服务（P5） | NestJS + PostgreSQL + React 管理台 |
| 推理适配（P7） | 兼容接口，vLLM / llama.cpp 适配实验 |

参考的开源实现（锁定版本接入，均 MIT 或 Apache-2.0 OR MIT）：
[pi](https://github.com/earandil-works/pi)、[pinvou-agent](https://github.com/Pinvou/pinvou-agent)、
[tauri plugins-workspace](https://github.com/tauri-apps/plugins-workspace)、
[exceljs](https://github.com/exceljs/exceljs)、[PptxGenJS](https://github.com/gitbrent/PptxGenJS)、
[docx](https://github.com/dolanmiu/docx)。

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

```bash
pnpm install      # 安装前端依赖（工作区根目录执行）
pnpm test         # 全部前端测试（Vitest）

# Rust 宿主测试（apps/desktop/src-tauri/）
cd apps/desktop/src-tauri && cargo test

pnpm desktop:dev      # 本机运行桌面端
pnpm desktop:build    # 构建安装包
```

## 验收口径

- 每项任务对应 `ACxxA`（正例）/ `ACxxB`（反例），自动化测试命名映射验收编号。
- 真实云模型不接入：P3 起使用本机模拟网关，真实试点另行授权记录。
- Windows 侧由 GitHub Actions 构建并出证据；双端人工签认项留证待签。
- 阶段验收记录见 `docs/acceptance/`，区分：已实现 / CI 通过 / 已合并 / 待业务签认。

## License

[MIT](LICENSE)
