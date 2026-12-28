// T23 / T40. 两个一次性监听器分别处理模型请求和测试同步，不使用现有模型或企业账号。
import {spawn} from "node:child_process";
import {createHash} from "node:crypto";
import {once} from "node:events";
import {createServer} from "node:http";
import {isDeepStrictEqual as equal} from "node:util";

const host="127.0.0.1";
const checks=[
  ["minutes",2], ["recon",2], ["weekly",2], ["blocked",0],
  ["length",1], ["extra_field",1], ["tool_call",1], ["redirect",1], ["partial",1],
  ["denied",1], ["explicit_retry",1], ["cancel_plan",1], ["cancel_review",1], ["stop",0], ["finished",0],
];
const facts={
  minutes:[{documents:1,images:0,tables:0},{action_count:2}],
  recon:[{documents:0,images:0,tables:2},{diff_cents:-8000}],
  weekly:[{documents:0,images:2,tables:1},{actual_pct:74,plan_pct:79}],
};
// 独立固定两类发给模型的说明。计划或说明改版时，请人工核对其内容再更新摘要。
const prompts=[
  "fdf2532e568f9e5c29e0e92cffdb1e9945cd7f0964c70b6d4fc74e7025c5727e",
  "415b8a15567230a120ad9fda184f1aed80101bcc7ce0df55408868b9819e7eed",
];
let index=-1, calls=0, total=0, failed=false, held=null, waiter=null, released=0;
let port;
const current=()=>checks[index]?.[0]??"startup";
function expect(ok){
  if(!ok)throw Error("回环观察断言未通过");
}
function respond(res,body,status=200,headers={}){
  const bytes=JSON.stringify(body);
  res.writeHead(status,{"Content-Type":"application/json","Content-Length":Buffer.byteLength(bytes),...headers});
  res.end(bytes);
}
function server(handle){
  const s=createServer({requestTimeout:15000,headersTimeout:10000},async(req,res)=>{
    try{
      expect(!failed && req.socket.remoteAddress===host);
      await handle(req,res);
    }catch{
      // 断言和协议异常都令本次验证失败。请求正文、响应、错误上下文一律不输出。
      failed=true;
      if(!res.headersSent)respond(res,{ok:false},409);
      else res.destroy();
    }
  });
  s.setTimeout(15000,socket=>{failed=true;socket.destroy()});
  return s;
}
async function listen(s){
  s.listen(0,host);
  await once(s,"listening");
  return s.address().port;
}
async function close(s){
  if(!s.listening)return;
  const done=once(s,"close");
  s.close();
  s.closeAllConnections();
  await done;
}

function checkEnvelope(req,raw,kind,round){
  const header={
    host:host+":"+port,connection:"close","content-type":"application/json",
    accept:"application/json","content-length":String(raw.length),
  };
  expect(req.method==="POST" && req.url==="/v1/chat/completions");
  expect(req.rawHeaders.length===10 && equal(req.headers,header));
  expect(!raw.includes("RH_PRIV_"));
  const body=JSON.parse(raw.toString("utf8"));
  const instruction=body.messages[0].content;
  expect(createHash("sha256").update(instruction).digest("hex")===prompts[round]);
  const payload=body.messages[1].content;
  const parsed=JSON.parse(payload);
  expect(equal(parsed,facts[kind][round]) && payload===JSON.stringify(parsed));
  expect(equal(body,{
    model:"default_model",temperature:0,max_tokens:192,stream:false,
    messages:[{role:"system",content:instruction},{role:"user",content:payload}],
    chat_template_kwargs:{enable_thinking:false},
  }));
}

const model=server(async(req,res)=>{
  const phase=current();
  const kind=Object.hasOwn(facts,phase)?phase:"minutes";
  const round=["denied","explicit_retry","cancel_review"].includes(phase)?1:calls;
  expect(++calls<=checks[index][1]);
  const chunks=[];
  let n=0;
  for await(const chunk of req){
    n+=chunk.length;
    expect(n<=16384);
    chunks.push(chunk);
  }
  checkEnvelope(req,Buffer.concat(chunks),kind,round);
  total++;
  const message={content:round===0?JSON.stringify({kind}):"确认本机测试响应"};
  const choice={finish_reason:"stop",message};
  const reply={choices:[choice],usage:{total_tokens:9}};
  switch(phase){
    case "length": choice.finish_reason="length"; break;
    case "extra_field": message.content=JSON.stringify({kind,note:"RH_PRIV_extra"}); break;
    case "tool_call": message.tool_calls=[{name:"RH_PRIV_tool"}]; break;
    case "redirect": return respond(res,{},302,{location:"http://"+host+":"+port+"/unexpected"});
    case "partial": return respond(res,reply,200,{"Content-Length":Buffer.byteLength(JSON.stringify(reply))+1});
    case "denied": return respond(res,{error:"RH_PRIV_error"},403);
    case "cancel_plan":
    case "cancel_review":
      expect(!held);
      held=()=>respond(res,reply);
      if(waiter){waiter();waiter=null;}
      return;
  }
  respond(res,reply);
});

const control=server(async(req,res)=>{
  expect(req.method==="GET" && req.url.startsWith("/v1/test/"));
  const name=req.url.slice("/v1/test/".length);
  const ack=()=>respond(res,{ok:true,port});
  if(name==="held"){
    expect(!waiter && current().startsWith("cancel_"));
    if(held)ack();
    else waiter=ack;
    return;
  }
  if(name==="release"){
    expect(held && !waiter);
    // 只有 Rust 已确认本地停止才释放上游。客户端可能已经安全断开连接。
    held();
    released++;
    held=null;
  }else{
    expect(!held && !waiter && (index<0 || calls===checks[index][1]));
    expect(checks[index+1]?.[0]===name);
    index++;
    calls=0;
    if(name==="stop")await close(model);
  }
  ack();
});

try{
  port=await listen(model);
  const probe=await listen(control);
  const child=spawn("cargo",[
    "test","--locked","--offline","--manifest-path","apps/desktop/src-tauri/Cargo.toml",
    "--lib","trial::jobs::tests::egress::egress_roundtrip","--","--exact","--ignored","--nocapture",
  ],{
    cwd:new URL("../",import.meta.url),timeout:240000,stdio:["ignore","pipe","pipe"],
    env:{...process.env,RH_EGRESS_CONTROL:String(probe)},
  });
  let stdout="",stderr="";
  child.stdout.setEncoding("utf8").on("data",chunk=>{stdout+=chunk});
  child.stderr.setEncoding("utf8").on("data",chunk=>{stderr+=chunk});
  const [code]=await once(child,"close");
  const clean=!stdout.includes("RH_PRIV_") && !stderr.includes("RH_PRIV_");
  const complete=code===0 && clean && !failed && stdout.includes("RH_EGRESS_ASSERTIONS_DONE")
    && current()==="finished" && released===2 && total===checks.reduce((n,[,count])=>n+count,0);
  if(!complete){
    const source=stderr.split("\n").find(line=>line.includes("panicked at src/trial/jobs/tests/egress.rs:"));
    if(clean && source)console.error(source.slice(0,195));
    throw Error("外发验收失败，阶段 "+current()+"，通过请求校验 "+total+"，测试退出码 "+code);
  }
  console.log("RH_EGRESS_PASS observer=loopback confirmed_requests="+total+" two_round_jobs=3 late_releases="+released+
    " marker_hits=0 stop_offline=true generated_exports=0");
}finally{
  await Promise.all([close(control),close(model)]);
}
