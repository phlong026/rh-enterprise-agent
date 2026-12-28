// 仅供手工验收。固定使用已存在的本机镜像、无网络、无宿主卷、独立临时数据库。
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { randomBytes } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import { setTimeout as delay } from "node:timers/promises";
import { createEnterpriseServer } from "../src/app.mjs";
import { randomToken } from "../src/crypto.mjs";

const container = "rh-trial-qa-" + randomBytes(8).toString("hex");
function docker(args, input) {
  const result = spawnSync("docker", args, {input, encoding:"utf8", timeout:30_000, maxBuffer:4*1024*1024});
  if (result.status !== 0) {
    // psql 错误可能包含输入行，演练输出只保留固定步骤。
    throw new Error("专用 PostgreSQL 演练步骤失败 " + args[0] + " " + (args[3] ?? ""));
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
const uncertain={...payload,request_id:"qa-pending",summary_fields:{plan_pct:79,actual_pct:62}};
let current, base, calls=0;
const options = db=>({
  mode:"trial",adminToken:token,tenantId:"qa",postgres:{testContainer:container,testDatabase:db},signingPassphrase,
  upstreamFn:async({approvedSummary})=>{
    calls++;
    if(approvedSummary.actual_pct===uncertain.summary_fields.actual_pct)throw Error("合成上游结果未知");
    return {output:"仅供隔离验收"};
  },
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
async function startupRefused(db, expected) {
  const app=createEnterpriseServer(options(db));
  try {
    await app.ready.then(
      ()=>assert.fail("不完整的专用库不应启动"),
      error=>assert.ok(error.message===expected,"启动诊断与预期不符")
    );
    assert.equal(app.server.listening,false);
    assert.equal(app.getUpstreamCalls(),0);
  } finally { await app.close(); }
}
async function call(route, body, bearer=token, expected=200) {
  const response=await fetch(base+route,{
    method:body ? "POST" : "GET",headers:{authorization:"Bearer "+bearer,"content-type":"application/json"},
    body:body && JSON.stringify(body),signal:AbortSignal.timeout(10_000),
  });
  assert.equal(response.status,expected,route);
  const data=await response.json();
  return response.ok ? data : response.status;
}
async function login() {
  const grant=await call("/admin/pair",staff);
  return (await call("/auth/issue",{...staff,pairing_code:grant.pairing_code},"")).credential_token;
}

async function readOrders(bearer) {
  const pending=await call("/budget/query?request_id="+uncertain.request_id,undefined,bearer);
  const settled=await call("/requests/"+payload.request_id,undefined,bearer);
  assert.equal(pending.request_id,uncertain.request_id);
  assert.equal(settled.request_id,payload.request_id);
  return {pending,settled};
}

function totals(data) {
  return {frozen:!data.budget_db_online,orders:data.ledger_count,settled:data.settlements,
    held_cents:data.reserved_cents,spent_cents:data.spent_cents,remaining_cents:data.tenants[0].budget_remaining_cents};
}

const endpoint=process.env.DOCKER_HOST && !process.env.DOCKER_CONTEXT
  ? process.env.DOCKER_HOST
  : docker(["context","inspect","--format","{{.Endpoints.docker.Host}}"]).trim();
assert.ok(endpoint.startsWith("unix://") || endpoint.startsWith("npipe:////./pipe/"),"演练只允许本机 Docker 引擎");
let evidence;
const id = docker(["run","--rm","--pull=never","--network=none","--detach","--name",container,
  "--tmpfs","/var/lib/postgresql/data:rw","-e","POSTGRES_USER=rh_test","-e","POSTGRES_DB=rh_test",
  "-e","POSTGRES_HOST_AUTH_METHOD=trust","postgres:16-alpine"]).trim();
try {
  const config=JSON.parse(docker(["inspect","--type","container","--format","{{json .HostConfig}}",id]));
  const mounts=JSON.parse(docker(["inspect","--type","container","--format","{{json .Mounts}}",id]));
  const isolated=config.NetworkMode==="none" && config.AutoRemove && !config.Binds?.length &&
    Object.hasOwn(config.Tmpfs,"/var/lib/postgresql/data") && mounts.every(item=>item.Type==="tmpfs");
  assert.ok(isolated,"临时容器隔离条件不符");
  let ready=false;
  for(let i=0;i<60;i++) {
    const check=spawnSync("docker",["exec",container,"pg_isready","-h","127.0.0.1","-U","rh_test","-d","rh_test"],{timeout:3000,stdio:"ignore"});
    if(check.status===0){ready=true;break;}
    await delay(250);
  }
  assert.ok(ready,"临时 PostgreSQL 未就绪");
  const pgVersion=Number(psql("rh_test","SHOW server_version_num;").trim());
  assert.equal(Math.floor(pgVersion/10000),16);
  // 此时恢复库还未创建。连接失败不能误报为缺表。
  await startupRefused("rh_restored","PostgreSQL 通道中断。服务已冻结，请检查连接和独立流水后重启。");
  await start("rh_test");
  const pinned=current.publicKeyHex;
  const second=createEnterpriseServer(options("rh_test"));
  let secondDenied;
  try { secondDenied=await second.ready.then(()=>false,error=>error.message.includes("已有企业服务")); }
  finally { await second.close(); }
  assert.ok(secondDenied,"重复实例未被拒绝");
  for(const who of [staff,other]) await call("/admin/members",{...who,role:"工程",department:"验收"});
  await stop();
  const primary = dump("public");
  await start("rh_test");
  assert.equal(current.publicKeyHex,pinned);
  // 旧主库尚无试投记录。恢复时必须从独立流水重放成员与设备两级选择。
  const pilot={subject:staff.subject,skill_id:"s-weekly",version:"2.0.0"};
  await call("/admin/pilot",pilot);
  await call("/admin/pilot",{...pilot,device_id:staff.device_id,version:"1.0.0"});
  const bearer=await login();
  const rows=await Promise.all(Array.from({length:8},()=>call("/gateway/infer",payload,bearer)));
  assert.equal(rows.filter(r=>!r.reused).length,1);
  assert.equal(calls,1);
  const unresolved=await call("/gateway/infer",uncertain,bearer,202);
  assert.equal(unresolved.status,"needs_review");
  assert.equal(unresolved.reused,false);
  assert.equal((await call("/gateway/infer",uncertain,bearer,202)).reused,true);
  assert.equal(calls,2);
  await call("/admin/budget-db-status",{online:false});
  const refusal={...payload,request_id:"qa-frozen"};
  await call("/gateway/infer",refusal,bearer,503);
  const refused=await call("/requests/"+refusal.request_id,undefined,bearer);
  assert.equal(refused.status,"not_accepted");
  assert.equal(refused.reason,"frozen");
  assert.equal(calls,2);
  const original=await readOrders(bearer);
  assert.equal(original.pending.status,"needs_review");
  assert.equal(original.pending.cost_cents,null);
  assert.equal(original.pending.reserved_cents,100);
  assert.equal(original.settled.status,"settled");
  assert.equal(original.settled.cost_cents,100);
  const change=await call("/admin/revoke",{tenant_id:"qa",subject:other.subject});
  const before=totals(await call("/admin/overview"));
  assert.deepEqual(before,{frozen:true,orders:2,settled:1,held_cents:100,spent_cents:100,remaining_cents:49_800});
  await stop();
  const journal=dump("journal");
  assert.ok(journal.includes("BEGIN ENCRYPTED PRIVATE KEY") && !journal.includes(signingPassphrase));
  assert.ok(!journal.includes(token)&&!journal.includes(bearer)&&!journal.includes("仅供隔离验收")&&!journal.includes("合成上游结果未知"));
  psql("rh_test","CREATE DATABASE rh_restored TEMPLATE template0;");
  psql("rh_restored",primary);
  psql("rh_restored",journal);
  // v4 只新增流水表。先模拟取回 v3 主库，但漏还了已有拒收凭证的 v4 流水表。
  psql("rh_restored","UPDATE rh_profile SET revision=3; ALTER TABLE journal.rh_declines RENAME TO qa_saved;");
  const mismatch="未受理记录与审计流水不一致。服务未启动，请恢复完整快照和独立流水。";
  await startupRefused("rh_restored",mismatch);
  assert.equal(psql("rh_restored","SELECT revision,to_regclass('journal.rh_declines') IS NULL FROM rh_profile;").trim(),"3|t");
  psql("rh_restored","CREATE TABLE journal.rh_declines (LIKE journal.qa_saved INCLUDING ALL);");
  await startupRefused("rh_restored",mismatch);
  assert.equal(psql("rh_restored","SELECT revision,(SELECT COUNT(*) FROM journal.rh_declines) FROM rh_profile;").trim(),"3|0");
  psql("rh_restored","ALTER TABLE journal.rh_declines RENAME TO qa_empty; ALTER TABLE journal.qa_saved RENAME TO rh_declines;");
  await start("rh_restored");
  assert.equal(current.publicKeyHex,pinned);
  // 恢复后先查两笔原单，全程不解冻、不重提模型请求。
  const renewed=await login();
  assert.deepEqual(await call("/requests/"+refusal.request_id,undefined,renewed),refused);
  const restored=await readOrders(renewed);
  assert.deepEqual(restored,original);
  const revokedStatus=await call("/admin/pair",other,token,403);
  const overview=await call("/admin/overview");
  assert.equal(overview.storage,"postgresql");
  assert.equal(overview.revocation_seq,change.revocation_seq);
  assert.deepEqual(totals(overview),before);
  const entry=(await call("/skills/catalog",undefined,renewed)).entries.find(row=>row.skill_id==="s-weekly");
  assert.equal(entry.version,"1.0.0");
  assert.equal(overview.pilot_targets.length,2);
  const media=await call("/admin/offline-kit",{subject:staff.subject,device_id:staff.device_id,
    challenge:randomBytes(32).toString("hex"),skills:["s-weekly"]});
  assert.deepEqual(media.packages.map(pack=>pack.entry),[entry]);
  const diagnostics=await call("/admin/diagnostics",{manual:true});
  assert.deepEqual(diagnostics.ledger,{frozen:true,reserved:0,needs_review:1,settled:1});
  assert.equal(diagnostics.revocation_seq,change.revocation_seq);
  const replayed=(await call("/admin/audit")).logs.some(row=>row.event==="restore.replayed");
  assert.ok(replayed);
  // 合成凭证确认只应结算 60 虚拟分。相同凭证重提结果相同，不再扣款。
  const proof={request_id:uncertain.request_id,payload_digest:restored.pending.payload_digest,
    settled_cents:60,evidence_id:"qa-reviewed"};
  await call("/admin/resolve",{...proof,payload_digest:"wrong"},token,409);
  assert.deepEqual(totals(await call("/admin/overview")),before);
  const onceSettled=await call("/admin/resolve",proof);
  const first=totals(await call("/admin/overview"));
  assert.deepEqual(first,{frozen:true,orders:2,settled:2,held_cents:0,spent_cents:160,remaining_cents:49_840});
  assert.deepEqual(await call("/admin/resolve",proof),onceSettled);
  await call("/admin/resolve",{...proof,settled_cents:70},token,409);
  const final=await readOrders(renewed);
  assert.deepEqual(final.pending,onceSettled);
  assert.deepEqual(final.settled,original.settled);
  assert.deepEqual(totals(await call("/admin/overview")),first);
  const events=(await call("/admin/audit")).logs;
  assert.equal(events.filter(row=>row.event==="admin.resolve").length,1);
  assert.equal(current.getUpstreamCalls(),0);
  assert.equal(calls,2);
  evidence={verified_at_utc:new Date().toISOString(),postgres_version_num:pgVersion,
    engine:"postgres:16-alpine",isolated,synthetic:true,original_parallel_requests:rows.length,
    original_upstream_calls:calls,restored_upstream_calls:current.getUpstreamCalls(),
    restored_original_receipts_match:isDeepStrictEqual(restored,original),revoked_pairing_status:revokedStatus,
    signing_identity_unchanged:current.publicKeyHex===pinned,second_instance_denied:secondDenied,replayed_policy:replayed,
    restored_pilot_targets:overview.pilot_targets.length,restored_offline_version:entry.version,
    before_restore:before,after_restore:totals(overview),after_duplicate_resolution:first,
    resolution_audit_count:events.filter(row=>row.event==="admin.resolve").length};
  await stop();
  // 仅改名本次临时恢复副本中的对象。拒绝后不能出现同名空表，恢复原名方可重启。
  const missingTables=[
    ["journal.rh_declines","未受理记录"],["rh_roles","岗位策略"],
    ["rh_catalog","技能目录"],["journal.rh_audit","审计记录"],["rh_skill_targets","试投"],
  ];
  for (const [table,label] of missingTables) {
    const saved=table.startsWith("journal.")?"journal.qa_previous":"qa_previous";
    psql("rh_restored","ALTER TABLE "+table+" RENAME TO qa_previous;");
    await startupRefused("rh_restored",label+"结构缺失或版本不符。服务未启动，请核对库版本并恢复完整快照和独立流水。");
    assert.equal(psql("rh_restored","SELECT to_regclass('"+table+"') IS NULL;").trim(),"t");
    psql("rh_restored","ALTER TABLE "+saved+" RENAME TO "+table.split(".").at(-1)+";");
  }
  psql("rh_restored","ALTER TABLE journal.rh_declines RENAME COLUMN reason TO qa_private_field;");
  await startupRefused("rh_restored","未受理记录结构缺失或版本不符。服务未启动，请核对库版本并恢复完整快照和独立流水。");
  psql("rh_restored","ALTER TABLE journal.rh_declines RENAME COLUMN qa_private_field TO reason;");
  await start("rh_restored");
  assert.equal(current.publicKeyHex,pinned);
  assert.deepEqual(totals(await call("/admin/overview")),first);
  assert.deepEqual(await readOrders(await login()),final);
  assert.equal(calls,2);
  evidence.schema_check={missing_tables:missingTables.length,missing_columns:1,missing_database_distinguished:true,
    old_primary_missing_declines_blocked:true,old_primary_empty_declines_blocked:true,decline_preserved:true,
    no_empty_tables_created:true,restart_and_receipts_verified:true};
} finally {
  try { await stop(); }
  finally { docker(["stop","--time","5",id]); }
}
const removed=docker(["ps","--all","--filter","id="+id,"--quiet"]).trim()==="";
assert.ok(removed,"临时演练容器未移除");
console.log(JSON.stringify({...evidence,temporary_container_removed:removed}));
