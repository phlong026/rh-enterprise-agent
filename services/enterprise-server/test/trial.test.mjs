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
  for(const invalid of ["74",[],null,101,-1,74.123,{path:marker}]) {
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

test("T31 签名私钥仅以加密 PKCS#8 落盘，缺损时保持原绑定，不自动换钥",async t=>{
  const {DatabaseSync}=await import("node:sqlite");
  const secret=randomToken("synthetic-signing");
  const s=await instance(t,{keypair:undefined,signingPassphrase:secret});
  const trusted=s.ctx.publicKeyHex;
  await s.enroll();
  await s.close();
  const journal=s.options.database+".journal.db";
  for(const file of [s.options.database,journal]){
    const bytes=await readFile(file);
    assert.ok(!bytes.includes(secret)&&!bytes.includes("BEGIN PRIVATE KEY")&&!bytes.includes(s.options.adminToken));
  }
  assert.ok((await readFile(journal)).includes("BEGIN ENCRYPTED PRIVATE KEY"));
  await s.launch();
  assert.equal(s.ctx.publicKeyHex,trusted);
  const policy=(await s.call("/policy",null,await s.login())).data.policy;
  assert.equal(verifyEd25519Hex(trusted,"rh-policy-v1|"+policyCanonical(policy),policy.signature),true);
  await s.close();
  const mutate=(sql,...params)=>{
    const db=new DatabaseSync(journal);
    try { db.prepare(sql).run(...params); } finally {db.close();}
  };
  mutate("UPDATE rh_signer SET encrypted_key=? WHERE id=1","damaged");
  await assert.rejects(s.launch,/签名/);
  await s.close();
  mutate("DELETE FROM rh_signer WHERE id=1");
  await assert.rejects(s.launch,/签名/);
  await s.close();
  const db=new DatabaseSync(journal);
  try { assert.equal(db.prepare("SELECT COUNT(*) AS n FROM rh_signer").get().n,0); }
  finally { db.close(); }
});

test("T22 模型名单单独签名、按岗收窄并即时撤销，周报进度按整数基点判定",async t=>{
  const observations=[];
  const s=await instance(t,{upstreamFn:async data=>{observations.push(data);return ok();}});
  await s.enroll();
  const token=await s.login();
  const first=(await s.call("/model-policy",null,token)).data;
  const initial=(await s.call("/policy",null,token)).data.policy;
  assert.equal(first.role,initial.role);
  assert.equal(first.revocation_seq,initial.revocation_seq);
  assert.deepEqual(first.allowed_models,["intranet-qwen","local-llama"]);
  assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-model-policy-v1|工程|"+first.revocation_seq+"|intranet-qwen,local-llama",first.signature));
  const role=(await s.admin("/overview")).data.roles.find(item=>item.role==="工程");
  const update=allowed_models=>s.admin("/role",{role:role.role, config:{...role.config,allowed_models}});
  assert.equal((await update(["cloud-approved"])).status,400);
  assert.equal((await update(["local-llama"])).status,200);
  assert.equal((await s.call("/model-policy",null,token)).status,403);
  const fresh=await s.login();
  const narrowed=(await s.call("/model-policy",null,fresh)).data;
  assert.deepEqual(narrowed.allowed_models,["local-llama"]);
  assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-model-policy-v1|工程|"+narrowed.revocation_seq+"|local-llama",narrowed.signature));
  assert.equal((await s.infer(fresh)).status,403);
  const report=(actual_pct,plan_pct,status,request_id="pct")=>s.infer(fresh,{...payload,request_id,model:"local-llama",
    summary_fields:{plan_pct,actual_pct,status}});
  for(const value of [0.001,74.321,100.01,0.000001,"73.3",-0.01]){
    assert.equal((await report(value,79,"behind")).status,400);
  }
  const tooPrecise=await fetch(s.url+"/v1/gateway/infer",{
    method:"POST",headers:{"content-type":"application/json",authorization:"Bearer "+fresh},
    body:'{"request_id":"round","model":"local-llama","confidential":true,"summary_fields":{"plan_pct":100,"actual_pct":100.00000000000000001}}'
  });
  assert.equal(tooPrecise.status,400);
  assert.equal((await report(74.01,74,"behind")).status,400);
  assert.equal(observations.length,0);
  for(const [actual,plan,status] of [[74.1,79,"behind"],[0.29,0.29,"on_track"],[82.01,82,"ahead"],[0,100,"behind"]]){
    const issued=await report(actual,plan,status,"pct-"+observations.length);
    assert.equal(issued.status,200);
    assert.deepEqual(observations.at(-1).approvedSummary,{plan_pct:plan,actual_pct:actual,status});
  }
  assert.equal((await update([])).status,200);
  const none=await s.login();
  assert.equal((await s.infer(none,{...payload,model:"local-llama"})).status,403);
});

test("T22 模拟公网需显式演示授权且非保密，不能绕过岗位收窄",async t=>{
  const ctx=createEnterpriseServer({mode:"demo",adminToken:randomToken("admin")});
  await ctx.ready;
  const base=await start(ctx.server);
  t.after(async()=>{await stop(ctx.server);await ctx.close();});
  async function post(path,body,auth){
    const res=await fetch(base+"/v1/"+path,{method:"POST",headers:{"content-type":"application/json",authorization:"Bearer "+(auth??"")},body:JSON.stringify(body)});
    return {status:res.status,data:await res.json()};
  }
  const auth=async()=>(await post("auth/issue",{tenant_id:"ronghe-demo",subject:"alice",device_id:"dev-001"})).data.credential_token;
  const change=allowed_models=>post("admin/role",{role:"工程",config:{allowed_models,allowed_tools:[],allowed_skills:["s-weekly"],offline_minutes:30}},ctx.adminToken);
  const infer=(token,confidential)=>post("gateway/infer",{...payload,model:"cloud-approved",confidential},token);
  assert.equal((await infer(await auth(),false)).status,403);
  assert.equal((await change(["cloud-approved"])).status,200);
  const token=await auth();
  assert.equal((await infer(token,true)).status,403);
  assert.equal((await infer(token,false)).status,200);
  assert.equal((await change([])).status,200);
  assert.equal((await infer(await auth(),false)).status,403);
  assert.equal(ctx.getUpstreamCalls(),1);
});

test("T31 旧版专用库升级只接受管理员核对过的原始签名，失败不会写入新身份",async t=>{
  const {DatabaseSync}=await import("node:sqlite");
  const s=await instance(t);
  await s.enroll();
  const pin=s.ctx.publicKeyHex;
  await s.close();
  // 在测试新建的临时目录内模拟 v1 表结构，保留原成员和撤权流水。
  const prior=new DatabaseSync(s.options.database);
  try {
    prior.prepare("ATTACH DATABASE ? AS journal").run(s.options.database+".journal.db");
    prior.exec("BEGIN; DROP TABLE rh_skill_targets; DROP TABLE rh_signer_pin; DROP TABLE journal.rh_signer; UPDATE rh_profile SET revision=1; COMMIT;");
  } finally {prior.close();}
  await assert.rejects(s.launch,/旧库/);
  await s.close();
  s.options.expectedPublicKey="0".repeat(64);
  await assert.rejects(s.launch,/签名公钥/);
  s.options.expectedPublicKey=pin;
  await s.launch();
  assert.equal(s.ctx.publicKeyHex,pin);
  assert.ok(await s.login());
  await s.close();
  s.options.expectedPublicKey=undefined;
  await s.launch();
  assert.equal(s.ctx.publicKeyHex,pin);
});

test("T31 主库与流水分别核验公钥，不可静默替换整套签名记录",async t=>{
  const {DatabaseSync}=await import("node:sqlite");
  const s=await instance(t,{keypair:undefined,signingPassphrase:randomToken("signing")});
  await s.close();
  const db=new DatabaseSync(s.options.database);
  try { db.prepare("UPDATE rh_signer_pin SET public_key=? WHERE id=1").run("0".repeat(64)); }
  finally { db.close(); }
  await assert.rejects(s.launch,/签名公钥/);
});

test("T42 离线授权绑定企业、成员、设备和签名策略，并发领取只成功一次",async t=>{
  let clock=1_735_689_600_000;
  const s=await instance(t,{now:()=>clock});
  await s.enroll();
  const config=(await s.admin("/overview")).data.roles.find(item=>item.role==="工程").config;
  const changed=await s.admin("/role",{role:"工程",config:{...config,offline_minutes:7,allowed_skills:["s-minutes"]}});
  assert.equal(changed.status,200);
  const token=await s.login();
  clock+=60_000;
  const policy=(await s.call("/policy",null,token)).data.policy;
  const attempts=await Promise.all(Array.from({length:8},()=>s.call("/auth/offline",{},token)));
  assert.deepEqual(attempts.map(r=>r.status).sort(),[200,401,401,401,401,401,401,401]);
  const lease=attempts.find(r=>r.status===200).data;
  assert.deepEqual(Object.keys(lease).sort(),["device_id","issued_at","policy","signature","subject","tenant_id"]);
  const {tenant_id,subject,device_id,issued_at,signature}=lease;
  assert.deepEqual({tenant_id,subject,device_id},identity);
  assert.equal(issued_at,clock);
  assert.equal(lease.policy.offline_lease_until,clock+7*60_000);
  assert.equal(lease.policy.revocation_seq,changed.data.revocation_seq);
  assert.deepEqual(lease.policy.allowed_skills,["s-minutes"]);
  assert.deepEqual(lease.policy,policy);
  const canonical=["rh-offline-v1",tenant_id,subject,device_id,issued_at,policy.signature].join("|");
  assert.match(signature,/^[a-f0-9]{128}$/);
  assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,canonical,signature));
  assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-policy-v1|"+policyCanonical(policy),policy.signature));
  assert.equal(verifyEd25519Hex(s.ctx.publicKeyHex,canonical.replace(device_id,"desk-2"),signature),false);
  assert.equal((await s.call("/policy",null,token)).status,401);
  assert.equal((await s.call("/skills/catalog",null,token)).status,401);
  assert.equal((await s.infer(token)).status,401);
  assert.equal(s.ctx.getUpstreamCalls(),0);
  const audit=(await s.admin("/audit")).data.logs;
  assert.equal(audit.filter(row=>row.event==="auth.offline").length,1);
  for(const value of [token,signature,policy.signature,subject,device_id])assert.ok(!JSON.stringify(audit).includes(value));
  const fresh=await s.login();
  clock+=1_800_000-1500;
  const remaining=await s.call("/auth/offline",{},fresh);
  assert.equal(remaining.status,200);
  assert.equal(remaining.data.policy.offline_lease_until,clock+1500);
  assert.equal(remaining.data.policy.valid_until,clock+1500);
});

