import { test } from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtemp, copyFile, readFile, rename, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "node:http";
import { createEnterpriseServer } from "../src/app.mjs";
import { generateEd25519Keypair, randomToken, verifyEd25519Hex, policyCanonical, catalogEntryCanonical, sha256Hex } from "../src/crypto.mjs";

const identity = {tenant_id:"acme", subject:"staff", device_id:"desk-1"};
const payload = {request_id:"req-01", model:"intranet-qwen", confidential:true, summary_fields:{actual_pct:74,plan_pct:79}};
const ok = async () => ({ output:"落后计划 5 个百分点" });
const start = async (s) => {
  s.listen(0,"127.0.0.1");
  await once(s,"listening");
  return "http://127.0.0.1:" + s.address().port;
};
const stop = async (server) => {
  if (server.listening) await new Promise(resolve => server.close(resolve));
};
async function instance(t, extra={}) {
  const dir = await mkdtemp(join(tmpdir(), "rh-trial-test-"));
  const options = {
    mode:"trial", tenantId:"acme", adminToken:randomToken("admin"), database:join(dir,"data.db"), keypair:generateEd25519Keypair(),
    upstreamFn:ok, ...extra,
  };
  let ctx, url;
  const launch = async () => {
    ctx = createEnterpriseServer(options);
    await ctx.ready;
    url = await start(ctx.server);
  };
  const close = async () => {
    if (ctx) {
      await stop(ctx.server);
      await ctx.close?.();
      ctx = undefined;
    }
  };
  t.after(async () => {
    await close();
    await rm(dir, {force:true, recursive:true});
  });
  await launch();
  const call = async (path, body, bearer) => {
    const response = await fetch(url+"/v1"+path, {
      method:body ? "POST":"GET",
      headers:{"content-type":"application/json",...(bearer?{authorization:"Bearer "+bearer}:{})},
      body:body ? JSON.stringify(body):undefined, signal:AbortSignal.timeout(7000),
    });
    return {status:response.status, data:await response.json()};
  };
  const admin = (path,body) => call("/admin"+path,body,options.adminToken);
  const enroll = async (id=identity, role="工程") => {
    const r=await admin("/members",{...id,role,department:"测试组"});
    assert.equal(r.status,200);
  };
  const pair = async (id=identity) => {
    const r=await admin("/pair",id);
    assert.equal(r.status,200);
    return {...id,pairing_code:r.data.pairing_code};
  };
  const login = async (id=identity) => {
    const r=await call("/auth/issue",await pair(id));
    assert.equal(r.status,200);
    return r.data.credential_token;
  };
  const infer = (token, body=payload) => call("/gateway/infer",body,token);
  return {call,admin,enroll,pair,login,infer,close,launch,options,dir,get url(){return url;},get ctx(){return ctx;}};
}

