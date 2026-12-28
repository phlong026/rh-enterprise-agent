import test from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {mkdtemp,readFile,writeFile,rm,readdir} from "node:fs/promises";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {fileURLToPath} from "node:url";
import {createHash} from "node:crypto";

const command=fileURLToPath(new URL("./verify-installed.mjs",import.meta.url));
const builder=fileURLToPath(new URL("./build.py",import.meta.url));
const python=process.platform==="win32"?"python":"python3";
const hash=data=>createHash("sha256").update(data).digest("hex");
const run=(exe,args)=>spawnSync(exe,args,{encoding:"utf8",timeout:35000,windowsHide:true});
const temporary=async t=>{
  const folder=await mkdtemp(join(tmpdir(),"rh-installed-integration-"));
  t.after(()=>rm(folder,{recursive:true,force:true,maxRetries:3}));
  return folder;
};

test("企业安装联验拒绝错误版本、回执、交叉授权、模型请求、额外字段及不安全摘要",async()=>{
  const {checkedResult}=await import("./verify-installed.mjs");
  const file=hash("weekly.pptx");
  const info={verified:true,flow:"online",skill_id:"s-weekly",version:"1.0.0",sha256:file,
    receipt:"receipt-"+hash("accepted"),cross_role_blocked:true,model_requests:0,revoked_blocked:true};
  const result=checkedResult(info,"online",file);
  assert.equal(result.receipt_sha256,hash(info.receipt));
  assert.equal(result.sha256,file);
  assert.ok(!JSON.stringify(result).includes(info.receipt));
  for(const edit of [{verified:false},{flow:"isolated"},{skill_id:"s-recon"},{version:"2.0.0"},
    {receipt:info.receipt.toUpperCase()},{receipt:"receipt-1"},{cross_role_blocked:false},
    {revoked_blocked:false},{sha256:hash("other")},{sha256:file.toUpperCase()},{model_requests:1},
    {model_requests:"0"},{token:"MUST-NOT-BE-STORED"}]){
    assert.throws(()=>checkedResult({...info,...edit},"online",file));
  }
  const isolated={...info,flow:"isolated",skill_id:"s-recon",version:"2.0.0",model_blocked:true};
  delete isolated.revoked_blocked;
  assert.equal(checkedResult(isolated,"isolated",file).model_blocked,true);
  assert.throws(()=>checkedResult({...isolated,model_blocked:false},"isolated",file));
});

test("安装联验的命令行拒绝覆盖原报告及重复参数，错误不输出目录和凭据",async t=>{
  const root=await temporary(t);
  const report=join(root,"report.json");
  await writeFile(report,"preserve");
  for(const flags of [[],["--unknown"],["--deny-isolated","--deny-isolated"]]){
    const r=run(process.execPath,[command,join(root,"archive.zip"),join(root,"enterprise-agent"),report,...flags]);
    assert.equal(r.status,1);
    assert.ok(!r.stderr.includes(root)&&!r.stdout.includes(root));
    assert.equal(await readFile(report,"utf8"),"preserve");
  }
});