test("T42 零分钟策略、过期或撤销会话均不能离线，失败不消耗仍有效的在线授权",async t=>{
  let clock=1_735_689_600_000;
  const s=await instance(t,{now:()=>clock});
  await s.enroll();
  const stale=await s.login();
  const config=(await s.admin("/overview")).data.roles.find(item=>item.role==="工程").config;
  await s.admin("/role",{role:"工程",config:{...config,offline_minutes:0}});
  const disabled=await s.login();
  assert.equal((await s.call("/auth/offline",{},stale)).status,403);
  assert.equal((await s.call("/auth/offline",{},disabled)).status,403);
  assert.equal((await s.call("/policy",null,disabled)).status,200);
  await s.admin("/role",{role:"工程",config});
  const active=await s.login();
  assert.equal((await s.call("/auth/offline",{})).status,401);
  assert.equal((await s.call("/auth/offline",{},s.options.adminToken)).status,401);
  for (const body of [{...identity},{issued_at:clock},{offline_minutes:30},{policy:{}},{tenant_id:"other"}]) {
    assert.equal((await s.call("/auth/offline",body,active)).status,400);
  }
  assert.equal((await s.call("/auth/offline?device_id=desk-2",{},active)).status,400);
  assert.equal((await s.call("/policy",null,active)).status,200);
  clock+=1_800_000;
  assert.equal((await s.call("/auth/offline",{},active)).status,401);
  const loggedOut=await s.login();
  await s.call("/auth/logout",{},loggedOut);
  assert.equal((await s.call("/auth/offline",{},loggedOut)).status,401);
  const revoked=await s.login();
  await s.admin("/revoke",{tenant_id:identity.tenant_id,device_id:identity.device_id});
  assert.equal((await s.call("/auth/offline",{},revoked)).status,403);
  assert.equal((await s.admin("/audit")).data.logs.some(row=>row.event==="auth.offline"),false);
});

