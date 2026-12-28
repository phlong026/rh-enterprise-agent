// 运行 ZIP 内的真实启动入口，绝不把测试口令、公钥、配对码或凭证写入报告。
import { strict as assert } from "node:assert";
import { randomBytes, createHash } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { readFile, writeFile, mkdtemp, rm, readdir, appendFile, access } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";
import { DatabaseSync } from "node:sqlite";

if (!process.argv[2]) throw Error("请提供待验收的配套包 ZIP。");
const archive = resolve(process.argv[2]);
const destination = dirname(archive);
const digest = bytes => createHash("sha256").update(bytes).digest("hex");
const sha256 = digest(await readFile(archive));
assert.equal((await readFile(archive+".sha256","utf8")).split(" ")[0],sha256);
const work = await mkdtemp(join(destination, "kit-qa-"));
const root = join(work,"配套包 解压");
const home = join(work,"独立试用状态");
const windows = process.platform === "win32";
const admin = randomBytes(32).toString("hex");
const secret = randomBytes(32).toString("hex");
const grant = {tenant_id:"trial-qa",subject:"member-qa",device_id:"desk-01"};
const redactions = [admin,secret];
const environment = {
  PATH:process.env.PATH,
  ...(windows ? {SystemRoot:process.env.SystemRoot,LOCALAPPDATA:work,TEMP:work,TMP:work} : {HOME:work}),
  RH_KIT_NODE:process.execPath, RH_KIT_DATA_HOME:home, RH_TENANT_ID:grant.tenant_id, PORT:"0",
  ADMIN_TOKEN:admin, RH_SIGNING_PASSPHRASE:secret,
};
const report = {verified:false, platform:process.platform, runtime:process.version, zip_sha256:sha256};

