// 只放行固定合成数据。提示摘要与 scripts/verify-egress.mjs 同源，更新前需人工核对。
import { createHash } from "node:crypto";
import { isDeepStrictEqual as equal } from "node:util";

const plan = "fdf2532e568f9e5c29e0e92cffdb1e9945cd7f0964c70b6d4fc74e7025c5727e";
const review = "415b8a15567230a120ad9fda184f1aed80101bcc7ce0df55408868b9819e7eed";
const allowed = [
  ["minutes.plan",plan,{documents:1,images:0,tables:0}],
  ["recon.plan",plan,{documents:0,images:0,tables:2}],
  ["weekly.plan",plan,{documents:0,images:2,tables:1}],
  ["minutes.review",review,{action_count:2}],
  ["recon.review",review,{diff_cents:-8000}],
  ["weekly.review",review,{actual_pct:74,plan_pct:79}],
];

export function inspectRequest(body){
  const instruction=body?.messages?.[0]?.content;
  if(typeof instruction==="string"){
    const hash=createHash("sha256").update(instruction).digest("hex");
    for(const [tag,expected,payload] of allowed){
      if(hash===expected && equal(body,{
        model:"default_model",temperature:0,max_tokens:192,stream:false,
        chat_template_kwargs:{enable_thinking:false},
        messages:[{role:"system",content:instruction},{role:"user",content:JSON.stringify(payload)}],
      }))return tag;
    }
  }
  throw Error("未批准的模型输入");
}

export function inspectResponse(tag,body){
  const choice=body?.choices?.[0];
  const text=choice?.message?.content;
  const tokens=body?.usage?.total_tokens;
  if(choice?.finish_reason!=="stop"||choice.message?.tool_calls?.length ||
      typeof text!=="string"||Buffer.byteLength(text)>4096||!Number.isSafeInteger(tokens)||tokens<=0){
    throw Error("模型响应不完整或缺少用量");
  }
  const [kind,round]=tag.split(".");
  if(round==="plan"){
    if(!equal(JSON.parse(text),{kind}))throw Error("技能选择与材料不符");
  }else{
    // 只检查这三组已知样例的数值及方向，绝不把生成的建议当作业务复算依据。
    const compact=text.replaceAll(/\s/gu,"").replaceAll("−","-").replaceAll("％","%");
    const nums=Array.from(compact.matchAll(/-?[0-9]+(?:\.[0-9]+)?/g),m=>Number(m[0]));
    const ok={
      minutes:nums.length===1&&nums[0]===2&&compact.includes("项"),
      recon:nums.includes(-80)&&nums.every(v=>v===-80||v===-8000)&&compact.includes("元"),
      weekly:nums.includes(74)&&nums.includes(5)&&nums.every(v=>[74,79,5].includes(v))
        &&compact.includes("个百分点")&&["低于","落后","低了","少于"].some(s=>compact.includes(s)),
    }[kind];
    if(!ok)throw Error("复核建议需人工检查");
  }
  return tokens;
}

export function checkSchedule(calls){
  if(!equal(calls.slice(0,2).sort(),["minutes.plan","recon.plan"])
    ||!equal(calls.slice(2),["minutes.review","recon.review","weekly.plan","weekly.review"])){
    throw Error("实际调用顺序或数量异常");
  }
}