test("T31/T32 trial requires admin pairing, binds one device, expires and invalidates sessions",async t=>{
  let now=1700000000000;
  const s=await instance(t,{now:()=>now});
  assert.equal((await s.call("/auth/issue",identity)).status,403);
  assert.equal((await s.admin("/members",{...identity,tenant_id:"other",role:"工程",department:"测试组"})).status,403);
  await s.enroll();
  const code=await s.pair();
  assert.equal((await s.call("/auth/issue",{...code,device_id:"other-device"})).status,403);
  const auth=await s.call("/auth/issue",code);
  assert.equal(auth.status,200);
  assert.equal((await s.call("/auth/issue",code)).status,403);
  const token=auth.data.credential_token;
  const policy=(await s.call("/policy",null,token)).data.policy;
  assert.equal(policy.role,"工程");
  assert.equal(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-policy-v1|"+policyCanonical(policy),policy.signature),true);
  assert.equal((await s.call("/admin/overview",null,token)).status,403);
  const oldPair=await s.pair();
  await s.enroll(identity,"财务");
  assert.equal((await s.call("/policy",null,token)).status,403);
  assert.equal((await s.call("/auth/issue",oldPair)).status,403);
  const fresh=await s.login();
  assert.equal((await s.call("/policy",null,fresh)).data.policy.role,"财务");
  assert.equal((await s.infer(fresh)).status,403);
  assert.equal((await s.call("/auth/logout",{},fresh)).status,200);
  assert.equal((await s.call("/policy",null,fresh)).status,401);
  const another=await s.login();
  const expiredCode=await s.pair();
  now+=1_800_000;
  assert.equal((await s.call("/policy",null,another)).status,401);
  assert.equal((await s.call("/auth/issue",expiredCode)).status,403);
  assert.equal((await s.admin("/revoke",{tenant_id:"acme"})).status,400);
  const final=await s.login();
  assert.equal((await s.admin("/revoke",{tenant_id:"acme",device_id:"desk-1"})).status,200);
  assert.equal((await s.call("/policy",null,final)).status,403);
  assert.equal((await s.admin("/pair",identity)).status,403);
});

test("T33 signed read-only catalog is role bound; pause and rollback are checked",async t=>{
  const s=await instance(t);
  await s.enroll();
  const token=await s.login();
  const catalog=await s.call("/skills/catalog",null,token);
  assert.equal(catalog.status,200);
  const entry=catalog.data.entries.find(e=>e.skill_id==="s-weekly");
  assert.equal(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-dist-catalog-v1|"+catalogEntryCanonical(entry),entry.signature),true);
  const path="/skills/package?skill_id=s-weekly&digest="+encodeURIComponent(entry.digest);
  const pack=await s.call(path,null,token);
  assert.equal(pack.status,200);
  assert.equal("sha256:"+sha256Hex(Buffer.from(pack.data.package_base64,"base64")),entry.digest);
  assert.equal((await s.call(path.replace("weekly","recon"),null,token)).status,403);
  assert.equal((await s.admin("/catalog",{skill_id:"s-weekly",version:"9.8.7",paused:false})).status,404);
  assert.equal((await s.admin("/catalog",{skill_id:"s-weekly",version:entry.version,paused:true})).status,200);
  assert.equal((await s.call(path,null,token)).status,403);
  assert.equal((await s.call(path,null,await s.login())).status,403);
  assert.equal((await s.admin("/catalog",{skill_id:"s-weekly",version:"1.0.0",paused:false})).status,200);
  const restored=await s.call("/skills/catalog",null,await s.login());
  assert.equal(restored.data.entries.find(e=>e.skill_id==="s-weekly").version,"1.0.0");
  assert.equal(restored.data.public_fallback,false);
});

test("AC34/V2-16 duplicate races charge once; distinct subjects cannot read a receipt; restart reuses it",async t=>{
  let count=0;
  const s=await instance(t,{initialBudgetCents:100,upstreamFn:async()=>{count++;return ok();}});
  await s.enroll();
  const token=await s.login();
  const responses=await Promise.all(Array.from({length:12},()=>s.infer(token)));
  assert.equal(count,1);
  assert.ok(responses.every(r=>r.status===200&&r.data.status==="settled"));
  assert.equal(responses.filter(r=>!r.data.reused).length,1);
  assert.equal((await s.infer(token,{...payload,summary_fields:{plan_pct:79,actual_pct:74}})).data.reused,true);
  assert.equal((await s.infer(token,{...payload,summary_fields:{actual_pct:75,plan_pct:79}})).status,409);
  assert.equal((await s.infer(token,{...payload,request_id:"req-02"})).status,402);
  const second={...identity,subject:"other",device_id:"desk-2"};
  await s.enroll(second);
  const another=await s.login(second);
  assert.equal((await s.call("/budget/query?request_id=req-01",null,another)).status,404);
  assert.equal((await s.infer(another)).status,409);
  await s.close();
  await s.launch();
  const renewed=await s.login();
  assert.equal((await s.call("/requests/req-01",null,renewed)).data.status,"settled");
  assert.equal((await s.infer(renewed)).data.reused,true);
  assert.equal(count,1);
  const overview=(await s.admin("/overview")).data;
  assert.equal(overview.tenants[0].budget_remaining_cents,0);
  assert.equal(overview.ledger_count,1);
  assert.equal(overview.settlements,1);
});

test("T34 uncertain result persists through freeze and restart; reconcile once without replay",async t=>{
  let count=0;
  const s=await instance(t,{upstreamFn:async()=>{count++;throw Error("UPSTREAM-RAW-PAYLOAD");}});
  await s.enroll();
  const token=await s.login();
  const pending=await s.infer(token);
  assert.equal(pending.status,202);
  assert.equal(pending.data.status,"needs_review");
  await s.admin("/budget-db-status",{online:false});
  assert.equal((await s.infer(token,{...payload,request_id:"next"})).status,503);
  await s.close(); await s.launch();
  const fresh=await s.login();
  assert.equal((await s.call("/budget/query?request_id=req-01",null,fresh)).data.status,"needs_review");
  assert.equal((await s.infer(fresh,{...payload,request_id:"next"})).status,503);
  await s.admin("/budget-db-status",{online:true});
  assert.equal((await s.infer(fresh)).status,202);
  const r=await s.call("/requests/req-01",null,fresh);
  const confirm={request_id:"req-01",payload_digest:r.data.payload_digest,settled_cents:60,evidence_id:"EV-12"};
  assert.equal((await s.admin("/resolve",{...confirm,payload_digest:"incorrect"})).status,409);
  assert.equal((await s.admin("/resolve",confirm)).status,200);
  assert.equal((await s.admin("/resolve",confirm)).status,200);
  assert.equal((await s.admin("/resolve",{...confirm,settled_cents:70})).status,409);
  assert.equal((await s.infer(fresh)).data.status,"settled");
  assert.equal((await s.admin("/overview")).data.tenants[0].budget_remaining_cents,49940);
  assert.equal(count,1);
  assert.ok(!JSON.stringify((await s.admin("/audit")).data).includes("UPSTREAM-RAW-PAYLOAD"));
});

test("AC36 restore old primary using independent journal; missing journal fails closed",async t=>{
  let count=0;
  const s=await instance(t,{upstreamFn:async()=>{count++;return ok();}});
  await s.enroll();
  const other={...identity,subject:"other",device_id:"desk-2"};
  await s.enroll(other);
  await s.close();
  const snapshot=join(s.dir,"old.db");
  await copyFile(s.options.database,snapshot);
  await s.launch();
  assert.equal((await s.infer(await s.login())).status,200);
  await s.admin("/revoke",{tenant_id:"acme",subject:"other"});
  await s.close();
  await copyFile(snapshot,s.options.database);
  await s.launch();
  assert.equal((await s.admin("/pair",other)).status,403);
  assert.equal((await s.infer(await s.login())).data.reused,true);
  assert.equal(count,1);
  await s.close();
  await rename(s.options.database+".journal.db",join(s.dir,"moved.db"));
  await assert.rejects(s.launch,/流水|冻结|恢复/);
});

test("T18/T19/T22 local-only structured gateway strips unapproved fields, rejects malformed values and ignores redirects",async t=>{
  const received=[];
  let redirect=false;
  const upstream=createServer(async(req,res)=>{
    const chunks=[];
    for await(const chunk of req) chunks.push(chunk);
    received.push({path:req.url,body:JSON.parse(Buffer.concat(chunks))});
    if(redirect) {
      res.writeHead(307,{location:"/other"}); res.end();return;
    }
    res.writeHead(200,{"content-type":"application/json"});
    res.end(JSON.stringify({choices:[{message:{content:"项目进度较计划落后 5 个百分点。"}}],usage:{prompt_tokens:11,completion_tokens:9}}));
  });
  const url=await start(upstream);
  t.after(()=>stop(upstream));
  const s=await instance(t,{upstreamFn:undefined,modelEndpoint:url+"/v1/chat/completions",modelName:"local-qwen"});
  await s.enroll();
  const token=await s.login();
  const marker="FORBIDDEN-CONTENT";
  assert.equal((await s.infer(token,{...payload,model:"cloud-approved"})).status,403);
  for(const invalid of ["74",[],null,101,-1,74.1,{path:marker}]) {
    assert.equal((await s.infer(token,{...payload,summary_fields:{plan_pct:79,actual_pct:invalid}})).status,400);
  }
  assert.equal(received.length,0);
  const r=await s.infer(token,{...payload,raw_prompt:marker,tools:[marker],history:[marker],summary_fields:{...payload.summary_fields,store:marker}});
  assert.equal(r.status,200);
  assert.equal(r.data.result.output,"项目进度较计划落后 5 个百分点。");
  assert.equal(received.length,1);
  assert.equal(received[0].path,"/v1/chat/completions");
  assert.ok(JSON.stringify(received).includes("74"));
  assert.ok(!JSON.stringify(received).includes(marker));
  redirect=true;
  const pending=await s.infer(token,{...payload,request_id:"req-02"});
  assert.equal(pending.status,202);
  assert.equal(received.length,2);
  const audit=JSON.stringify((await s.admin("/audit")).data);
  assert.ok(!audit.includes(marker)&&!audit.includes(token)&&!audit.includes(s.options.adminToken));
  await s.close();
  for(const path of [s.options.database,s.options.database+".journal.db"]){
    const bytes=await readFile(path);
    for(const secret of [token,s.options.adminToken,marker,r.data.result.output]) assert.ok(!bytes.includes(secret));
  }
});

test("trial refuses an unconfigured, public or ambiguous upstream and never silently falls back", async t=>{
  for(const endpoint of ["https://example.com/v1/chat/completions","http://localhost:8080/v1/chat/completions","http://127.0.0.1:9000/path","http://127.0.0.1:9000/v1/chat/completions?x=1"]){
    assert.throws(()=>createEnterpriseServer({mode:"trial",database:":memory:",adminToken:randomToken("admin"),modelEndpoint:endpoint,modelName:"qwen"}),/回环|地址/);
  }
  const s=await instance(t,{upstreamFn:undefined});
  await s.enroll();
  assert.equal((await s.infer(await s.login())).status,503);
  assert.equal((await s.admin("/overview")).data.ledger_count,0);
});

test("T36 second writer, mixed environments and ambiguous database settings are rejected", async t=>{
  const s=await instance(t);
  const invalid = [
    { ...s.options, mode:"demo", upstreamFn:undefined },
    { ...s.options, mode:undefined },
    { ...s.options, adminToken:undefined },
    { ...s.options, adminToken:"too-short" },
    { ...s.options, database:":memory:" },
    { ...s.options, postgres:{ service:"unused" } },
  ];
  for(const o of invalid) assert.throws(()=>createEnterpriseServer(o));
  assert.throws(()=>createEnterpriseServer(s.options),/已有企业服务/);
  await s.close();
  await s.launch();
  assert.equal((await s.admin("/overview")).data.storage,"sqlite");
});

test("T31/T32 role limits, reassignment, tenant scope and in-flight revocation stay effective",async t=>{
  let resolveModel, called;
  const observed = new Promise(resolve=>{ called=resolve; });
  const s=await instance(t,{upstreamFn:()=>{called(); return new Promise(resolve=>{resolveModel=resolve;});}});
  await s.enroll();
  const token=await s.login();
  assert.equal((await s.infer(token,{...payload,tenant_id:"other"})).status,403);
  const pending=s.infer(token);
  await observed;
  const current=(await s.admin("/overview")).data;
  assert.equal(current.pending[0].status,"reserved");
  assert.equal((await s.admin("/quota",{quota_cents:99})).status,400);
  const cfg=current.roles.find(x=>x.role==="工程").config;
  const update = config=>s.admin("/role",{role:"工程",config});
  assert.equal((await update({...cfg,allowed_skills:["s-recon"]})).status,400);
  assert.equal((await update({...cfg,offline_minutes:0,allowed_skills:["s-minutes"]})).status,200);
  resolveModel({output:"REDACTED-OUT"});
  const done=await pending;
  assert.equal(done.status,403);
  assert.ok(!JSON.stringify(done).includes("REDACTED-OUT"));
  const fresh=await s.login();
  const policy=(await s.call("/policy",null,fresh)).data.policy;
  assert.deepEqual(policy.allowed_skills,["s-minutes"]);
  assert.ok(policy.offline_lease_until<=Date.now());
  assert.equal((await s.infer(fresh)).status,403);
  assert.equal((await s.call("/requests/req-01",null,fresh)).data.status,"settled");
  assert.equal((await s.admin("/members",{...identity,subject:"another",role:"工程",department:"岗位"})).status,409);
  await s.admin("/revoke",{tenant_id:"acme",subject:identity.subject});
  assert.equal((await s.admin("/members",{...identity,role:"工程",department:"岗位"})).status,409);
});

test("T19/T34 timeout keeps hold and denies repeated side effects", async t=>{
  const wait=createServer((_req,res)=>{res.writeHead(200);res.write("{");});
  const base=await start(wait);
  t.after(async()=>{wait.closeAllConnections();await stop(wait);});
  const s=await instance(t,{upstreamFn:undefined,modelEndpoint:base+"/v1/chat/completions",modelName:"test",timeoutMs:80});
  await s.enroll();
  const token=await s.login();
  assert.equal((await s.infer(token)).status,202);
  assert.equal((await s.infer(token)).data.reused,true);
  assert.equal(s.ctx.getUpstreamCalls(),1);
  assert.equal((await s.admin("/overview")).data.reserved_cents,100);
});

test("T35 paired bundle includes pinned public key, HTTP close and no-store", async t=>{
  const s=await instance(t);
  await s.enroll();
  const code=await s.admin("/pair",identity);
  assert.equal(code.data.public_key_hex,s.ctx.publicKeyHex);
  const resp=await fetch(s.url+"/health",{headers:{connection:"close"}});
  assert.equal(resp.headers.get("connection"),"close");
  assert.equal(resp.headers.get("cache-control"),"no-store");
  assert.equal((await resp.json()).mode,"trial");
});

test("T32 两类岗位默认允许本机复核，规划需管理员独立启用",async t=>{
  const s=await instance(t);
  const rows=(await s.admin("/overview")).data.roles;
  for(const {role,config,baseline} of rows){
    assert.ok(config.allowed_tools.includes("validate_office_result"));
    assert.ok(!config.allowed_tools.includes("plan_office"));
    assert.ok(baseline.allowed_tools.includes("plan_office"));
    assert.equal((await s.admin("/role",{role,config:{...config,allowed_tools:baseline.allowed_tools}})).status,200);
    await s.enroll(identity,role);
    const policy=(await s.call("/policy",null,await s.login())).data.policy;
    assert.ok(policy.allowed_tools.includes("plan_office"));
  }
});