test("T42 仅管理员能签出当前最低有效序号，生成介质不改变策略或其他有效会话",async t=>{
  let clock=1_735_689_600_000;
  const s=await instance(t,{now:()=>clock});
  await s.enroll();
  const token=await s.login();
  const lease=(await s.call("/auth/offline",{},token)).data;
  const another={...identity,device_id:"desk-2"};
  await s.enroll(another);
  const revoked=await s.admin("/revoke",{tenant_id:identity.tenant_id,device_id:identity.device_id});
  const other=await s.login(another);
  assert.equal((await s.call("/admin/revocation-media",{})).status,403);
  assert.equal((await s.call("/admin/revocation-media",{},other)).status,403);
  assert.equal((await s.admin("/revocation-media",{tenant_id:"other"})).status,403);
  for(const body of [{revocation_seq:999},{issued_at:0},{expires_at:clock+9_000_000},{tenant_id:"acme"}]){
    assert.equal((await s.admin("/revocation-media",body)).status,400);
  }
  assert.equal((await s.admin("/revocation-media?revocation_seq=999",{})).status,400);
  const result=await s.admin("/revocation-media",{});
  assert.equal(result.status,200);
  assert.deepEqual(Object.keys(result.data).sort(),["expires_at","issued_at","revocation_seq","signature","tenant_id"]);
  const {tenant_id,issued_at,expires_at,revocation_seq,signature}=result.data;
  assert.equal(tenant_id,identity.tenant_id);
  assert.equal(revocation_seq,revoked.data.revocation_seq);
  assert.ok(revocation_seq>lease.policy.revocation_seq);
  assert.equal(issued_at,clock);
  assert.equal(expires_at,clock+1_800_000);
  const canonical=["rh-revocation-v1",tenant_id,revocation_seq,issued_at,expires_at].join("|");
  assert.match(signature,/^[a-f0-9]{128}$/);
  assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,canonical,signature));
  assert.equal(verifyEd25519Hex(s.ctx.publicKeyHex,canonical.replace(tenant_id,"another"),signature),false);
  clock+=1000;
  const again=(await s.admin("/revocation-media",{})).data;
  assert.equal(again.revocation_seq,revocation_seq);
  assert.equal(again.issued_at,clock);
  assert.notEqual(again.signature,signature);
  assert.equal((await s.call("/policy",null,other)).status,200);
  assert.equal((await s.admin("/overview")).data.revocation_seq,revocation_seq);
  const audit=(await s.admin("/audit")).data.logs;
  assert.equal(audit.filter(row=>row.event==="admin.revocation_media").length,2);
  assert.ok(!JSON.stringify(audit).includes(signature));
  await s.close();await s.launch();
  assert.equal((await s.admin("/revocation-media",{})).data.revocation_seq,revocation_seq);
  assert.equal((await s.call("/auth/offline",{},token)).status,401);
  assert.equal((await s.admin("/audit")).data.logs.filter(row=>row.event==="auth.offline").length,1);
});

