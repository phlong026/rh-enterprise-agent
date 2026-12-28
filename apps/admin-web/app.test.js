// 管理台联调测试：真实对接 @rh/enterprise-server 验证总览、撤权、冻结与 403 鉴权拒绝。
import test from "node:test";
import assert from "node:assert/strict";
import { createEnterpriseServer } from "../../services/enterprise-server/src/app.mjs";
import { fetchAudit, fetchOverview, revokeTarget, setBudgetDbOnline } from "./app.js";

test("T35 管理台可拉取总览/审计、执行撤权与冻结，普通令牌被拒", async () => {
  const ctx = createEnterpriseServer({ mode: "demo", adminToken: "adm-test-only" });
  await new Promise((resolve) => ctx.server.listen(0, "127.0.0.1", resolve));
  const { port } = ctx.server.address();
  const baseUrl = `http://127.0.0.1:${port}`;
  try {
    await assert.rejects(() => fetchOverview(baseUrl, "not-admin"), /管理员/);

    const ov = await fetchOverview(baseUrl, "adm-test-only");
    assert.equal(ov.revocation_seq, 1);
    assert.equal(ov.budget_db_online, true);

    const rev = await revokeTarget(baseUrl, "adm-test-only", {
      tenant_id: "ronghe-demo",
      subject: "alice",
    });
    assert.equal(rev.revocation_seq, 2);

    const frozen = await setBudgetDbOnline(baseUrl, "adm-test-only", false);
    assert.equal(frozen.budget_db_online, false);

    const au = await fetchAudit(baseUrl, "adm-test-only");
    assert.ok(au.logs.length >= 2);
  } finally {
    await new Promise((resolve) => ctx.server.close(resolve));
  }
});

test("T35 只在同源管理台配置令牌，配对、技能、对账工具均可加载", async t => {
  const ctx = createEnterpriseServer({ mode:"demo", adminToken:"demo-test-admin" });
  await ctx.ready;
  await new Promise(resolve => ctx.server.listen(0,"127.0.0.1",resolve));
  t.after(async()=>{
    await new Promise(resolve=>ctx.server.close(resolve));
    await ctx.close();
  });
  const base = "http://127.0.0.1:" + ctx.server.address().port;
  const page = await fetch(base+"/admin/");
  assert.equal(page.status,200);
  assert.match(page.headers.get("content-security-policy"), /connect-src 'self'/);
  assert.equal(page.headers.get("access-control-allow-origin"),null);
  const html=await page.text();
  assert.ok(!html.includes("api-base")&&!html.includes("demo-test-admin"));
  for (const id of ["admin-token","member","skill-list","pending","copy-pair","public-key"]) assert.ok(html.includes('id="'+id+'"'));
  const css=await fetch(base+"/admin/style.css");
  assert.match(css.headers.get("content-type"),/^text\/css/);
  const script=await fetch(base+"/admin/app.js");
  assert.match(script.headers.get("content-type"),/^text\/javascript/);
  const js=await script.text();
  assert.ok(!/localStorage|sessionStorage|innerHTML/.test(js));
  assert.equal((await fetch(base+"/admin/app.test.js")).status,404);
  const auth=await fetch(base+"/v1/admin/overview",{headers:{authorization:"Bearer demo-test-admin"}});
  assert.equal((await auth.json()).mode,"demo");
});

