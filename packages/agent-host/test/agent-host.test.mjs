// agent-host 协议测试：直接拉起真实进程走 stdio（协议 v1）。
// 对应 R02 / AC02A、AC02B、V2-01 的子进程侧行为。

import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { once } from "node:events";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HOST = fileURLToPath(new URL("../agent-host.mjs", import.meta.url));

/** 拉起 agent-host，返回消息收发句柄 */
function startHost(role, workdir, version = 1, interruption = false) {
  const child = spawn(process.execPath, interruption ? [HOST, "--trial-interruption"] : [HOST], {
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
  assert.deepEqual(ack.tools, ["inspect_table_header", "validate_office_result"]);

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

for (const probe of [true, false]) {
  test("AC02B 固定办公样例仅在专用中断模式暂停，专用模式 "+probe,{timeout:10000},async t=>{
    const wd = await makeWorkdir();
    const csv = await readFile(new URL("../../../samples/A_流水.csv", import.meta.url));
    await writeFile(path.join(wd,"A_流水.csv"),csv);
    const h = startHost("office",wd,1,probe);
    const exit = once(h.child,"exit");
    t.after(async()=>{
      if(h.child.exitCode===null&&h.child.signalCode===null)h.child.kill("SIGKILL");
      await exit;
      await rm(wd,{recursive:true,force:true});
    });
    const ack=await h.hello();
    assert.deepEqual(ack.tools,["inspect_table_header","validate_office_result"]);
    const call={id:"ac02b",type:"tool.call",tool:"inspect_table_header",args:{path:"A_流水.csv"}};
    if(probe){
      h.send({...call,id:"wrong"});
      assert.equal((await h.next()).ok,false);
      h.send({...call,args:{path:"A_流水.csv",extra:1}});
      assert.equal((await h.next()).ok,false);
    }
    h.send(call);
    const first=await h.next();
    if(probe){
      assert.deepEqual(first,{id:"ac02b",type:"tool.event",seq:1,
        event:{state:"started",tool:"inspect_table_header",bytes:csv.length}});
      assert.equal(h.child.exitCode,null);
      assert.equal(h.child.kill("SIGKILL"),true);
      const [code,signal]=await exit;
      assert.ok(signal||code!==0);
    }else{
      assert.equal(first.type,"tool.result");
      assert.equal(first.ok,true);
      assert.equal(await h.close(),0);
    }
  });
}

test("AC02A stdin EOF 后以 0 干净退出", async () => {
  const wd = await makeWorkdir();
  const h = startHost("pi", wd);
  await h.hello();
  const code = await h.close();
  assert.equal(code, 0);
});

test("本机模型提案只绑定本次获准的批次，不能增补其他动作",async()=>{
  const h=startHost("pi",await makeWorkdir());
  try {
    const ack=await h.hello();
    assert.ok(ack.tools.includes("plan_office"));
    const send=async args=>{
      h.send({id:"p",type:"tool.call",tool:"plan_office",args});
      return h.next();
    };
    const plan=await send({proposal:"recon",formats:["csv","xlsx"]});
    assert.deepEqual(plan.result,{kind:"recon",format:"xlsx",input_count:2,approval:"preview_only"});
    assert.equal((await send({proposal:"weekly",formats:["docx"]})).ok,false);
    assert.equal((await send({proposal:"recon",formats:["csv","csv"],path:"unrequested"})).ok,false);
  } finally { await h.close(); }
});

test("办公角色用最少数字独立核算净差和进度，拒绝错误或截断的结果",async()=>{
  const h=startHost("office",await makeWorkdir());
  try {
    await h.hello();
    const send=async args=>{
      h.send({id:"verify",type:"tool.call",tool:"validate_office_result",args});
      return h.next();
    };
    const recon={kind:"recon",flow:[5000,1200],ledger:[1000,1400,700],net:3100};
    assert.deepEqual((await send(recon)).result,{kind:"recon",net:3100});
    assert.equal((await send({...recon,net:0})).ok,false);
    assert.equal((await send({...recon,ledger:[]})).ok,false);
    const weekly={kind:"weekly",actual:74,previous:60,planned:79,previous_delta:14,planned_delta:-5,pages:6};
    assert.equal((await send(weekly)).ok,true);
    assert.equal((await send({...weekly,planned_delta:5})).ok,false);
    assert.equal((await send({kind:"minutes",count:2,numbering:[1,2]})).ok,true);
    assert.equal((await send({kind:"minutes",count:3,numbering:[1,2]})).ok,false);
  } finally { await h.close(); }
});
