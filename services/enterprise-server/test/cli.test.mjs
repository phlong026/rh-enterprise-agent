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
  const p=launch(t,{RH_DATABASE:join(dir,"trial.db"),RH_TENANT_ID:"acme",ADMIN_TOKEN:token,RH_SIGNING_PASSPHRASE:randomToken("signing")});
  await Promise.race([once(p.child.stdout,"data"),p.exit]);
  const host=p.log().match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  assert.ok(host&&!host.endsWith(":0"));
  const health=await fetch(host+"/health",{signal:AbortSignal.timeout(1500)});
  assert.equal((await health.json()).storage,"sqlite");
  p.child.kill();
  await p.exit;
  assert.ok(!p.log().includes(token));
});

async function runInstance(t,env,expectReady){
  const p=launch(t,env);
  await Promise.race([once(p.child.stdout,"data"),p.exit]);
  const host=p.log().match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  if(host){
    try {
      assert.ok(expectReady,"无效签名配置不应开放监听");
      const health=await fetch(host+"/health",{signal:AbortSignal.timeout(1500)});
      const data=await health.json();
      assert.equal(data.storage,"sqlite");
      assert.match(data.public_key_hex,/^[0-9a-f]{64}$/);
      return data.public_key_hex;
    } finally {
      p.child.kill();
      await p.exit;
      checkLog(p.log(),env);
    }
  }
  assert.ok(!expectReady,"有效的试用签名配置应开放监听");
  assert.equal((await p.exit)[0],1);
  assert.match(p.log(),/签名/);
  checkLog(p.log(),env);
}

function checkLog(log, env) {
  for(const item of [env.ADMIN_TOKEN,env.RH_SIGNING_PASSPHRASE,env.RH_SIGNING_KEY_PEM]){
    if(item) assert.ok(!log.includes(item),"签名配置不得出现在 CLI 日志");
  }
  assert.doesNotMatch(log,/BEGIN (ENCRYPTED |)PRIVATE KEY|OpenSSL|error:\d+/i);
}

test("T31 CLI 签名与工作区身份跨进程保留，错误或缺少解密配置时拒绝监听",async t=>{
  const dir=await mkdtemp(join(tmpdir(),"rh-trial-identity-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const config={RH_DATABASE:join(dir,"trial.db"),RH_TENANT_ID:"acme",ADMIN_TOKEN:randomToken("admin")};
  const env={...config,RH_SIGNING_PASSPHRASE:randomToken("release")};
  const first=await runInstance(t,env,true);
  const restarted=await runInstance(t,{...env,ADMIN_TOKEN:randomToken("other")},true);
  assert.equal(first,restarted,"管理员令牌轮换后应仍为原企业公钥");
  await runInstance(t,config,false);
  await runInstance(t,{...env,RH_SIGNING_PASSPHRASE:randomToken("wrong")},false);
  await runInstance(t,{...env,RH_SIGNING_EXPECTED_PUBLIC_KEY:"0".repeat(64)},false);
  const verified=await runInstance(t,{...env,RH_SIGNING_EXPECTED_PUBLIC_KEY:first},true);
  assert.equal(verified,first);
});

test("T31 CLI 拒绝弱口令、混用签名配置及错误的外部 Ed25519 身份",async t=>{
  const dir=await mkdtemp(join(tmpdir(),"rh-trial-pem-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const base={RH_DATABASE:join(dir,"trial.db"),RH_TENANT_ID:"acme",ADMIN_TOKEN:randomToken("admin")};
  const {generateEd25519Keypair}=await import("../src/crypto.mjs");
  const pem=()=>generateEd25519Keypair().privateKey.export({format:"pem",type:"pkcs8"});
  const env={...base,RH_SIGNING_KEY_PEM:pem()};
  await runInstance(t,base,false);
  await runInstance(t,{...base,RH_SIGNING_PASSPHRASE:"short"},false);
  await runInstance(t,{...base,RH_SIGNING_PASSPHRASE:base.ADMIN_TOKEN},false);
  await runInstance(t,{...env,RH_SIGNING_PASSPHRASE:randomToken("another")},false);
  const first=await runInstance(t,env,true);
  await runInstance(t,{...env,RH_SIGNING_KEY_PEM:pem()},false);
  await runInstance(t,{...env,RH_SIGNING_KEY_PEM:"invalid"},false);
  assert.equal(await runInstance(t,env,true),first);
});
