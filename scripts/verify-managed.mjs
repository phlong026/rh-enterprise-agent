// 本机一次性企业实例，仅使用仓库合成材料。加 --mlx 才连接已运行的本机模型。
import {mkdtemp, rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {randomBytes} from "node:crypto";
import {once} from "node:events";
import {spawn} from "node:child_process";
import {createEnterpriseServer} from "../services/enterprise-server/src/app.mjs";

const actual=process.argv.includes("--mlx");
const offline=process.argv.includes("--offline");
const scan=process.argv.includes("--scan");
const outage=process.argv.includes("--outage");
const declined=process.argv.includes("--declined")?"not_configured":
  process.argv.includes("--declined-quota")?"quota":process.argv.includes("--declined-frozen")?"frozen":null;
if(declined&&process.argv.length!==3)throw Error("未受理验收只允许选择一种合成情形");
if(outage && (actual||offline||scan||process.argv.includes("--default-route")))throw Error("上游中断验收只能使用一次性合成企业");
if(scan && (actual || offline))throw Error("扫描隔离验收须单独运行，禁止连接模型");
if(offline&&actual)throw Error("离线验收禁止配置模型");
const dir=await mkdtemp(join(tmpdir(),"rh-acceptance-"));
const adminToken=randomBytes(32).toString("hex");
const ctx=createEnterpriseServer({
  mode:"trial",tenantId:"trial",adminToken,signingPassphrase:randomBytes(32).toString("hex"),database:join(dir,"trial.db"),
  ...(declined==="not_configured"?{}:actual ? {modelEndpoint:"http://127.0.0.1:18638/v1/chat/completions",modelName:"default_model"}
    : {upstreamFn:async()=>{if(outage)throw Error("模拟上游中断");return {output:"本地验收响应",usage:{total_tokens:1}};}}),
});
try {
  await ctx.ready;
  let switched=false, employeeRequests=0;
  let issued=0, packages=0, modelRequests=0;
  if(outage||declined)ctx.server.prependListener("request",request=>{
    if(request.url==="/v1/gateway/infer")modelRequests++;
  });
  if(scan)ctx.server.prependListener("request",(request,response)=>{
    const path=request.url.split("?")[0];
    if(path==="/v1/gateway/infer")modelRequests++;
    response.once("finish",()=>{
      if(response.statusCode!==200)return;
      if(path==="/v1/auth/issue")issued++;
      if(path==="/v1/skills/package")packages++;
    });
  });
  if(offline)ctx.server.prependListener("request",request=>{
    if(switched&&!request.url.startsWith("/v1/admin/"))employeeRequests++;
    if(request.url==="/v1/auth/offline")switched=true;
  });
  ctx.server.listen(0,"127.0.0.1");
  await once(ctx.server,"listening");
  const child=spawn("cargo",["test","--locked","--offline","--manifest-path","apps/desktop/src-tauri/Cargo.toml","--lib",
    declined?"ac30b_managed_declined_draft":outage?"ac30b_managed_outage_exports_once":scan?"managed_inspection_outage_and_authorization":offline?"managed_signed_offline_revocation":"managed_office_and_ledger","--","--ignored","--nocapture"],{
    cwd:new URL("../",import.meta.url),stdio:"inherit",timeout:240000,
    env:{...process.env,RH_TEST_PORT:String(ctx.server.address().port),RH_TEST_ADMIN:adminToken,
      RH_TEST_DECLINE:declined??"",RH_TEST_ROUTE:process.argv.includes("--default-route")?"intranet-qwen":"local-llama"}
  });
  const [status]=await once(child,"exit");
  if (status!==0 || ctx.getUpstreamCalls()!==((offline||scan||declined)?0:1)) throw Error("企业流程或调用次数核对失败");
  if(declined){
    if(modelRequests!==1)throw Error("明确拒收及后续查单不得重复提交");
    console.log("AC30B_GATEWAY model_requests=1 upstream_calls=0 real_model=false");
  } else if(outage){
    if(modelRequests!==1)throw Error("模型中断后不得再次发起请求");
    console.log("AC30B_GATEWAY model_requests=1 upstream_calls=1 real_model=false");
  } else if(scan){
    if(issued!==3 || packages<2 || modelRequests!==0)throw Error("扫描验收未完成两人三次配对、企业取包或零推理核验");
    console.log("SCAN_ISOLATION issued=%d packages=%d model_requests=0 upstream_calls=0",issued,packages);
  } else if(offline){
    if(!switched || employeeRequests!==0)throw Error("离线设备仍向企业服务发送请求");
    console.log("OFFLINE_ISOLATION employee_http=0 upstream_calls=0");
  } else console.log("MANAGED_UPSTREAM",actual?"existing local MLX":"test stub","calls",ctx.getUpstreamCalls());
} finally {
  if(ctx.server.listening) await new Promise(resolve=>ctx.server.close(resolve));
  await ctx.close();
  await rm(dir,{recursive:true,force:true});
}