// 仅测试协议编排。真实证据必须来自命令行启动现有桌面程序。
async function simulatedDesktop() {
  const {readFile,writeFile,mkdir,copyFile,readdir}=await import("node:fs/promises");
  const {join,dirname}=await import("node:path");
  const {createHash}=await import("node:crypto");
  const {setTimeout:delay}=await import("node:timers/promises");
  const {strict:ok}=await import("node:assert");
  const {env,pid}=process;
  const arg=process.argv.at(-1);
  const folder=dirname(process.argv[1]);
  const hash=data=>createHash("sha256").update(data).digest("hex");
  const read=async path=>JSON.parse(await readFile(path,"utf8"));
  const save=(file,value)=>writeFile(file,JSON.stringify(value),{flag:"wx"});
  ok.equal(env.TEMP,env.TMP);
  ok.equal(env.TMP,env.TMPDIR);
  ok.equal(env.HOME,env.USERPROFILE);
  ok.equal((await readdir(env.PATH)).length,0);
  ok(!env.ADMIN_TOKEN&&!env.RH_SIGNING_PASSPHRASE&&!env.RH_KIT_DATA_HOME&&!env.NODE_OPTIONS);
  ok(!env.RH_MODEL_ENDPOINT&&!env.RH_MODEL_NAME);
  const online=arg==="--trial-managed-check";
  const register=arg==="--trial-isolated-register";
  const open=arg.startsWith("--trial-isolated-open=");
  const suffix=online||register?pid:Number(arg.split("=")[1]);
  const root=join(env.TMPDIR,(online?"Ronghe-Managed-Check-":"Ronghe-Isolated-Check-")+suffix);
  if(online||register)await mkdir(root);
  if(online) {
    ok(!env.RH_TRIAL_PUBLIC_KEY);
    const {port,public_key_hex,...grant}=JSON.parse(env.RH_TRIAL_PAIR);
    ok(!Object.hasOwn(grant,"expires_at")&&Number.isInteger(port)&&public_key_hex.length===64);
    ok.equal(grant.subject,"member-qa");
    ok.equal(grant.device_id,"desk-01");
    const url="http://127.0.0.1:"+port+"/v1/";
    const issue=await fetch(url+"auth/issue",{method:"POST",headers:{"content-type":"application/json"},
      body:JSON.stringify(grant),signal:AbortSignal.timeout(4000)});
    const {credential_token}=await issue.json();
    const get=route=>fetch(url+route,{headers:{authorization:"Bearer "+credential_token},signal:AbortSignal.timeout(4000)});
    const {entries}=await (await get("skills/catalog")).json();
    const entry=entries.find(row=>row.skill_id==="s-weekly");
    ok.equal(entry.version,"1.0.0");
    ok.equal((await get("skills/package?skill_id=s-weekly&digest="+encodeURIComponent(entry.digest))).status,200);
    await save(join(root,"ready.json"),{ready:true});
    for(let i=0;i<150;i++){
      if((await readdir(root)).includes("revoked.json"))break;
      await delay(40);
    }
    ok.deepEqual(await read(join(root,"revoked.json")),{revoked:true});
    ok.equal((await get("policy")).status,403);
  } else {
    ok(!env.RH_TRIAL_PAIR&&/^[0-9a-f]{64}$/.test(env.RH_TRIAL_PUBLIC_KEY));
    if(register){
      await save(join(root,"registration.json"),{tenant_id:"trial-qa",subject:"offline-qa",device_id:"desk-02",
        challenge:hash("new-device")});
      return;
    }
    const kit=await read(join(root,"kit.json"));
    ok.equal(kit.challenge,hash("new-device"));
    ok.deepEqual(kit.grant.policy.allowed_skills,["s-recon"]);
    if(!open){
      ok(arg.startsWith("--trial-isolated-revoke="));
      const revocation=await read(join(root,"revocation.json"));
      ok(revocation.revocation_seq>kit.grant.policy.revocation_seq);
      await save(join(root,"recheck.json"),{verified:true,unchanged:true,revoked_blocked:true,replay_blocked:true});
      return;
    }
  }
  const name=online?"weekly.pptx":"recon.xlsx";
  await copyFile(join(folder,name),join(root,name));
  const value={verified:true,flow:online?"online":"isolated",skill_id:online?"s-weekly":"s-recon",
    version:online?"1.0.0":"2.0.0",sha256:hash(await readFile(join(root,name))),receipt:"receipt-"+hash(name),
    cross_role_blocked:true,model_requests:0,...(online?{revoked_blocked:true}:{model_blocked:true})};
  await save(join(root,"report.json"),value);
}

async function fixture(t) {
  const root=await temporary(t);
  const build=run(python,["-I","-B",builder,"--output",root]);
  assert.equal(build.status,0);
  const zip=join(root,"Ronghe-Enterprise-Kit.zip");
  const prepare=run(python,["-I","-B","-c",String.raw`
from pathlib import Path
from zipfile import ZipFile
import sys
base=Path(sys.argv[1])
for name in ['weekly.pptx','recon.xlsx']:
 with ZipFile(base/name,'w') as z:
  z.writestr('[Content_Types].xml','<parts/>')
  z.writestr('_rels/.rels','<rels/>')
  if name=='weekly.pptx':
   z.writestr('ppt/presentation.xml','<ppt/>')
   for i in range(1,7):z.writestr('ppt/slides/slide%d.xml'%i,'<s>74% -5 个百分点</s>')
   for i in range(2):z.writestr('ppt/media/%d.png'%i,b'\x89PNG\r\n\x1a\n')
  else:
   z.writestr('xl/workbook.xml','<book/>')
   z.writestr('xl/worksheets/sheet1.xml','<sheet>净差合计 SUM(F2:F5) -80.00</sheet>')
`,root]);
  assert.equal(prepare.status,0);
  const script=join(root,"driver.mjs");
  await writeFile(script,"await ("+simulatedDesktop.toString()+")();\n");
  return {zip,root,script};
}

