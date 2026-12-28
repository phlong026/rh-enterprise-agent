// 仅供手工验收。固定使用已存在的本机镜像、无网络、无宿主卷、独立临时数据库。
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { randomBytes } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { createEnterpriseServer } from "../src/app.mjs";
import { randomToken } from "../src/crypto.mjs";

const container = "rh-trial-qa-" + randomBytes(8).toString("hex");
function docker(args, input) {
  const result = spawnSync("docker", args, {input, encoding:"utf8", timeout:30_000, maxBuffer:4*1024*1024});
  if (result.status !== 0) {
    const detail = args[3] === "psql" ? result.stderr?.split("\n").find(line=>line.startsWith("ERROR:")) : "";
    throw new Error("专用 PostgreSQL 演练步骤失败 " + args[0] + " " + (args[3] ?? "") + " " + (detail ?? ""));
  }
  return result.stdout;
}
const inside = (cmd,input) => docker(["exec","-i",container,...cmd], input);
const psql = (db,sql) => inside(["psql","-X","-qAtw","-v","ON_ERROR_STOP=1","-U","rh_test","-d",db],sql);
const dump = schema => inside(["pg_dump","-U","rh_test","-d","rh_test","--no-owner","--no-privileges",
  ...(schema === "public" ? ["--table","public.rh_*"] : ["--schema","journal"])]);
const token = randomToken("admin");
const signingPassphrase = randomToken("qa-signing");
const staff = {tenant_id:"qa",subject:"staff",device_id:"demo-desk"};
const other = {tenant_id:"qa",subject:"offboard",device_id:"retired-desk"};
const payload = {request_id:"qa-order",model:"intranet-qwen",confidential:true,summary_fields:{plan_pct:79,actual_pct:74}};
let current, base, calls=0;
const options = db=>({
  mode:"trial",adminToken:token,tenantId:"qa",postgres:{testContainer:container,testDatabase:db},signingPassphrase,
  upstreamFn:async()=>{calls++;return {output:"仅供隔离验收"};},
});
async function start(db) {
  current = createEnterpriseServer(options(db));
  await current.ready;
  current.server.listen(0,"127.0.0.1");
  await once(current.server,"listening");
  base = "http://127.0.0.1:" + current.server.address().port + "/v1";
}
async function stop() {
  if (!current) return;
  if (current.server.listening) await new Promise(resolve=>current.server.close(resolve));
  await current.close();
  current = null;
}
async function call(route, body, bearer=token, expected=200) {
  const response=await fetch(base+route,{
    method:body ? "POST" : "GET",headers:{authorization:"Bearer "+bearer,"content-type":"application/json"},
    body:body && JSON.stringify(body),signal:AbortSignal.timeout(10_000),
  });
  assert.equal(response.status,expected,route);
  return response.json();
}
async function login() {
  const grant=await call("/admin/pair",staff);
  return (await call("/auth/issue",{...staff,pairing_code:grant.pairing_code},"")).credential_token;
}

const id = docker(["run","--rm","--pull=never","--network=none","--detach","--name",container,
  "--tmpfs","/var/lib/postgresql/data:rw","-e","POSTGRES_USER=rh_test","-e","POSTGRES_DB=rh_test",
  "-e","POSTGRES_HOST_AUTH_METHOD=trust","postgres:16-alpine"]).trim();
try {
  let ready=false;
  for(let i=0;i<60;i++) {
    const check=spawnSync("docker",["exec",container,"pg_isready","-h","127.0.0.1","-U","rh_test","-d","rh_test"],{timeout:3000,stdio:"ignore"});
    if(check.status===0){ready=true;break;}
    await delay(250);
  }
  assert.ok(ready,"临时 PostgreSQL 未就绪");
  await start("rh_test");
  const pinned=current.publicKeyHex;
  const second=createEnterpriseServer(options("rh_test"));
  try { await assert.rejects(second.ready,/已有企业服务/); }
  finally { await second.close(); }
  for(const who of [staff,other]) await call("/admin/members",{...who,role:"工程",department:"验收"});
  await stop();
  const primary = dump("public");
  await start("rh_test");
  assert.equal(current.publicKeyHex,pinned);
  const bearer=await login();
  const rows=await Promise.all(Array.from({length:8},()=>call("/gateway/infer",payload,bearer)));
  assert.equal(rows.filter(r=>!r.reused).length,1);
  assert.equal(calls,1);
  await call("/admin/revoke",{tenant_id:"qa",subject:other.subject});
  await stop();
  const journal=dump("journal");
  assert.ok(journal.includes("BEGIN ENCRYPTED PRIVATE KEY") && !journal.includes(signingPassphrase));
  assert.ok(!journal.includes(token)&&!journal.includes(bearer)&&!journal.includes("仅供隔离验收"));
  psql("rh_test","CREATE DATABASE rh_restored;");
  psql("rh_restored",primary);
  psql("rh_restored",journal);
  await start("rh_restored");
  assert.equal(current.publicKeyHex,pinned);
  await call("/admin/pair",other,token,403);
  const renewed=await login();
  const reused=await call("/gateway/infer",payload,renewed);
  assert.equal(reused.reused,true);
  assert.equal(calls,1);
  const overview=await call("/admin/overview");
  assert.equal(overview.storage,"postgresql");
  assert.equal(overview.tenants[0].budget_remaining_cents,49_900);
  assert.equal(overview.settlements,1);
  assert.ok((await call("/admin/audit")).logs.some(row=>row.event==="restore.replayed"));
  console.log("PostgreSQL 16 隔离演练通过。企业签名重启及恢复一致，第二实例被拒，8 次并发仅结算 1 次，旧主库和新流水恢复后撤权有效，重发未二次调用。");
} finally {
  try { await stop(); }
  finally { docker(["stop","--time","5",id]); }
}
