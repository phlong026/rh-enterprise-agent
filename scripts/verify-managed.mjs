// 本机一次性企业实例，仅使用仓库合成材料。加 --mlx 才连接已运行的本机模型。
import {mkdtemp, rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {randomBytes} from "node:crypto";
import {once} from "node:events";
import {spawn} from "node:child_process";
import {createEnterpriseServer} from "../services/enterprise-server/src/app.mjs";

const dir=await mkdtemp(join(tmpdir(),"rh-acceptance-"));
const adminToken=randomBytes(32).toString("hex");
const actual=process.argv.includes("--mlx");
const offline=process.argv.includes("--offline");
if(offline&&actual)throw Error("离线验收禁止配置模型");
const ctx=createEnterpriseServer({
  mode:"trial",tenantId:"trial",adminToken,signingPassphrase:randomBytes(32).toString("hex"),database:join(dir,"trial.db"),
  ...(actual ? {modelEndpoint:"http://127.0.0.1:18638/v1/chat/completions",modelName:"default_model"}
    : {upstreamFn:async()=>({output:"本地验收响应",usage:{total_tokens:1}})}),
});
try {
  await ctx.ready;
  let switched=false, employeeRequests=0;
  if(offline)ctx.server.prependListener("request",request=>{
    if(switched&&!request.url.startsWith("/v1/admin/"))employeeRequests++;
    if(request.url==="/v1/auth/offline")switched=true;
  });
  ctx.server.listen(0,"127.0.0.1");
  await once(ctx.server,"listening");
  const child=spawn("cargo",["test","--locked","--offline","--manifest-path","apps/desktop/src-tauri/Cargo.toml","--lib",
    offline?"managed_signed_offline_revocation":"managed_office_and_ledger","--","--ignored","--nocapture"],{
    cwd:new URL("../",import.meta.url),stdio:"inherit",timeout:240000,
    env:{...process.env,RH_TEST_PORT:String(ctx.server.address().port),RH_TEST_ADMIN:adminToken,
      RH_TEST_ROUTE:process.argv.includes("--default-route")?"intranet-qwen":"local-llama"}
  });
  const [status]=await once(child,"exit");
  if (status!==0 || ctx.getUpstreamCalls()!==(offline?0:1)) throw Error("企业流程或调用次数核对失败");
  if(offline){
    if(!switched || employeeRequests!==0)throw Error("离线设备仍向企业服务发送请求");
    console.log("OFFLINE_ISOLATION employee_http=0 upstream_calls=0");
  } else console.log("MANAGED_UPSTREAM",actual?"existing local MLX":"test stub","calls",ctx.getUpstreamCalls());
} finally {
  if(ctx.server.listening) await new Promise(resolve=>ctx.server.close(resolve));
  await ctx.close();
  await rm(dir,{recursive:true,force:true});
}