test("联验在握手前退出时报告阶段和退出码，隐藏无关日志和配对信息",async t=>{
  const {runChecks}=await import("./verify-installed.mjs");
  const {zip,script}=await fixture(t);
  await writeFile(script,'console.error("不可显示的原文");console.error("RH_QA_STAGE=weekly");process.exitCode=2;');
  await assert.rejects(()=>runChecks(zip,[process.execPath,script],false),e=>
    e.message.includes("提前退出")&&e.message.includes("退出码 2")&&e.message.includes("weekly")&&!e.message.includes("不可显示"));
});

test("真实 ZIP 和合成桌面驱动完成四次启动、试投、两次停用及撤权复读，无凭据或临时目录残留",async t=>{
  const {runChecks}=await import("./verify-installed.mjs");
  const {zip,root,script}=await fixture(t);
  const before=(await readdir(root)).sort();
  const result=await runChecks(zip,[process.execPath,script],false);
  assert.equal(result.online.skill_id,"s-weekly");
  assert.equal(result.online.version,"1.0.0");
  assert.equal(result.isolated.skill_id,"s-recon");
  assert.equal(result.isolated.version,"2.0.0");
  assert.ok(result.recheck.replay_blocked&&result.recheck.unchanged&&result.recheck.revoked_blocked);
  assert.equal(result.isolated_network_denied,false);
  assert.equal(result.server_stopped_before_recheck,true);
  assert.equal(result.model_requests,0);
  assert.ok(!/pairing_code|credential_token|public_key_hex|ADMIN_TOKEN|receipt-|127\.0\.0\.1/.test(JSON.stringify(result)));
  assert.ok(!JSON.stringify(result).includes(root));
  assert.deepEqual((await readdir(root)).sort(),before);
});

test("真实 ZIP 联验必须复核 OOXML 内容，更换同摘要声明下的无效周报也拒绝交付",async t=>{
  const {runChecks}=await import("./verify-installed.mjs");
  const {zip,root,script}=await fixture(t);
  await writeFile(join(root,"weekly.pptx"),"not an Office file");
  const before=(await readdir(root)).sort();
  await assert.rejects(()=>runChecks(zip,[process.execPath,script],false),/成果/);
  assert.deepEqual((await readdir(root)).sort(),before);
});

test("联验独立复读成果，拒绝桌面报告声称未变但撤权后改写文件",async t=>{
  const {runChecks}=await import("./verify-installed.mjs");
  const {zip,root,script}=await fixture(t);
  const source=await readFile(script,"utf8");
  await writeFile(script,source.replace('await save(join(root,"recheck.json")',
    'await writeFile(join(root,"recon.xlsx"),"changed"); await save(join(root,"recheck.json")'));
  const before=(await readdir(root)).sort();
  await assert.rejects(()=>runChecks(zip,[process.execPath,script],false),/撤权复验/);
  assert.deepEqual((await readdir(root)).sort(),before);
});

if(process.platform==="darwin")test("macOS 独立 CLI 仅允许在线步访问本机服务，隔离三步均实际拒绝回环监听",async t=>{
  const {zip,root,script}=await fixture(t);
  const source=await readFile(script,"utf8");
  await writeFile(script,source.replace('if(register){',String.raw`
    const {createServer}=await import("node:net");
    const denied=await new Promise(resolve=>{
      const server=createServer();
      server.once("error",error=>resolve(["EPERM","EACCES"].includes(error.code)));
      server.listen(0,"127.0.0.1",()=>server.close(()=>resolve(false)));
    });
    ok(denied);
    if(register){`));
  const exe=join(root,"enterprise-agent"),report=join(root,"result.json");
  const quoted=s=>"'"+s.replaceAll("'","'\\''")+"'";
  await writeFile(exe,"#!/bin/sh\nexec "+quoted(process.execPath)+" "+quoted(script)+" \"$@\"\n",{mode:0o700});
  const result=run(process.execPath,[command,zip,exe,report,"--deny-isolated"]);
  assert.equal(result.status,0,result.stderr);
  const raw=await readFile(report,"utf8");
  const evidence=JSON.parse(raw);
  assert.ok(evidence.verified&&evidence.synthetic&&evidence.isolated_network_denied);
  assert.equal(evidence.zip_sha256,hash(await readFile(zip)));
  assert.equal(evidence.desktop_sha256,hash(await readFile(exe)));
  assert.ok(!raw.includes(root)&&!raw.includes("receipt-"));
  assert.equal(run(process.execPath,[command,zip,exe,report]).status,1);
  assert.equal(await readFile(report,"utf8"),raw);
});