test("T42 管理台只在显式操作后请求当前企业撤权介质，复制时拒绝混入额外字段或过期数据",async t=>{
  const {mkdtemp,rm}=await import("node:fs/promises");
  const {tmpdir}=await import("node:os");
  const {join}=await import("node:path");
  const {randomToken,generateEd25519Keypair}=await import("../../services/enterprise-server/src/crypto.mjs");
  const {issueRevocationMedia,mediaText}=await import("./app.js");
  const folder=await mkdtemp(join(tmpdir(),"rh-admin-offline-"));
  const admin=randomToken("trial");
  const ctx=createEnterpriseServer({mode:"trial",tenantId:"demo-company",adminToken:admin,
    database:join(folder,"data.db"),keypair:generateEd25519Keypair()});
  t.after(async()=>{
    if(ctx.server.listening)await new Promise(resolve=>ctx.server.close(resolve));
    await ctx.close();
    await rm(folder,{recursive:true,force:true});
  });
  await ctx.ready;
  await new Promise(resolve=>ctx.server.listen(0,"127.0.0.1",resolve));
  const base="http://127.0.0.1:"+ctx.server.address().port;
  const html=await (await fetch(base+"/admin/")).text();
  for(const name of ["generate-media","media-panel","copy-media","media-json","hide-media"])assert.ok(html.includes('id="'+name+'"'));
  const overview=await fetchOverview(base,admin);
  assert.equal((await fetchAudit(base,admin)).logs.length,0);
  await assert.rejects(()=>issueRevocationMedia(base,"not-authorized"),/管理员/);
  const data=await issueRevocationMedia(base,admin);
  const text=mediaText(data,overview,Date.now());
  assert.deepEqual(JSON.parse(text),data);
  assert.ok(!text.includes(admin));
  assert.throws(()=>mediaText({...data,pairing_code:"ignore"},overview,Date.now()),/无效/);
  assert.throws(()=>mediaText({...data,signature:""},overview,Date.now()),/无效/);
  assert.throws(()=>mediaText(data,overview,data.expires_at),/过期/);
  assert.throws(()=>mediaText(data,{...overview,revocation_seq:data.revocation_seq+1},Date.now()),/策略/);
  assert.throws(()=>mediaText({...data,tenant_id:"other"},overview,Date.now()),/企业/);
  assert.equal((await fetchOverview(base,admin)).revocation_seq,overview.revocation_seq);
  assert.equal((await fetchAudit(base,admin)).logs.filter(row=>row.event==="admin.revocation_media").length,1);
});

test("T35 诊断只在专门下载时取数，组成的 JSON 文件拒绝额外字段、字符串与不安全计数",async t=>{
  const {downloadDiagnostic,diagnosticBlob}=await import("./app.js");
  const {randomToken}=await import("../../services/enterprise-server/src/crypto.mjs");
  const admin=randomToken("qa");
  const ctx=createEnterpriseServer({mode:"demo",adminToken:admin});
  await ctx.ready;
  await new Promise(resolve=>ctx.server.listen(0,"127.0.0.1",resolve));
  t.after(async()=>{await new Promise(resolve=>ctx.server.close(resolve));await ctx.close();});
  const base="http://127.0.0.1:"+ctx.server.address().port;
  const html=await (await fetch(base+"/admin/")).text();
  assert.ok(html.includes('id="download-diagnostics"')&&html.includes("下载脱敏诊断 JSON"));
  const events=async()=>(await fetchAudit(base,admin)).logs.filter(row=>row.event==="admin.diagnostics");
  await fetchOverview(base,admin);
  assert.equal((await events()).length,0);
  const files=[];
  const save=(blob,name)=>files.push({blob,name});
  await downloadDiagnostic(base,admin,false,save);
  assert.equal(files.length,0);assert.equal((await events()).length,0);
  await assert.rejects(()=>downloadDiagnostic(base,"employee",true,save),/管理员/);
  assert.equal(files.length,0);
  await downloadDiagnostic(base,admin,true,save);
  assert.equal(files.length,1);
  const {blob,name}=files[0];
  assert.equal(name,"ronghe-diagnostics-v1.json");
  assert.ok(blob.type.startsWith("application/json"));
  const data=JSON.parse(await blob.text());
  assert.deepEqual(data,{format_version:1,schema_version:2,revocation_seq:1,users:2,devices:2,
    denied_requests:1,ledger:{frozen:false,reserved:0,needs_review:0,settled:0}});
  assert.equal((await events()).length,1);
  for(const invalid of [{...data,account:"NAME-MARKER"},{...data,ledger:{...data.ledger,trace:"RAW-MARKER"}},
    {...data,users:"1"},{...data,devices:-1},{...data,format_version:2},{...data,ledger:{...data.ledger,frozen:1}},
    {...data,revocation_seq:Number.MAX_SAFE_INTEGER+1},{...data,ledger:null}])assert.throws(()=>diagnosticBlob(invalid),/诊断/);
});