test("T42 转离线后在途模型仅结算，旧会话不可读取结果，账号停用后禁止再领",async t=>{
  const started=Promise.withResolvers(),reply=Promise.withResolvers();
  const s=await instance(t,{upstreamFn:()=>{started.resolve();return reply.promise;}});
  await s.enroll();
  const token=await s.login();
  const pending=s.infer(token);
  await Promise.race([started.promise,pending.then(()=>assert.fail("请求应已进入本机模型"))]);
  let offline;
  try {offline=await s.call("/auth/offline",{},token);}
  finally {reply.resolve({output:"synthetic-result"});}
  const response=await pending;
  assert.equal(offline.status,200);
  assert.equal(response.status,401);
  assert.ok(!JSON.stringify(response).includes("synthetic-result"));
  assert.equal((await s.call("/requests/req-01",null,token)).status,401);
  const replacement=await s.login();
  assert.equal((await s.call("/requests/req-01",null,replacement)).data.status,"settled");
  assert.equal(s.ctx.getUpstreamCalls(),1);
  await s.admin("/revoke",{tenant_id:identity.tenant_id,subject:identity.subject});
  assert.equal((await s.call("/auth/offline",{},replacement)).status,403);
});

test("T35 诊断仅允许管理员手动获取固定数字与流水状态，拒绝筛选、跨部门和自动请求",async t=>{
  const id={tenant_id:"TENANT-MARKER",subject:"ACCOUNT-MARKER",device_id:"DEVICE-MARKER"};
  const s=await instance(t,{tenantId:id.tenant_id});
  await s.enroll(id);
  const employee=await s.login(id);
  const route="/diagnostics",manual={manual:true};
  assert.equal((await s.call("/admin"+route,manual)).status,403);
  assert.equal((await s.call("/admin"+route,manual,employee)).status,403);
  assert.equal((await s.admin(route)).status,404);
  for(const value of [{},{manual:false},{manual:"true"},{manual:1},{...manual,fields:["subject"]}]){
    assert.equal((await s.admin(route,value)).status,400);
  }
  for(const value of [{department:"other"},{subject:id.subject},{tenant_id:"other"}]){
    assert.equal((await s.admin(route,{...manual,...value})).status,403);
  }
  assert.equal((await s.admin(route+"?department=other",manual)).status,400);
  const audit=async()=> (await s.admin("/audit")).data.logs.filter(row=>row.event==="admin.diagnostics");
  await s.admin("/overview");assert.equal((await audit()).length,0);
  const result=await s.admin(route,manual);
  assert.equal(result.status,200);
  assert.deepEqual(result.data,{format_version:1,schema_version:4,revocation_seq:2,users:1,devices:1,
    denied_requests:5,ledger:{frozen:false,reserved:0,needs_review:0,settled:0}});
  const exported=await audit();
  assert.equal(exported.length,1);
  assert.equal(exported[0].ref,"");
  assert.equal((await s.call("/policy",null,employee)).status,200);
  assert.equal(s.ctx.getUpstreamCalls(),0);
});

test("T35 植入账号、原文、绝对路径、凭证、模型回复及查单标记均不进入诊断",async t=>{
  const id={tenant_id:"TENANT-MARKER",subject:"ACCOUNT-MARKER",device_id:"DEVICE-MARKER"};
  const upstream=Promise.withResolvers(),release=Promise.withResolvers();
  const s=await instance(t,{tenantId:id.tenant_id,upstreamFn:async({approvedSummary})=>{
    if(approvedSummary.actual_pct===61){upstream.resolve();return release.promise;}
    if(approvedSummary.actual_pct===62)throw Error("UNKNOWN-UPSTREAM-MARKER");
    return {output:"MODEL-OUTPUT-MARKER",usage:{details:"MODEL-USAGE-MARKER"}};
  }});
  const enrolled=await s.admin("/members",{...id,role:"工程",department:"DEPT-MARKER"});
  assert.equal(enrolled.status,200);
  const grant=await s.pair(id);
  const employee=(await s.call("/auth/issue",grant)).data.credential_token;
  const invoke=n=>s.infer(employee,{...payload,request_id:"REQUEST-MARKER-"+n,raw_prompt:"DOCUMENT-MARKER",
    tools:[{path:"/absolute/project/secret.docx"}],summary_fields:{actual_pct:n,plan_pct:80}});
  const settled=await invoke(60);
  assert.equal(settled.status,200);
  assert.equal(settled.data.result.output,"MODEL-OUTPUT-MARKER");
  assert.equal(settled.data.usage.details,"MODEL-USAGE-MARKER");
  const pending=await invoke(62);
  assert.equal(pending.status,202);
  const inFlight=invoke(61);
  await Promise.race([upstream.promise,inFlight.then(()=>assert.fail("应有在途请求"))]);
  const report=async()=>{
    const r=await s.admin("/diagnostics",{manual:true});
    assert.equal(r.status,200);
    const output=JSON.stringify(r.data);
    for(const marker of ["MARKER","/absolute/",s.options.database,s.options.adminToken,grant.pairing_code,employee,
      settled.data.payload_digest,pending.data.payload_digest,s.ctx.publicKeyHex,"intranet-qwen","工程"])assert.ok(!output.includes(marker));
    return r.data;
  };
  let before;
  try{
    await s.admin("/budget-db-status",{online:false});
    before=await report();
  }finally{release.resolve({output:"MODEL-LATE-MARKER"});}
  assert.equal((await inFlight).status,200);
  assert.deepEqual(before,{format_version:1,schema_version:4,revocation_seq:2,users:1,devices:1,
    denied_requests:0,ledger:{frozen:true,reserved:1,needs_review:1,settled:1}});
  const resolved=await s.admin("/resolve",{request_id:pending.data.request_id,payload_digest:pending.data.payload_digest,
    settled_cents:0,evidence_id:"EVIDENCE-MARKER"});
  assert.equal(resolved.status,200);
  assert.deepEqual((await report()).ledger,{frozen:true,reserved:0,needs_review:0,settled:3});
  assert.equal(s.ctx.getUpstreamCalls(),3);
});

