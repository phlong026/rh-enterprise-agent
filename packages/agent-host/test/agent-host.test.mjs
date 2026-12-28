// agent-host 协议测试：直接拉起真实进程走 stdio（协议 v1）。
// 对应 R02 / AC02A、AC02B、V2-01 的子进程侧行为。

import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HOST = fileURLToPath(new URL("../agent-host.mjs", import.meta.url));

/** 拉起 agent-host，返回消息收发句柄 */
function startHost(role, workdir, version = 1) {
  const child = spawn(process.execPath, [HOST], {
    cwd: workdir,
    stdio: ["pipe", "pipe", "pipe"],
  });
  const pending = [];
  const waiters = [];
  const rl = createInterface({ input: child.stdout, crlfDelay: Infinity });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const msg = JSON.parse(line);
    const waiter = waiters.shift();
    if (waiter) waiter(msg);
    else pending.push(msg);
  });

  const send = (obj) => child.stdin.write(JSON.stringify(obj) + "\n");
  const next = () =>
    pending.length
      ? Promise.resolve(pending.shift())
      : new Promise((resolve) => waiters.push(resolve));
  /** 关闭 stdin 并等待退出，返回退出码 */
  const close = () =>
    new Promise((resolve) => {
      child.stdin.end();
      child.on("exit", (code) => resolve(code));
    });
  const hello = () => {
    send({ v: version, type: "hello", role, workdir });
    return next();
  };

  return { child, send, next, close, hello };
}

async function makeWorkdir() {
  return mkdtemp(path.join(tmpdir(), "rh-agent-host-"));
}

test("AC02A pi 角色握手确认并返回工具清单", async () => {
  const wd = await makeWorkdir();
  const h = startHost("pi", wd);
  const ack = await h.hello();
  assert.equal(ack.type, "helloAck");
  assert.equal(ack.v, 1);
  assert.equal(ack.role, "pi");
  assert.ok(ack.tools.includes("read_template_summary"));
  const code = await h.close();
  assert.equal(code, 0);
});

test("AC02A read_template_summary 返回文件摘要且限制在 workdir 内", async (t) => {
  const wd = await makeWorkdir();
  const file = path.join(wd, "模板.xlsx");
  await writeFile(file, "二进制占位".repeat(10));
  const h = startHost("pi", wd);
  await h.hello();

  h.send({ id: "r1", type: "tool.call", tool: "read_template_summary", args: { path: "模板.xlsx" } });
  const ok = await h.next();
  assert.equal(ok.ok, true);
  assert.equal(ok.result.name, "模板.xlsx");
  assert.equal(ok.result.byteSize, Buffer.byteLength("二进制占位".repeat(10)));

  h.send({ id: "r2", type: "tool.call", tool: "read_template_summary", args: { path: "../escape.txt" } });
  const escaped = await h.next();
  assert.equal(escaped.ok, false);
  assert.equal(escaped.error, "path_outside_workdir");

  await h.close();
});

test("V2-01/T24 office 角色仅持只读表头工具，越权调用 pi 工具被拒", async () => {
  const wd = await makeWorkdir();
  await writeFile(path.join(wd, "A_流水.csv"), "门店,日期,单据号,币种,金额\n云栖庭院,2026-12-01,001,CNY,100\n");
  const h = startHost("office", wd);
  const ack = await h.hello();
  assert.deepEqual(ack.tools, ["inspect_table_header"]);

  h.send({ id: "r-ok", type: "tool.call", tool: "inspect_table_header", args: { path: "A_流水.csv" } });
  const ok = await h.next();
  assert.equal(ok.ok, true);
  assert.deepEqual(ok.result.headers, ["门店", "日期", "单据号", "币种", "金额"]);

  h.send({ id: "r3", type: "tool.call", tool: "read_template_summary", args: {} });
  const denied = await h.next();
  assert.equal(denied.ok, false);
  assert.equal(denied.error, "tool_not_permitted_for_role");

  await h.close();
});

test("AC02B 协议主版本不匹配时 fatal 并以非零退出", async () => {
  const wd = await makeWorkdir();
  const h = startHost("pi", wd, 99);
  const first = await h.hello();
  assert.equal(first.type, "fatal");
  assert.equal(first.reason, "version_mismatch");
  const code = await h.close();
  assert.notEqual(code, 0);
});

test("AC02A stdin EOF 后以 0 干净退出", async () => {
  const wd = await makeWorkdir();
  const h = startHost("pi", wd);
  await h.hello();
  const code = await h.close();
  assert.equal(code, 0);
});
