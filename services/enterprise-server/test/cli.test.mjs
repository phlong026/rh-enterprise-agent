import {test} from "node:test";
import {strict as assert} from "node:assert";
import {spawn} from "node:child_process";
import {once} from "node:events";
import {fileURLToPath} from "node:url";
import {mkdtemp,rm} from "node:fs/promises";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {randomToken} from "../src/crypto.mjs";

const cli = fileURLToPath(new URL("../src/server.mjs",import.meta.url));
function launch(t, env) {
  const child = spawn(process.execPath,[cli],{
    env:{PORT:"0",...env},stdio:["ignore","pipe","pipe"],windowsHide:true,
  });
  let output = "";
  child.stdout.on("data", chunk=>{output+=chunk;});
  child.stderr.on("data", chunk=>{output+=chunk;});
  const exit = once(child,"exit");
  const timer = setTimeout(()=>child.kill(),3500);
  child.once("exit",()=>clearTimeout(timer));
  t.after(()=>{ if(child.exitCode===null && !child.killed)child.kill(); });
  return {child,exit,log:()=>output};
}

test("试用 CLI 未配置时拒绝启动，不回显管理员令牌",async t=>{
  const p=launch(t,{});
  const [code]=await p.exit;
  assert.equal(code,1);
  assert.ok(!p.log().includes("ADMIN_TOKEN="));
});

test("CLI 以专用数据库启动，只在回环地址监听且不将令牌写入日志",async t=>{
  const dir=await mkdtemp(join(tmpdir(),"rh-trial-cli-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const token=randomToken("admin");
  const p=launch(t,{RH_DATABASE:join(dir,"trial.db"),RH_TENANT_ID:"acme",ADMIN_TOKEN:token});
  await Promise.race([once(p.child.stdout,"data"),p.exit]);
  const host=p.log().match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  assert.ok(host&&!host.endsWith(":0"));
  const health=await fetch(host+"/health",{signal:AbortSignal.timeout(1500)});
  assert.equal((await health.json()).storage,"sqlite");
  p.child.kill();
  await p.exit;
  assert.ok(!p.log().includes(token));
});