test("P6 两类岗位的项目资料、项目记忆与两项只读调度权限都需逐项启用",async t=>{
  const s=await instance(t);
  const optional=["project_library","project_memory","task_status","recent_drafts"];
  for(const {role,baseline,config} of (await s.admin("/overview")).data.roles){
    await s.enroll(identity,role);
    for(const name of optional){
      assert.ok(baseline.allowed_tools.includes(name));
      assert.ok(!config.allowed_tools.includes(name));
    }
    const initial=await s.login();
    const first=(await s.call("/policy",null,initial)).data.policy;
    assert.deepEqual(first.allowed_tools.filter(tool=>optional.includes(tool)),[]);
    for(const name of optional){
      const changed=await s.admin("/role",{role,config:{...config,allowed_tools:[...config.allowed_tools,name]}});
      assert.equal(changed.status,200);
      assert.equal((await s.call("/policy",null,initial)).status,403);
      const p=(await s.call("/policy",null,await s.login())).data.policy;
      assert.deepEqual(p.allowed_tools.filter(tool=>optional.includes(tool)),[name]);
      assert.equal(p.revocation_seq,changed.data.revocation_seq);
      assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-policy-v1|"+policyCanonical(p),p.signature));
    }
    assert.equal((await s.admin("/role",{role,config:{...config,allowed_tools:["project_write"]}})).status,400);
    assert.equal((await s.admin("/role",{role,config})).status,200);
  }
});

test("T33 员工和设备试投逐级覆盖，只有命中版本能下载，旧快照重放后仍可回滚和撤销",async t=>{
  const s=await instance(t);
  const secondary={...identity,device_id:"desk-2"};
  const peer={...identity,subject:"peer",device_id:"desk-3"};
  for(const id of [identity,secondary,peer])await s.enroll(id);
  const old=join(s.dir,"old-main.db");
  await s.close();await copyFile(s.options.database,old);await s.launch();
  const catalog=async id=>{
    const token=await s.login(id);
    const response=await s.call("/skills/catalog",null,token);
    assert.equal(response.status,200);
    const entries=response.data.entries.filter(entry=>entry.skill_id==="s-weekly");
    assert.equal(entries.length,1);
    assert.ok(verifyEd25519Hex(s.ctx.publicKeyHex,"rh-dist-catalog-v1|"+catalogEntryCanonical(entries[0]),entries[0].signature));
    return {token,entry:entries[0]};
  };
  const pilot={subject:identity.subject,skill_id:"s-weekly",version:"1.0.0"};
  const grant=await catalog(identity);
  assert.equal(grant.entry.version,"2.0.0");
  const active=await s.admin("/pilot",pilot);
  assert.equal(active.status,200);
  assert.equal((await s.call("/policy",null,grant.token)).status,403);
  const selected=await catalog(identity);
  assert.equal(selected.entry.version,"1.0.0");
  assert.equal((await catalog(secondary)).entry.version,"1.0.0");
  assert.equal((await catalog(peer)).entry.version,"2.0.0");
  const download=entry=>s.call("/skills/package?skill_id=s-weekly&digest="+encodeURIComponent(entry.digest),null,selected.token);
  assert.equal((await download(grant.entry)).status,409);
  assert.equal((await download(selected.entry)).status,200);
  const device={...pilot,device_id:secondary.device_id,version:"2.0.0"};
  const overridden=await s.admin("/pilot",device);
  assert.equal(overridden.data.revocation_seq,active.data.revocation_seq+1);
  assert.equal((await catalog(identity)).entry.version,"1.0.0");
  assert.equal((await catalog(secondary)).entry.version,"2.0.0");
  await s.close();await copyFile(old,s.options.database);await s.launch();
  assert.equal((await catalog(identity)).entry.version,"1.0.0");
  assert.equal((await catalog(secondary)).entry.version,"2.0.0");
  const ov=(await s.admin("/overview")).data;
  assert.deepEqual(ov.pilot_targets,[{...pilot,device_id:""},device]);
  assert.equal(ov.revocation_seq,overridden.data.revocation_seq);
  assert.equal((await s.admin("/pilot",{...device,version:"1.0.0"})).status,200);
  assert.equal((await catalog(secondary)).entry.version,"1.0.0");
  assert.equal((await s.admin("/pilot",{...device,version:null})).status,200);
  assert.equal((await s.admin("/pilot",{...pilot,version:null})).status,200);
  assert.equal((await catalog(secondary)).entry.version,"2.0.0");
  assert.deepEqual((await s.admin("/overview")).data.pilot_targets,[]);
  assert.equal((await s.admin("/audit")).data.logs.filter(row=>row.event==="admin.pilot").length,5);
});