async function start(overrides={}, shouldOpen=true) {
  const env = {...environment, ...overrides};
  const child = spawn(windows ? join(process.env.SystemRoot,"System32","cmd.exe") : "/bin/sh",
    windows ? ["/d","/s","/c","Start.cmd"] : ["./Start.command"],
    {env, cwd:root, stdio:["pipe","pipe","pipe"], windowsHide:true});
  const exited = once(child,"close");
  let status, logs="";
  child.stdout.on("data",bytes=>{logs+=bytes;});
  child.stderr.on("data",bytes=>{logs+=bytes;});
  child.on("close", code=>{status=code;});
  const timer=setTimeout(()=>child.kill(), 20000);
  child.once("close",()=>clearTimeout(timer));
  const stop = async () => {
    if (status===undefined) child.stdin.end("stop\n");
    const [code] = await exited;
    assert.ok(redactions.every(v=>!logs.includes(v)),"日志暴露凭据");
    assert.equal(code,shouldOpen ? 0 : 1,"启动或停止返回码不符");
  };
  try {
    for (let i=0;status===undefined && i<200;i++) {
      const host=logs.match(/http:\/\/127\.0\.0\.1:\d+\/admin\//)?.[0];
      if (host) {
        assert.ok(shouldOpen,"无效配置不应启动");
        return {base:new URL(host).origin,stop};
      }
      await delay(50);
    }
    assert.ok(!shouldOpen,"配套包未提供回环服务");
  } catch (error) { await stop(); throw error; }
  await stop();
  return logs;
}

async function call(server, path, payload, bearer=admin, expected=200) {
  const response = await fetch(server.base+path, {
    method:payload ? "POST" : "GET", redirect:"error", signal:AbortSignal.timeout(6000),
    headers:{"content-type":"application/json",...(bearer?{authorization:"Bearer "+bearer}:{})},
    body:payload ? JSON.stringify(payload) : undefined,
  });
  assert.equal(response.status,expected,path+" 状态错误");
  return response.json();
}

async function pair(server) {
  const info=await call(server,"/v1/admin/pair",grant);
  redactions.push(info.pairing_code,info.public_key_hex);
  const body={...grant,pairing_code:info.pairing_code};
  const issued=await call(server,"/v1/auth/issue",body,"");
  redactions.push(issued.credential_token);
  assert.ok(issued.mode==="trial" && issued.role==="工程" && issued.public_key_hex===info.public_key_hex);
  await call(server,"/v1/auth/issue",body,"",403);
  const policy=await call(server,"/v1/policy",null,issued.credential_token);
  assert.ok(policy.policy.allowed_skills.includes("s-weekly"));
  return issued;
}

try {
  const unpack=spawnSync(windows?"python":"python3",["-I","-B",fileURLToPath(new URL("build.py",import.meta.url)),
    "--unpack-test",archive,root],{encoding:"utf8",timeout:15000});
  assert.equal(unpack.status,0,"ZIP 内容、许可或清单核验失败");
  await access(join(root,"LICENSE"));
  await start({ADMIN_TOKEN:""},false);
  await start({RH_DATABASE:join(work,"other.db")},false);
  await start({RH_MODE:"demo"},false);

  let prior;
  const first=await start();
  try {
    const html = await fetch(first.base+"/admin/",{signal:AbortSignal.timeout(5000)});
    assert.equal(html.status,200);
    assert.match(await html.text(),/管理员登录/);
    for (const name of ["app.js","style.css"]) {
      const file=await fetch(first.base+"/admin/"+name,{signal:AbortSignal.timeout(5000)});
      assert.equal(file.status,200);
      assert.ok((await file.text()).length>100);
    }
    const initial=await call(first,"/v1/admin/overview");
    assert.ok(initial.mode==="trial" && initial.storage==="sqlite" && initial.users===0 &&
      initial.devices===0 && initial.model_route==="unconfigured");
    await call(first,"/v1/admin/members",{...grant,role:"工程",department:"合成试用组"});
    prior=await pair(first);
    report.first_pair=true;
  } finally { await first.stop(); }
  const wrong = randomBytes(32).toString("hex");
  redactions.push(wrong);
  await start({RH_SIGNING_PASSPHRASE:wrong},false);

  const second=await start();
  try {
    const restored=await call(second,"/v1/admin/overview");
    assert.ok(restored.users===1 && restored.devices===1 && restored.public_key_hex===prior.public_key_hex);
    await call(second,"/v1/policy",null,prior.credential_token,401);
    const next=await pair(second);
    assert.ok(prior.public_key_hex===next.public_key_hex && prior.credential_token!==next.credential_token);
    await call(second,"/v1/auth/logout",{},next.credential_token);
    await call(second,"/v1/policy",null,next.credential_token,401);
    report.restart_preserved_identity=true;
    report.old_session_rejected=true;
  } finally { await second.stop(); }

  const names=await readdir(root,{recursive:true});
  assert.ok(!names.some(name=>/\.db|\.sqlite|\.env|\.pem/.test(name)),"运行数据写入配套包目录");
  const journals=(await readdir(home,{recursive:true})).filter(name=>name.endsWith(".journal.db"));
  assert.equal(journals.length,1);
  const journal=join(home,journals[0]);
  const withJournal=work=>{
    const db=new DatabaseSync(journal);
    try { work(db); } finally { db.close(); }
  };
  withJournal(db=>db.exec("ALTER TABLE rh_audit RENAME TO qa_prior_audit"));
  const reason=await start({},false);
  assert.ok(reason.includes("审计记录") && reason.includes("完整快照"),"缺少审计记录时未给出恢复提示");
  for (const text of [home,grant.tenant_id,"qa_prior_audit","rh_audit","SELECT "]) {
    assert.ok(!reason.includes(text),"启动失败时输出了内部信息");
  }
  withJournal(db=>{
    assert.equal(db.prepare("SELECT COUNT(*) AS n FROM sqlite_schema WHERE name='rh_audit'").get().n,0);
    db.exec("ALTER TABLE qa_prior_audit RENAME TO rh_audit");
  });
  const recovered=await start();
  try { assert.equal((await call(recovered,"/v1/admin/overview")).users,1); }
  finally { await recovered.stop(); }
  report.incomplete_journal_refused=true;
  await appendFile(join(root,"apps","admin-web","app.js"),"\n// QA changed\n");
  await start({},false);
  report.integrity_rejected=true;
  report.graceful_stop=true;
  report.verified=true;
  await writeFile(join(destination,"enterprise-kit-report.json"),JSON.stringify(report,null,2)+"\n",{flag:"wx"});
  console.log("独立配套包解压、管理台、空库配对、重启身份保留、过期拒绝、缺表拒绝与恢复、完整性和停机检查通过。");
} finally {
  // 仅清理本次演练创建的随机临时工作区，不读取用户主目录或已有数据库。
  await rm(work,{recursive:true,force:true});
}