test("MLX 参数只能显式启用固定回环地址，不会改变默认模式，允许与隔离开关交换顺序",async()=>{
  const {verificationOptions}=await import("./verify-installed.mjs");
  const defaults=verificationOptions([]);
  assert.equal(defaults.onlineFlag,"--trial-managed-check");
  assert.equal(defaults.mlx,false);
  assert.deepEqual(defaults.serverEnv,{});
  const enabled=verificationOptions(["--mlx"]);
  assert.deepEqual(enabled.serverEnv,{RH_MODEL_ENDPOINT:"http://127.0.0.1:18638/v1/chat/completions",RH_MODEL_NAME:"default_model"});
  assert.equal(enabled.onlineFlag,"--trial-managed-model-check");
  assert.equal(enabled.deny,false);
  assert.equal(enabled.mlx,true);
  assert.ok(enabled.readyMs>defaults.readyMs&&enabled.onlineMs>defaults.onlineMs&&enabled.onlineMs>enabled.readyMs);
  const both=verificationOptions(["--mlx","--deny-isolated"]);
  assert.ok(both.mlx&&both.deny);
  assert.deepEqual(both,verificationOptions(["--deny-isolated","--mlx"]));
  for(const options of [["--mlx","--mlx"],["--deny-isolated","--deny-isolated"],["--mlx=true"],["--remote"]]) {
    assert.throws(()=>verificationOptions(options));
  }
});

const exampleReview={status:"settled",route:"enterprise",model:"intranet-qwen",tokens:123,trial_units:100,
  actual_pct:74,plan_pct:79,request_fingerprint:hash("review-qa").slice(0,16),duplicate_blocked:true};

test("MLX 在线周报只接受单笔已结算回执和固定合成数字，隔离报告始终拒绝模型字段",async()=>{
  const {checkedResult}=await import("./verify-installed.mjs");
  const file=hash("weekly.pptx");
  const plain={verified:true,flow:"online",skill_id:"s-weekly",version:"1.0.0",sha256:file,
    receipt:"receipt-"+hash("accepted"),cross_role_blocked:true,model_requests:0,revoked_blocked:true};
  const online={...plain,model_requests:1,model_review:exampleReview};
  const checked=checkedResult(online,"online",file,true);
  assert.equal(checked.model_requests,1);
  assert.deepEqual(checked.model_review,exampleReview);
  assert.throws(()=>checkedResult(online,"online",file));
  assert.throws(()=>checkedResult(plain,"online",file,true));
  assert.throws(()=>checkedResult({...online,model_requests:2},"online",file,true));
  for(const patch of [{status:"needs_review"},{route:"loopback"},{model:"local-llama"},{tokens:0},{tokens:1.5},
    {tokens:"123"},{tokens:Number.MAX_SAFE_INTEGER+1},{trial_units:0},{actual_pct:79},{plan_pct:74},
    {request_fingerprint:"1234"},{request_fingerprint:"F".repeat(16)},{duplicate_blocked:false},
    {raw_text:"must-not-be-stored"},{request_id:"review-private"}]) {
    assert.throws(()=>checkedResult({...online,model_review:{...exampleReview,...patch}},"online",file,true));
  }
  const isolated={...plain,flow:"isolated",skill_id:"s-recon",version:"2.0.0",model_blocked:true};
  delete isolated.revoked_blocked;
  assert.equal(checkedResult(isolated,"isolated",file,true).model_requests,0);
  assert.throws(()=>checkedResult({...isolated,model_requests:1,model_review:exampleReview},"isolated",file,true));
});

