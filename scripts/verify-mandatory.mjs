// 单次合成联验。传给 Rust 的只有本次公开验签材料，从不传递管理员令牌、配对码、会话或私钥。
import {strict as assert} from "node:assert";
import {spawn} from "node:child_process";
import {once} from "node:events";
import {mkdtemp,rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {createEnterpriseServer} from "../services/enterprise-server/src/app.mjs";
import {generateEd25519Keypair,randomToken} from "../services/enterprise-server/src/crypto.mjs";

const root=await mkdtemp(join(tmpdir(),"rh-mandatory-"));
const admin=randomToken("qa");
const member={tenant_id:"qa",subject:"synthetic",device_id:"qa-desk"};
const ctx=createEnterpriseServer({mode:"trial",tenantId:member.tenant_id,database:join(root,"test.db"),
  adminToken:admin,keypair:generateEd25519Keypair()});
try {
  await ctx.ready;
  ctx.server.listen(0,"127.0.0.1");await once(ctx.server,"listening");
  const base="http://127.0.0.1:"+ctx.server.address().port+"/v1/";
  async function call(route,body,token=admin) {
    const response=await fetch(base+route,{
      method:body?"POST":"GET",body:body?JSON.stringify(body):undefined,redirect:"error",signal:AbortSignal.timeout(6000),
      headers:{"content-type":"application/json",...(token?{authorization:"Bearer "+token}:{})},
    });
    assert.equal(response.status,200,route);
    return response.json();
  }
  await call("admin/members",{...member,role:"工程",department:"合成测试"});
  const {config}=(await call("admin/overview")).roles.find(item=>item.role==="工程");
  await call("admin/role",{role:"工程",config:{...config,mandatory_skills:["s-weekly"]}});
  const {pairing_code}=await call("admin/pair",member);
  const {credential_token}=await call("auth/issue",{...member,pairing_code},"");
  const {policy,public_key_hex}=await call("policy",null,credential_token);
  const {entries}=await call("skills/catalog",null,credential_token);
  assert.equal(entries.length,2);
  const packages=[];
  for(const entry of entries) {
    packages.push(await call("skills/package?skill_id="+entry.skill_id+"&digest="+encodeURIComponent(entry.digest),null,credential_token));
  }
  const kit=await call("admin/offline-kit",{subject:member.subject,device_id:member.device_id,challenge:"ac".repeat(32),skills:["s-weekly"]});
  const material=JSON.stringify({policy,public_key_hex,packages,isolated:kit.grant.policy});
  assert.ok(![admin,pairing_code,credential_token].some(value=>material.includes(value)));
  const env=Object.fromEntries(["PATH","HOME","USERPROFILE","SystemRoot","WINDIR","SystemDrive","TEMP","TMP","TMPDIR","LOCALAPPDATA",
    "APPDATA","CARGO_HOME","RUSTUP_HOME","CARGO_TARGET_DIR","DEVELOPER_DIR","SDKROOT","LANG"].filter(name=>process.env[name]).map(name=>[name,process.env[name]]));
  const child=spawn("cargo",["test","--offline","--locked","--manifest-path","apps/desktop/src-tauri/Cargo.toml","--lib",
    "ac08b_node_issued_skills","--","--ignored"],{cwd:new URL("../",import.meta.url),timeout:240000,windowsHide:true,
    env:{...env,RH_TEST_SIGNED_SKILLS:material},stdio:["ignore","pipe","inherit"]});
  let summary="";
  child.stdout.on("data",chunk=>{if(summary.length<16384)summary+=chunk;});
  const [code]=await once(child,"close");
  assert.ok(code===0&&summary.includes("test result: ok. 1 passed")&&summary.includes("ac08b_node_issued_skills"),
    "桌面未完成签名策略、受限项及普通项联验");
  assert.equal(ctx.getUpstreamCalls(),0);
  console.log("AC08B 通过。桌面已验证两项技能、企业必选锁定、普通项停用和隔离策略，模型调用 0 次。");
} finally {
  if(ctx.server.listening)await new Promise(resolve=>ctx.server.close(resolve));
  await ctx.close();
  await rm(root,{recursive:true,force:true,maxRetries:3});
}