test("T33 试投不能绕过岗位、停用、企业暂停、设备归属或管理员权限",async t=>{
  const s=await instance(t);
  const finance={...identity,subject:"cashier",device_id:"desk-2"};
  await s.enroll();await s.enroll(finance,"财务");
  const employee=await s.login();
  const pilot={subject:identity.subject,skill_id:"s-weekly",version:"1.0.0"};
  assert.equal((await s.call("/admin/pilot",pilot,employee)).status,403);
  assert.equal((await s.admin("/pilot",{...pilot,subject:finance.subject})).status,403);
  assert.equal((await s.admin("/pilot",{...pilot,device_id:finance.device_id})).status,403);
  assert.equal((await s.admin("/pilot",{...pilot,version:"4.1.0"})).status,404);
  assert.equal((await s.admin("/pilot",{...pilot,device_id:""})).status,400);
  assert.equal((await s.admin("/pilot",{...pilot,extra:true})).status,400);
  assert.equal((await s.admin("/pilot",pilot)).status,200);
  const global=paused=>s.admin("/catalog",{skill_id:"s-weekly",version:"2.0.0",paused});
  assert.equal((await global(true)).status,200);
  const allowed=async()=> (await s.call("/skills/catalog",null,await s.login())).data.entries.map(e=>e.skill_id);
  assert.ok(!(await allowed()).includes("s-weekly"));
  assert.equal((await s.admin("/pilot",pilot)).status,403);
  assert.equal((await global(false)).status,200);
  const role=(await s.admin("/overview")).data.roles.find(r=>r.role==="工程");
  await s.admin("/role",{role:"工程",config:{...role.config,allowed_skills:["s-minutes"]}});
  assert.ok(!(await allowed()).includes("s-weekly"));
  assert.equal((await s.admin("/pilot",pilot)).status,403);
  assert.equal((await s.admin("/pilot",{...pilot,version:null})).status,200);
  await s.admin("/role",{role:"工程",config:role.config});
  await s.admin("/revoke",{tenant_id:"acme",device_id:identity.device_id});
  assert.equal((await s.admin("/pilot",{...pilot,device_id:identity.device_id})).status,403);
  assert.equal((await s.admin("/pilot",pilot)).status,403);
});

test("T42 冷启包明确绑定企业、设备挑战、试投版本、规则工具、最小技能范围及同序号撤权介质",async t=>{
  const now=1_735_689_600_000;
  const s=await instance(t,{now:()=>now});
  await s.enroll();
  const role=(await s.admin("/overview")).data.roles.find(r=>r.role==="工程");
  await s.admin("/role",{role:"工程",config:{...role.config,allowed_tools:role.baseline.allowed_tools,offline_minutes:8}});
  const change=await s.admin("/pilot",{subject:identity.subject,device_id:identity.device_id,skill_id:"s-weekly",version:"1.0.0"});
  const employee=await s.login();
  const request={subject:identity.subject,device_id:identity.device_id,challenge:"ab".repeat(32),skills:["s-weekly","s-minutes"]};
  const result=await s.admin("/offline-kit",request);
  assert.equal(result.status,200);
  const kit=result.data;
  assert.deepEqual(Object.keys(kit).sort(),["challenge","edition","grant","mode","packages","revocation","signature"]);
  assert.equal(kit.edition,"air_gapped");assert.equal(kit.mode,"rules_only");assert.equal(kit.challenge,request.challenge);
  const {grant,revocation,packages}=kit, key=s.ctx.publicKeyHex;
  assert.deepEqual(Object.keys(grant).sort(),["device_id","issued_at","policy","signature","subject","tenant_id"]);
  for(const field of ["subject","tenant_id","device_id"])assert.equal(grant[field],identity[field]);
  assert.equal(grant.issued_at,now);
  assert.equal(grant.policy.valid_until,now+8*60_000);
  assert.equal(grant.policy.offline_lease_until,grant.policy.valid_until);
  assert.equal(grant.policy.revocation_seq,change.data.revocation_seq);
  assert.deepEqual(grant.policy.allowed_skills,["s-minutes","s-weekly"]);
  assert.deepEqual(grant.policy.allowed_tools,["inspect_table_header","validate_office_result"]);
  assert.equal(revocation.tenant_id,identity.tenant_id);
  assert.equal(revocation.revocation_seq,grant.policy.revocation_seq);
  assert.equal(revocation.issued_at,now);assert.equal(revocation.expires_at,now+1_800_000);
  assert.ok(verifyEd25519Hex(key,"rh-policy-v1|"+policyCanonical(grant.policy),grant.policy.signature));
  assert.ok(verifyEd25519Hex(key,["rh-offline-v1",grant.tenant_id,grant.subject,grant.device_id,now,grant.policy.signature].join("|"),grant.signature));
  assert.ok(verifyEd25519Hex(key,["rh-revocation-v1",revocation.tenant_id,revocation.revocation_seq,now,revocation.expires_at].join("|"),revocation.signature));
  assert.deepEqual(packages.map(p=>[p.entry.skill_id,p.entry.version]),[["s-minutes","2.0.0"],["s-weekly","1.0.0"]]);
  for(const pack of packages){
    const online=await s.call("/skills/package?skill_id="+pack.entry.skill_id+"&digest="+encodeURIComponent(pack.entry.digest),null,employee);
    assert.deepEqual(pack,online.data);
    assert.ok(verifyEd25519Hex(key,"rh-dist-catalog-v1|"+catalogEntryCanonical(pack.entry),pack.entry.signature));
    assert.ok(verifyEd25519Hex(key,"rh-enterprise-skill-v1|"+pack.pack_digest,pack.pack_signature));
  }
  const canonical=["rh-isolated-kit-v1","air_gapped","rules_only",request.challenge,grant.signature,revocation.signature,
    packages.map(p=>p.entry.signature+":"+p.pack_signature).join(",")].join("|");
  assert.ok(verifyEd25519Hex(key,canonical,kit.signature));
  assert.equal(verifyEd25519Hex(key,canonical.replace(request.challenge,"cd".repeat(32)),kit.signature),false);
  const encoded=JSON.stringify(kit);
  assert.ok(Buffer.byteLength(encoded)<=96*1024);
  for(const marker of [key,employee,s.options.adminToken,"plan_office","project_memory","task_status","allowed_models","credential_token"])assert.ok(!encoded.includes(marker));
  const single=await s.admin("/offline-kit",{...request,skills:["s-minutes"],challenge:"cd".repeat(32)});
  assert.deepEqual(single.data.grant.policy.allowed_skills,["s-minutes"]);
  assert.equal(single.data.packages.length,1);
  assert.equal((await s.admin("/overview")).data.revocation_seq,change.data.revocation_seq);
  const logs=(await s.admin("/audit")).data.logs;
  assert.equal(logs.filter(row=>row.event==="admin.offline_kit").length,2);
  for(const marker of [request.challenge,kit.signature,identity.device_id,identity.subject])assert.ok(!JSON.stringify(logs).includes(marker));
  assert.equal(s.ctx.getUpstreamCalls(),0);
});

