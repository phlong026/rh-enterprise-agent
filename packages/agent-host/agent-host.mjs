#!/usr/bin/env node
// 荣赫企业 Agent · 子进程宿主（协议 v1：stdio JSON 行）
// 角色决定工具清单；工具只读本机、限制在 workdir 内；本进程不发起任何网络请求。

import { createInterface } from "node:readline";
import { readFile, readdir, stat } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const PROTOCOL_VERSION = 1;

/** 角色工具清单：宿主与这里双端校验；越权调用一律拒绝 */
const TOOL_ALLOWLIST = {
  pi: ["read_template_summary", "list_local_files", "plan_office"],
  office: ["inspect_table_header", "validate_office_result"],
};

const MAX_LIST = 100;

const state = { role: null, workdir: null };
// 安装验收只允许一条固定的合成调用。普通会话不会进入这个分支。
const interruption = process.argv.length === 3 && process.argv[2] === "--trial-interruption";
let waitingForInterrupt = false;

function send(obj) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}

/** 解析 workdir 内的路径；越界即抛错（R15 的最小实现） */
function resolveInsideWorkdir(rel) {
  const target = path.resolve(state.workdir, rel);
  if (target !== state.workdir && !target.startsWith(state.workdir + path.sep)) {
    throw new Error("path_outside_workdir");
  }
  return target;
}

const TOOLS = {
  async plan_office(args) {
    const { proposal, formats } = args;
    if (Object.keys(args).length !== 2 || !Array.isArray(formats)) throw Error("invalid_batch");
    const table = x => x === "xlsx" || x === "csv";
    let format;
    if (proposal === "recon" && formats.length === 2 && formats.every(table)) format = "xlsx";
    if (proposal === "weekly" && formats.length <= 3 && table(formats[0])
        && formats.slice(1).every(x => ["png","jpeg","jpg"].includes(x))) format = "pptx";
    if (proposal === "minutes" && formats.length === 1 && ["txt","md","docx"].includes(formats[0])) format = "docx";
    if (!format) throw Error("invalid_batch");
    return {kind:proposal, format, input_count:formats.length, approval:"preview_only"};
  },
  async validate_office_result(args) {
    const { kind } = args;
    if (kind === "recon") {
      const sum = rows => {
        if (!Array.isArray(rows) || !rows.length || !rows.every(Number.isSafeInteger)) throw Error("invalid_amounts");
        return rows.reduce((total,next) => total + BigInt(next), 0n);
      };
      const delta = sum(args.flow) - sum(args.ledger);
      if (!Number.isSafeInteger(args.net) || delta !== BigInt(args.net)) throw Error("amount_mismatch");
      return {kind,net:args.net};
    }
    if (kind === "weekly") {
      const {actual,previous,planned,previous_delta,planned_delta,pages} = args;
      const basis = x => Math.round(x*100);
      if (pages !== 6 || ![actual,previous,planned].every(x => Number.isFinite(x) && x>=0 && x<=100)
          || ![previous_delta,planned_delta].every(Number.isFinite)
          || basis(actual)-basis(previous)!==basis(previous_delta)
          || basis(actual)-basis(planned)!==basis(planned_delta)) throw Error("progress_mismatch");
      return {kind,pages};
    }
    if (kind === "minutes" && Array.isArray(args.numbering) && args.numbering.length===args.count
        && args.numbering.every((n,i)=>n===i+1)) return {kind,count:args.count};
    throw Error("invalid_result");
  },
  async read_template_summary(args) {
    const target = resolveInsideWorkdir(args.path);
    const info = await stat(target);
    if (!info.isFile()) throw new Error("not_a_file");
    return {
      name: path.basename(target),
      byteSize: info.size,
      modifiedAt: info.mtime.toISOString(),
    };
  },
  async list_local_files() {
    const names = await readdir(state.workdir);
    return { names: names.slice(0, MAX_LIST), truncated: names.length > MAX_LIST };
  },
  async inspect_table_header(args) {
    const target = resolveInsideWorkdir(args.path);
    const info = await stat(target);
    if (!info.isFile()) throw new Error("not_a_file");
    const text = await readFile(target, "utf8");
    if (interruption) {
      // 已实际读取文件，尚未解析表头或交付结果。若宿主未按期中断，子进程自行失败。
      send({ id: "ac02b", type: "tool.event", seq: 1,
        event: { state: "started", tool: "inspect_table_header", bytes: info.size } });
      await new Promise(() => setTimeout(() => process.exit(3), 15000));
    }
    const firstLine = text.replace(/^\uFEFF/, "").split(/\r?\n/, 1)[0] ?? "";
    const headers = firstLine ? firstLine.split(",").map((s) => s.trim()) : [];
    return { name: path.basename(target), headers, byteSize: info.size };
  },
};

async function handle(msg) {
  switch (msg.type) {
    case "hello": {
      if (msg.v !== PROTOCOL_VERSION) {
        send({ type: "fatal", reason: "version_mismatch" });
        process.exit(2);
      }
      if (!TOOL_ALLOWLIST[msg.role]) {
        send({ type: "fatal", reason: "unknown_role" });
        process.exit(2);
      }
      state.role = msg.role;
      state.workdir = interruption ? process.cwd() : path.resolve(msg.workdir ?? process.cwd());
      send({
        v: PROTOCOL_VERSION,
        type: "helloAck",
        host: "agent-host",
        role: state.role,
        tools: TOOL_ALLOWLIST[state.role],
      });
      return;
    }
    case "tool.call": {
      if (!state.role) {
        send({ id: msg.id, type: "tool.result", ok: false, error: "not_handshaken" });
        return;
      }
      if (!TOOL_ALLOWLIST[state.role].includes(msg.tool)) {
        send({ id: msg.id, type: "tool.result", ok: false, error: "tool_not_permitted_for_role" });
        return;
      }
      if (interruption) {
        if (waitingForInterrupt || msg.id !== "ac02b" || msg.tool !== "inspect_table_header"
            || msg.args?.path !== "A_流水.csv" || Object.keys(msg.args).length !== 1) {
          send({ id: msg.id, type: "tool.result", ok: false, error: "invalid_interruption_case" });
          return;
        }
        waitingForInterrupt = true;
      }
      try {
        const result = await TOOLS[msg.tool](msg.args ?? {});
        send({ id: msg.id, type: "tool.result", ok: true, result });
      } catch (err) {
        send({ id: msg.id, type: "tool.result", ok: false, error: String(err?.message ?? err) });
      }
      return;
    }
    case "cancel":
      // v1 的工具均为同步短操作；长任务取消在引入流式工具时实现（见协议文档）
      return;
    default:
      send({ type: "error", message: "unknown_message_type" });
  }
}

function main() {
  const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      send({ type: "error", message: "malformed_json_line" });
      return;
    }
    handle(msg).catch((err) => send({ type: "error", message: String(err) }));
  });
  rl.on("close", () => { if (!waitingForInterrupt) process.exit(0); });
}

// 直接运行时走 stdio 主循环；被导入时（测试）仅暴露实现
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
