# 子进程协议 v1（宿主 ↔ agent-host）

范围：T02 起生效。宿主（Rust）按需启动随包 Node 运行 `packages/agent-host/agent-host.mjs`，
通过 stdio 交换 UTF-8 JSON 行。协议改动必须升主版本号，旧主版本互不兼容（R04 / AC04B）。

## 消息

| 方向 | 类型 | 必要字段 | 说明 |
|---|---|---|---|
| 宿主→子进程 | `hello` | `v`、`role`（`pi` / `office`）、`workdir` | 握手；角色决定工具清单 |
| 子进程→宿主 | `helloAck` | `v`、`host`、`role`、`tools` | 握手确认，附本角色可用工具 |
| 子进程→宿主 | `fatal` | `reason` | 版本不匹配、未知角色等不可继续错误，随后退出 |
| 宿主→子进程 | `tool.call` | `id`、`tool`、`args` | 一次工具调用 |
| 子进程→宿主 | `tool.event` | `id`、`seq`、`event` | 过程事件，`seq` 严格递增 |
| 子进程→宿主 | `tool.result` | `id`、`ok`、`result` 或 `error` | 终态，每个 `id` 恰好一次 |
| 宿主→子进程 | `cancel` | `id` | 请求取消；宿主随后可强杀 |
| 双向 | `error` | `message` | 非致命协议错误 |

## 权限与边界

- 角色工具清单（默认）：
  - `pi` 可用 `read_template_summary`、`list_local_files` 与 `plan_office`。
  - `office` 可用 `inspect_table_header` 与 `validate_office_result`。
- 试用版的规划角色沿用项目自带的 JSON 行协议。模型出口由 Rust 持有。规划工具只核对格式清单和固定提案，返回草稿动作，不负责写入，也没有通用脚本入口。办公工具仅接收复核需要的数值与序号。此次扩充白名单不改变 v1 消息结构。
- 双端校验：宿主在转发前按角色过滤，子进程再次校验；越权一律 `tool_not_permitted_for_role`。
- 文件访问限制在 `hello.workdir` 之内；只读；不发起任何网络请求（V2-01）。
- 环境：子进程环境仅保留最小白名单（Windows 进程创建所需变量），不含 `PATH`，
  程序路径由宿主显式解析（优先随包 Node，开发期回退 PATH 的 node）。

## 超时与退出

- 握手超时（默认 10s）未收到 `helloAck`：强杀，`HandshakeTimeout`。
- 单步默认超时 90s（PDF 模块 A）；测试用短超时。
- `cancel` 后宿主可 `kill`；被中断的调用返回 `Interrupted`，不自动重试、不自动重启子进程。
- 正常关闭 stdin 后等待 2 秒。超时则终止并回收子进程，向上层返回超时（AC02A/B）。
