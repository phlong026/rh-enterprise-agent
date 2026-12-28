// 仅供合成验收，不进入管理台配套包。每次启动独立空库、临时管理员和一次性企业身份。
import {parseArgs} from "node:util";
import {once} from "node:events";
import {mkdtemp,lstat,mkdir,readFile,writeFile,rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join,isAbsolute} from "node:path";
import {createEnterpriseServer} from "../../services/enterprise-server/src/app.mjs";
import {randomToken,generateEd25519Keypair} from "../../services/enterprise-server/src/crypto.mjs";
import {parseRegistration} from "../../apps/admin-web/app.js";

async function issueFixture(){
  const args=["registration","challenge","tenant-id","subject","device-id","role","output"];
  const {values:v}=parseArgs({options:Object.fromEntries(args.map(name=>[name,{type:"string"}]))});
  if(!v.output||!isAbsolute(v.output)||!["engineering","finance"].includes(v.role??"engineering"))throw Error();
  let registration;
  if(v.registration){
    if(["challenge","tenant-id","subject","device-id"].some(name=>v[name]!==undefined))throw Error();
    const file=await lstat(v.registration);
    if(!file.isFile()||file.size>4096)throw Error();
    registration=parseRegistration(await readFile(v.registration,"utf8"));
  }else{
    registration=parseRegistration(JSON.stringify({tenant_id:v["tenant-id"]??"qa",subject:v.subject??"staff",
      device_id:v["device-id"]??"demo-desk",challenge:v.challenge}));
  }
  const {tenant_id,subject,device_id,challenge}=registration;
  const finance=v.role==="finance";
  const folder=await mkdtemp(join(tmpdir(),"rh-qa-issuer-"));
  const adminToken=randomToken("qa");
  let ctx;
  try{
    ctx=createEnterpriseServer({mode:"trial",tenantId:tenant_id,adminToken,database:join(folder,"test.db"),keypair:generateEd25519Keypair()});
    await ctx.ready;
    ctx.server.listen(0,"127.0.0.1");await once(ctx.server,"listening");
    const endpoint="http://127.0.0.1:"+ctx.server.address().port+"/v1/admin/";
    async function post(path,body){
      const response=await fetch(endpoint+path,{method:"POST",body:JSON.stringify(body),redirect:"error",
        headers:{"content-type":"application/json",authorization:"Bearer "+adminToken},signal:AbortSignal.timeout(5000)});
      if(!response.ok)throw Error();
      return response.json();
    }
    await post("members",{tenant_id,subject,device_id,role:finance?"财务":"工程",department:"合成验收"});
    const kit=await post("offline-kit",{subject,device_id,challenge,skills:finance?["s-recon"]:["s-weekly","s-minutes"]});
    await post("revoke",{tenant_id,device_id});
    const revoked=await post("revocation-media",{});
    if(revoked.revocation_seq<=kit.grant.policy.revocation_seq)throw Error();
    await mkdir(v.output,{mode:0o700});
    const save=(name,data)=>writeFile(join(v.output,name),data,{flag:"wx",mode:0o600});
    await save("public-key.txt",ctx.publicKeyHex+"\n");
    await save("kit.json",JSON.stringify(kit));
    await save("revocation.json",JSON.stringify(revoked));
  }finally{
    if(ctx?.server.listening)await new Promise(resolve=>ctx.server.close(resolve));
    await ctx?.close();
    await rm(folder,{recursive:true,force:true});
  }
}

try{
  await issueFixture();
  console.log("合成验收文件已生成。请先核对独立公钥并导入 kit.json，最后再导入 revocation.json 验证撤权。");
}catch{
  console.error("验收签发失败。请核对 Node 24、本机回环权限、四字段设备登记、岗位与尚不存在的绝对输出目录。");
  process.exitCode=1;
}
