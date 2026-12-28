#!/usr/bin/env node
// 测试夹具：与协议 v1 兼容的最小 mock 子进程，供 Rust sidecar 集成测试使用。
// 工具：echo（回显）、slow（延时 result）、emit_events（发 seq 递增事件）。

import { createInterface } from "node:readline";

function send(obj) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}

const timers = new Map();

async function handle(msg) {
  switch (msg.type) {
    case "hello":
      if (msg.v !== 1) {
        send({ type: "fatal", reason: "version_mismatch" });
        process.exit(2);
      }
      send({ v: 1, type: "helloAck", host: "mock_agent", role: msg.role, tools: ["echo", "slow", "emit_events"] });
      return;
    case "tool.call": {
      if (msg.tool === "echo") {
        send({ id: msg.id, type: "tool.result", ok: true, result: msg.args ?? null });
      } else if (msg.tool === "slow") {
        const ms = Number(msg.args?.ms ?? 0);
        const t = setTimeout(() => {
          send({ id: msg.id, type: "tool.result", ok: true, result: { sleptMs: ms } });
          timers.delete(msg.id);
        }, ms);
        timers.set(msg.id, t);
      } else if (msg.tool === "emit_events") {
        const n = Number(msg.args?.count ?? 0);
        for (let seq = 1; seq <= n; seq += 1) {
          send({ id: msg.id, type: "tool.event", seq, event: { tick: seq } });
        }
        send({ id: msg.id, type: "tool.result", ok: true, result: { count: n } });
      } else {
        send({ id: msg.id, type: "tool.result", ok: false, error: "unknown_tool" });
      }
      return;
    }
    case "cancel": {
      const t = timers.get(msg.id);
      if (t) {
        clearTimeout(t);
        timers.delete(msg.id);
        send({ id: msg.id, type: "tool.result", ok: false, error: "cancelled" });
      }
      return;
    }
    default:
      send({ type: "error", message: "unknown_message_type" });
  }
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", (line) => {
  if (!line.trim()) return;
  handle(JSON.parse(line)).catch((err) => send({ type: "error", message: String(err) }));
});
rl.on("close", () => process.exit(0));