test("T42 冷启包拒绝无挑战、空选、越权、错误归属、缺工具、暂停、停用和零租期",async t=>{
  const s=await instance(t);
  await s.enroll();
  const device={...identity,subject:"money",device_id:"financial-device"};
  await s.enroll(device,"财务");
  const body={subject:identity.subject,device_id:identity.device_id,challenge:"7e".repeat(32),skills:["s-weekly"]};
  const issue=override=>s.admin("/offline-kit",{...body,...override});
  assert.equal((await s.call("/admin/offline-kit",body,await s.login())).status,403);
  for(const challenge of [null,undefined,7,"4".repeat(63),"F".repeat(64),"x".repeat(64),"8".repeat(65)])assert.equal((await issue({challenge})).status,400);
  for(const skills of [null,undefined,[],["s-weekly","s-weekly"],"s-weekly",[{}],["unknown"],["s-recon","s-weekly","s-minutes","s-monthly"]]){
    assert.equal((await issue({skills})).status,400);
  }
  for(const key of ["allowed_tools","ttl","policy","public_key_hex","tenant_id"])assert.equal((await issue({[key]:key==="tenant_id"?"acme":"x"})).status,400);
  assert.equal((await s.admin("/offline-kit?mode=online",body)).status,400);
  assert.equal((await issue({device_id:device.device_id})).status,403);
  assert.equal((await issue({skills:["s-recon"]})).status,403);
  assert.equal((await issue({subject:device.subject,device_id:device.device_id,skills:["s-recon"]})).status,200);
  const role=(await s.admin("/overview")).data.roles.find(item=>item.role==="工程");
  const set=config=>s.admin("/role",{role:"工程",config:{...role.config,...config}});
  await set({allowed_tools:["validate_office_result"]});
  assert.equal((await issue({})).status,403);
  const minutes=await issue({skills:["s-minutes"]});
  assert.equal(minutes.status,200);
  assert.deepEqual(minutes.data.grant.policy.allowed_tools,["validate_office_result"]);
  await set({allowed_tools:["inspect_table_header"]});
  assert.equal((await issue({skills:["s-minutes"]})).status,403);
  await set({allowed_skills:["s-minutes"]});
  assert.equal((await issue({})).status,403);
  await set({offline_minutes:0});
  assert.equal((await issue({})).status,403);
  await set({});
  await s.admin("/catalog",{skill_id:"s-weekly",version:"2.0.0",paused:true});
  assert.equal((await issue({})).status,403);
  await s.admin("/revoke",{tenant_id:"acme",subject:identity.subject});
  assert.equal((await issue({skills:["s-minutes"]})).status,403);
  assert.equal(s.ctx.getUpstreamCalls(),0);
});

