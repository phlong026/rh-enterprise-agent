import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { inspectRequest, inspectResponse, checkSchedule } from "./protocol.mjs";

const source = readFileSync(new URL("../../apps/desktop/src-tauri/src/trial/model.rs", import.meta.url), "utf8");
const plan = source.split('const PLAN: &str = r#"')[1].split('"#;')[0];
const advice = source.split('const ADVICE: &str = "')[1].split('";')[0];
const body = (prompt, payload) => ({
  model:"default_model", temperature:0, stream:false, max_tokens:192,
  messages:[{role:"system",content:prompt},{role:"user",content:JSON.stringify(payload)}],
  chat_template_kwargs:{enable_thinking:false},
});
const reply = content => ({choices:[{finish_reason:"stop",message:{content}}],usage:{total_tokens:122}});

test("只允许经核对的三个合成样例和桌面端原始提示",()=>{
  for (const [kind,counts,fields] of [
    ["minutes",{documents:1,images:0,tables:0},{action_count:2}],
    ["recon",{documents:0,images:0,tables:2},{diff_cents:-8000}],
    ["weekly",{documents:0,images:2,tables:1},{actual_pct:74,plan_pct:79}],
  ]){
    assert.equal(inspectRequest(body(plan,counts)),kind+".plan");
    assert.equal(inspectRequest(body(advice,fields)),kind+".review");
  }
  for(const candidate of [
    body(plan,{path:"RH_PRIV_file"}), body(advice,{diff_cents:8000}),
    body(advice,{action_count:2,note:"RH_PRIV_note"}),
    body(plan+"unexpected",{documents:1,images:0,tables:0}),
    {...body(advice,{action_count:2}),tools:[{}]},
    {...body(advice,{action_count:2}),model:"unknown"},
  ]) assert.throws(()=>inspectRequest(candidate),/未批准/);
});

test("建议需保留真实合成数字及方向，拒绝调换任务和非完整输出",()=>{
  assert.equal(inspectResponse("recon.plan",reply('{"kind":"recon"}')),122);
  assert.equal(inspectResponse("weekly.review",reply("实际完成率 74%，低于计划 5 个百分点。")),122);
  assert.equal(inspectResponse("recon.review",reply("流水减台账 -8000 分，即 -80 元。")),122);
  assert.equal(inspectResponse("minutes.review",reply("请复核 2 项行动。")),122);
  for(const [tag,text] of [
    ["minutes.plan",'{"kind":"weekly"}'],["minutes.plan",'{"kind":"minutes","path":"x"}'],
    ["weekly.review","实际 74%，高于计划 5 个百分点。"],["weekly.review","实际 74%，低于计划 15 个百分点。"],
    ["recon.review","净差 80 元。"],["recon.review","净差 -800 元。"],["minutes.review","12 项行动"],
  ]) assert.throws(()=>inspectResponse(tag,reply(text)));
  const bad=reply('{"kind":"minutes"}');
  bad.choices[0].finish_reason="length";
  assert.throws(()=>inspectResponse("minutes.plan",bad));
  bad.choices[0].finish_reason="stop";
  bad.choices[0].message.tool_calls=[{}];
  assert.throws(()=>inspectResponse("minutes.plan",bad));
});

test("双任务可互换顺序，重复、缺项、越序或模拟停止后请求都失败",()=>{
  const success=["recon.plan","minutes.plan","minutes.review","recon.review","weekly.plan","weekly.review"];
  assert.doesNotThrow(()=>checkSchedule(success));
  assert.doesNotThrow(()=>checkSchedule(["minutes.plan","recon.plan",...success.slice(2)]));
  for(const calls of [[],success.slice(0,5),["minutes.plan","minutes.plan",...success.slice(2)],
    ["weekly.plan",...success.slice(1)],[...success,"minutes.plan"]])assert.throws(()=>checkSchedule(calls));
});

test("双端安装版的协议对照须实收六次请求并逐笔对到界面回执",async()=>{
  const {installedObserver}=await import("./installed.mjs");
  const items=[
    ["weekly",{documents:0,images:2,tables:1},{actual_pct:74,plan_pct:79}],
    ["recon",{documents:0,images:0,tables:2},{diff_cents:-8000}],
    ["minutes",{documents:1,images:0,tables:0},{action_count:2}],
  ];
  const probe=installedObserver();
  const report={os:"windows",arch:"x86_64",source:"packaged_webview",verified:true,model_calls:6,artifacts:[]};
  assert.throws(()=>probe.verify(report));
  for(const [kind,counts,fields] of items){
    const a=probe.receive(body(plan,counts)), b=probe.receive(body(advice,fields));
    report.artifacts.push({kind,model:{planning:{kind,tokens:inspectResponse(kind+".plan",a)},
      review:{fields,status:"settled",route:"local",tokens:inspectResponse(kind+".review",b)}}});
  }
  const result=probe.verify(report);
  assert.equal(result.real_model,false);
  assert.equal(result.confirmed_requests,6);
  assert.throws(()=>probe.verify({...report,model_calls:0}));
  assert.throws(()=>probe.verify({...report,artifacts:report.artifacts.slice(0,2)}));
  const changed=structuredClone(report);
  changed.artifacts[2].model.review.tokens=changed.artifacts[0].model.review.tokens;
  assert.throws(()=>probe.verify(changed));
  assert.throws(()=>probe.receive(body(plan,items[0][1])));
  assert.throws(()=>probe.verify(report));
  const wrong=installedObserver();
  assert.throws(()=>wrong.receive(body(advice,items[0][2])));
  assert.throws(()=>wrong.receive(body(plan,items[0][1])));
});
