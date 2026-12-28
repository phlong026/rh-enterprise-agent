import {test} from "node:test";
import assert from "node:assert/strict";
import {once} from "node:events";
import {mkdtemp,rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {createEnterpriseServer} from "../src/app.mjs";
import {generateEd25519Keypair,randomToken,sha256Hex,verifyEd25519Hex} from "../src/crypto.mjs";

const staff={tenant_id:"trial",subject:"staff-private",device_id:"desk-one"};
const other={...staff,device_id:"desk-two"};
const order={request_id:"order-private",model:"intranet-qwen",confidential:true,summary_fields:{action_count:7}};
const digest=sha256Hex(JSON.stringify({model:order.model,confidential:true,summary:order.summary_fields}));

async function fixture(t, reason){
  const dir=await mkdtemp(join(tmpdir(),"rh-decline-"));
  const opts={mode:"trial",tenantId:"trial",database:join(dir,"db"),keypair:generateEd25519Keypair(),
    adminToken:randomToken("admin"),initialBudgetCents:reason==="quota"?0:500};
  let ctx, count=0;
  const upstreamFn=async()=>{count++;if(reason==="uncertain")throw Error("模拟断线");return {output:"合成结果"};};
  const start=async upstream=>{
    ctx=createEnterpriseServer({...opts,upstreamFn:upstream});
    await ctx.ready;ctx.server.listen(0,"127.0.0.1");await once(ctx.server,"listening");
  };
  const stop=async()=>{if(ctx.server.listening)await new Promise(resolve=>ctx.server.close(resolve));await ctx.close();};
  t.after(async()=>{await stop();await rm(dir,{recursive:true,force:true});});
  await start(reason==="not_configured"?undefined:upstreamFn);
  async function call(path,data,token=opts.adminToken){
    const r=await fetch("http://127.0.0.1:"+ctx.server.address().port+"/v1/"+path,{
      method:data?"POST":"GET",headers:{"content-type":"application/json",authorization:"Bearer "+token},
      body:data?JSON.stringify(data):undefined,signal:AbortSignal.timeout(6000)});
    return {code:r.status,body:await r.json()};
  }
  for(const identity of [staff,other])assert.equal((await call("admin/members",{...identity,role:"工程",department:"合成"})).code,200);
  const login=async identity=>{
    const {pairing_code}=(await call("admin/pair",identity)).body;
    const r=await call("auth/issue",{...identity,pairing_code});assert.equal(r.code,200);return r.body.credential_token;
  };
  if(reason==="frozen")await call("admin/budget-db-status",{online:false});
  return {call,login,count:()=>count,publicKey:ctx.publicKeyHex,restart:async()=>{await stop();await start(upstreamFn);}};
}

for(const reason of ["frozen","quota","not_configured"])test("AC30B 明确未受理并可同号查回，重启且恢复服务后不自动受理 "+reason,async t=>{
  const s=await fixture(t,reason);
  const token=await s.login(staff);
  const query="budget/query?request_id="+order.request_id;
  const attempts=await Promise.all([1,2,3].map(()=>s.call("gateway/infer",order,token)));
  const {receipt}=attempts[0].body;
  assert.ok(receipt);
  const {signature,...fields}=receipt;
  assert.deepEqual(fields,{request_id:order.request_id,model:order.model,payload_digest:digest,status:"not_accepted",
    reason,cost_cents:0,reserved_cents:0,upstream_calls:0});
  const signed=["rh-model-not-accepted-v1",staff.tenant_id,staff.subject,staff.device_id,
    order.request_id,order.model,digest,reason,0,0,0].join("|");
  assert.ok(verifyEd25519Hex(s.publicKey,signed,signature));
  for(const r of attempts){assert.equal(r.code,reason==="quota"?402:503);assert.deepEqual(r.body.receipt,receipt);}
  assert.deepEqual((await s.call(query,null,token)).body,receipt);
  assert.equal((await s.call(query,null,await s.login(other))).code,404);
  assert.equal((await s.call("gateway/infer",{...order,summary_fields:{action_count:9}},token)).code,409);
  assert.equal((await s.call("admin/resolve",{request_id:order.request_id,evidence_id:"no",payload_digest:digest,settled_cents:0})).code,404);
  const before=(await s.call("admin/overview")).body;
  assert.equal(before.ledger_count,0);assert.equal(before.tenants[0].budget_remaining_cents,reason==="quota"?0:500);
  const {logs}=(await s.call("admin/audit?limit=100")).body;
  assert.equal(logs.filter(l=>l.event==="gateway.not_accepted").length,1);
  assert.ok(!JSON.stringify(logs).includes(order.request_id));
  if(reason==="quota")assert.equal(logs.filter(l=>l.event==="request.denied"&&l.ref==="402").length,attempts.length);
  await s.restart();
  const fresh=await s.login(staff);
  await s.call("admin/budget-db-status",{online:true});await s.call("admin/quota",{quota_cents:500});
  assert.deepEqual((await s.call(query,null,fresh)).body,receipt);
  assert.deepEqual((await s.call("gateway/infer",order,fresh)).body.receipt,receipt);
  assert.equal(s.count(),0);
  assert.equal((await s.call("gateway/infer",{...order,request_id:"manual-new"},fresh)).body.status,"settled");
  assert.equal(s.count(),1);
});

test("AC30B 已预占后即使冻结也不得把未知结果改记为未受理，普通错误没有凭证",async t=>{
  const s=await fixture(t,"uncertain");const token=await s.login(staff);
  const pending=await s.call("gateway/infer",order,token);
  assert.equal(pending.body.status,"needs_review");
  await s.call("admin/budget-db-status",{online:false});
  const repeat=await s.call("gateway/infer",order,token);
  assert.equal(repeat.body.status,"needs_review");assert.equal(repeat.body.receipt,undefined);
  const bad=await s.call("gateway/infer",{request_id:"incomplete"},token);
  assert.equal(bad.code,503);assert.equal(bad.body.receipt,undefined);
  assert.equal((await s.call("requests/incomplete",null,token)).code,404);
  assert.equal((await s.call("requests/order-private",null,token)).body.status,"needs_review");
  assert.equal(s.count(),1);
});