test("T08 AC08B 强制技能由岗位签名策略绑定，重启和离线复用同一版本，撤销后旧会话失效",async t=>{
  const s=await instance(t);
  await s.enroll();
  const getConfig=async()=> (await s.admin("/overview")).data.roles.find(item=>item.role==="工程").config;
  const initial=await getConfig();
  const first=await s.login();
  const old=(await s.call("/policy",null,first)).data.policy;
  assert.match(old.policy_version,/^trial-1-工程-r\d+-[0-9a-f]{16}$/);
  const before=(await s.call("/skills/catalog",null,first)).data.entries;
  const enabled=await s.admin("/role",{role:"工程",config:{...initial,mandatory_skills:["s-weekly","s-minutes"]}});
  assert.equal(enabled.status,200);
  assert.deepEqual((await getConfig()).mandatory_skills,["s-minutes","s-weekly"]);
  assert.equal((await s.call("/policy",null,first)).status,403);
  await s.close();
  await s.launch();
  const current=await s.login();
  const policy=(await s.call("/policy",null,current)).data.policy;
  assert.equal(policy.revocation_seq,enabled.data.revocation_seq);
  assert.match(policy.policy_version,/^trial-2-工程-r\d+-[0-9a-f]{16}-required:s-minutes,s-weekly$/);
  const verify=p=>verifyEd25519Hex(s.ctx.publicKeyHex,"rh-policy-v1|"+policyCanonical(p),p.signature);
  assert.ok(verify(policy));
  assert.ok(!verify({...policy,policy_version:policy.policy_version.replace("-required:s-minutes,s-weekly","")}));
  assert.deepEqual((await s.call("/skills/catalog",null,current)).data.entries,before);
  const lease=await s.call("/auth/offline",{},current);
  assert.equal(lease.status,200);
  assert.equal(lease.data.policy.policy_version,policy.policy_version);
  assert.ok(verify(lease.data.policy));
  const request={subject:identity.subject,device_id:identity.device_id,challenge:"cd".repeat(32),skills:["s-weekly"]};
  const subset=await s.admin("/offline-kit",request);
  assert.equal(subset.status,200);
  assert.match(subset.data.grant.policy.policy_version,/-required:s-weekly$/);
  assert.deepEqual(subset.data.grant.policy.allowed_skills,["s-weekly"]);
  assert.ok(verify(subset.data.grant.policy));
  const oldClient={...initial};delete oldClient.mandatory_skills;
  assert.equal((await s.admin("/role",{role:"工程",config:{...oldClient,offline_minutes:10}})).status,200);
  assert.deepEqual((await getConfig()).mandatory_skills,["s-minutes","s-weekly"]);
  const paused=await s.admin("/catalog",{skill_id:"s-weekly",version:"2.0.0",paused:true});
  assert.equal(paused.status,200);
  const afterPause=(await s.call("/policy",null,await s.login())).data.policy;
  assert.match(afterPause.policy_version,/-required:s-minutes$/);
  assert.deepEqual(afterPause.allowed_skills,["s-minutes"]);
  assert.equal((await s.admin("/offline-kit",request)).status,403);
  const restored=await s.admin("/catalog",{skill_id:"s-weekly",version:"2.0.0",paused:false});
  assert.equal(restored.status,200);
  const prior=await s.login();
  assert.match((await s.call("/policy",null,prior)).data.policy.policy_version,/-required:s-minutes,s-weekly$/);
  const changed=await s.admin("/role",{role:"工程",config:{...initial,mandatory_skills:[]}});
  assert.ok(changed.data.revocation_seq>restored.data.revocation_seq);
  assert.equal((await s.call("/policy",null,prior)).status,403);
  assert.match((await s.call("/policy",null,await s.login())).data.policy.policy_version,/^trial-1-/);
  assert.deepEqual((await getConfig()).mandatory_skills,[]);
});

test("T08 AC08B 强制项只能从同岗位已授权技能明确选择，不接受个人、跨岗、重复或隐式解除",async t=>{
  const s=await instance(t);
  await s.enroll();
  const initial=(await s.admin("/overview")).data;
  const config=initial.roles.find(item=>item.role==="工程").config;
  const body={role:"工程",config:{...config,mandatory_skills:["s-weekly"]}};
  const employee=await s.login();
  assert.equal((await s.call("/admin/role",body,employee)).status,403);
  for(const mandatory_skills of [null,"s-weekly",true,["personal-s-weekly"],["s-recon"],["s-weekly","s-weekly"],["s-weekly,s-minutes"],[{}]]){
    assert.equal((await s.admin("/role",{role:"工程",config:{...config,mandatory_skills}})).status,400);
  }
  assert.equal((await s.admin("/role",{role:"工程",config:{...body.config,allowed_skills:["s-minutes"]}})).status,400);
  assert.equal((await s.admin("/overview")).data.revocation_seq,initial.revocation_seq);
  const success=await s.admin("/role",body);
  assert.equal(success.status,200);
  const older={...config,allowed_skills:["s-minutes"]};delete older.mandatory_skills;
  assert.equal((await s.admin("/role",{role:"工程",config:older})).status,400);
  assert.equal((await s.admin("/overview")).data.revocation_seq,success.data.revocation_seq);
  const kit=await s.admin("/offline-kit",{subject:identity.subject,device_id:identity.device_id,
    challenge:"ab".repeat(32),skills:["s-minutes"]});
  assert.equal(kit.status,200);
  assert.match(kit.data.grant.policy.policy_version,/^trial-1-/);
});