test("MLX 企业流水要求一次预占后同指纹一次结算、无未知单或重复记录，默认模式禁止网关活动",async()=>{
  const {checkedGateway}=await import("./verify-installed.mjs");
  const data={model_route:"loopback",ledger_count:1,settlements:1,spent_cents:100,reserved_cents:0,pending:[],
    tenants:[{quota_cents:50000,budget_remaining_cents:49900}]};
  const reserved={event:"gateway.reserved",id:3,ref:exampleReview.request_fingerprint};
  const settled={event:"gateway.settled",id:4,ref:exampleReview.request_fingerprint};
  const events=[settled,reserved,{event:"admin.pair",id:1}];
  const valid=checkedGateway(data,events,exampleReview);
  assert.equal(valid.request_fingerprint,exampleReview.request_fingerprint);
  assert.equal(valid.trial_units,100);
  assert.equal(valid.model_route,"loopback");
  for(const patch of [{model_route:"simulated"},{ledger_count:2},{settlements:0},{spent_cents:0},
    {reserved_cents:100},{pending:[{status:"needs_review"}]},{tenants:[{quota_cents:50000,budget_remaining_cents:50000}]}]){
    assert.throws(()=>checkedGateway({...data,...patch},events,exampleReview));
  }
  for(const invalid of [[reserved],[settled],[...events,reserved],[...events,settled],
    [{...settled,ref:"0".repeat(16)},reserved],[settled,{...reserved,id:5}],
    [...events,{event:"gateway.needs_review",id:5}],[...events,{event:"admin.resolve",id:6}]]){
    assert.throws(()=>checkedGateway(data,invalid,exampleReview));
  }
  const empty={...data,ledger_count:0,settlements:0,spent_cents:0,model_route:"unconfigured",
    tenants:[{quota_cents:50000,budget_remaining_cents:50000}]};
  assert.equal(checkedGateway(empty,[]),undefined);
  assert.throws(()=>checkedGateway(empty,events));
  assert.throws(()=>checkedGateway(data,events));
});

test("MLX 对账使用临时服务真实审计与同号查单，纯进程内合成上游只收到一次请求",async t=>{
  const {checkedGateway}=await import("./verify-installed.mjs");
  const {createEnterpriseServer}=await import("../../services/enterprise-server/src/app.mjs");
  const {generateEd25519Keypair,randomToken}=await import("../../services/enterprise-server/src/crypto.mjs");
  const {once}=await import("node:events");
  const root=await temporary(t);
  const admin=randomToken("qa");
  const identity={tenant_id:"trial-qa",subject:"member-qa",device_id:"desk-01"};
  const fields={plan_pct:79,actual_pct:74};
  const captured=[];
  const ctx=createEnterpriseServer({mode:"trial",database:join(root,"qa.sqlite"),tenantId:identity.tenant_id,
    keypair:generateEd25519Keypair(),adminToken:admin,upstreamFn:async({model,approvedSummary})=>{
      captured.push({model,approvedSummary});
      return {output:"仅供合成验收",usage:{total_tokens:exampleReview.tokens}};
    }});
  try {
    await ctx.ready;
    ctx.server.listen(0,"127.0.0.1");
    await once(ctx.server,"listening");
    const {port}=ctx.server.address();
    assert.notEqual(port,18638);
    const call=async(path,body,bearer=admin)=>{
      const response=await fetch("http://127.0.0.1:"+port+"/v1/"+path,{
        method:body?"POST":"GET",body:body?JSON.stringify(body):undefined,
        headers:{"content-type":"application/json",...(bearer?{authorization:"Bearer "+bearer}:{})},
        signal:AbortSignal.timeout(5000),redirect:"error",
      });
      assert.equal(response.status,200,path);
      return response.json();
    };
    await call("admin/members",{...identity,role:"工程",department:"合成验收"});
    const {pairing_code}=await call("admin/pair",identity);
    const {credential_token}=await call("auth/issue",{...identity,pairing_code},"");
    const request={request_id:"review-qa",model:"intranet-qwen",confidential:true,summary_fields:fields};
    await call("gateway/infer",request,credential_token);
    const receipt=await call("requests/review-qa",null,credential_token);
    assert.equal(receipt.status,"settled");
    assert.equal(receipt.cost_cents,100);
    assert.equal(receipt.usage.total_tokens,exampleReview.tokens);
    assert.equal((await call("gateway/infer",request,credential_token)).reused,true);
    assert.deepEqual(captured,[{model:"intranet-qwen",approvedSummary:fields}]);
    const data=await call("admin/overview");
    const {logs}=await call("admin/audit?limit=100&offset=0");
    const proof=checkedGateway(data,logs,exampleReview);
    assert.equal(proof.request_fingerprint,hash(receipt.request_id).slice(0,16));
    assert.equal(proof.settlements,1);
    assert.equal(proof.pending,0);
  } finally {
    if(ctx.server.listening)await new Promise(resolve=>ctx.server.close(resolve));
    await ctx.close();
  }
});
