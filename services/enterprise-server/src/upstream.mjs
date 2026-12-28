import { check } from "./contract.mjs";

const instructions = "固定说明码 RH-SUMMARY-V1：仅依据批准字段生成一句中文业务说明，不引用原文。plan_pct 是计划百分比，actual_pct 是实际百分比，diff_cents 为差额分，action_count 为行动项数。禁止猜测责任人、地点或日期。";

export function createUpstream(options) {
  const { modelEndpoint, modelName, mode, upstreamFn }=options;
  if (mode==="demo") {
    check(!modelEndpoint&&!upstreamFn,400,"演示模式不接受外部模型");
    return async ({model,approvedSummary})=>({model,output:"[模拟] "+JSON.stringify(approvedSummary)});
  }
  if (upstreamFn) return upstreamFn; // 仅供进程内验收测试注入
  if (!modelEndpoint&&!modelName) return null;
  let endpoint;
  try { endpoint=new URL(modelEndpoint); } catch { throw Error("无效的本机回环模型地址"); }
  check(endpoint.origin+endpoint.pathname===modelEndpoint && endpoint.protocol==="http:" &&
    endpoint.hostname==="127.0.0.1" && endpoint.port && endpoint.pathname==="/v1/chat/completions",
    400,"模型地址仅支持 127.0.0.1 回环地址和固定路径");
  check(typeof modelName==="string"&&modelName.trim()&&modelName.length<=256,400,"缺少本机模型标识");
  check(process.env.NODE_USE_ENV_PROXY!=="1"&&!process.execArgv.includes("--use-env-proxy")&&
    !process.env.NODE_OPTIONS?.includes("--use-env-proxy"),400,"回环模型不允许环境代理");

  return async ({model,approvedSummary,signal})=>{
    const response=await fetch(endpoint,{
      method:"POST",headers:{"content-type":"application/json"},redirect:"error",signal,
      body:JSON.stringify({
        model:modelName,stream:false,max_tokens:256,temperature:0,
        messages:[{role:"system",content:instructions},{role:"user",content:JSON.stringify(approvedSummary)}],
      }),
    });
    if (!response.ok||!response.body) {
      await response.body?.cancel();
      throw Error("模型暂不可用");
    }
    const chunks=[];
    let size=0;
    for await (const chunk of response.body) {
      size+=chunk.length;
      if (size>128*1024) throw Error("模型响应过大");
      chunks.push(chunk);
    }
    const data=JSON.parse(Buffer.concat(chunks).toString("utf8"));
    const output=data.choices?.[0]?.message?.content;
    if(typeof output!=="string"||!output.trim()||output.length>4096) throw Error("模型响应不完整");
    const usage={};
    for(const key of ["prompt_tokens","completion_tokens","total_tokens"]) {
      const n=data.usage?.[key];
      if(Number.isSafeInteger(n)&&n>=0) usage[key]=n;
    }
    return {model,output:output.trim(),usage};
  };
}
