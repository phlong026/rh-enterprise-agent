// T40 使用临时回环观察器。只有通过 protocol.mjs 的固定合成数据才能转给现有本机模型。
import { once } from "node:events";
import { createServer, request } from "node:http";
import { spawn } from "node:child_process";
import { inspectRequest, inspectResponse, checkSchedule } from "./protocol.mjs";

if(process.argv.length!==3||process.argv[2]!=="--mlx"){
  console.error("本命令会发送 8 次合成请求。仅在本机已有试用 MLX 服务时显式加 --mlx。");
  process.exit(2);
}

const host="127.0.0.1", path="/v1/chat/completions";
const stages=["start","cancel-plan","sent","drain","cancel-review","sent","drain","stop","finish"];
const timings=[], normal=[], cancels=[];
let cursor=0, active=0, peak=0, failed=false, pair=[], pending, port;
const check=ok=>{ if(!ok)throw Error("试验条件未满足"); };
const ms=start=>Math.round(performance.now()-start);
const current=()=>stages[cursor-1]??"startup";

async function readBody(stream,limit){
  let bytes=0;
  const chunks=[];
  for await(const chunk of stream){
    bytes+=chunk.length;
    check(bytes<=limit);
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

function reply(res,value){
  const data=JSON.stringify(value);
  res.writeHead(200,{"Content-Type":"application/json","Content-Length":Buffer.byteLength(data)});
  res.end(data);
}

function observe(handle){
  const server=createServer({headersTimeout:8000,requestTimeout:10000},async(req,res)=>{
    try{
      check(!failed&&req.socket.remoteAddress===host);
      await handle(req,res);
    }catch{
      failed=true;
      res.destroy();
    }
  });
  server.setTimeout(48000,socket=>{failed=true;socket.destroy();});
  return server;
}

async function launch(server){
  server.listen(0,host);
  await once(server,"listening");
  return server.address().port;
}
async function close(server){
  if(server.listening){
    const closed=once(server,"close");
    server.close();
    server.closeAllConnections();
    await closed;
  }
}

function infer({body,tag},cancel){
  const bytes=Buffer.from(JSON.stringify(body));
  const start=performance.now();
  const upstream=request({
    host,port:18638,method:"POST",path,agent:false,signal:AbortSignal.timeout(35000),
    headers:{"Content-Type":"application/json","Content-Length":bytes.length,"Accept":"application/json","Connection":"close"},
  });
  upstream.once("finish",()=>{
    active++;
    peak=Math.max(peak,active);
    if(cancel){cancel.sentAt=performance.now();cancel.sent.resolve();}
  });
  const response=once(upstream,"response");
  upstream.end(bytes);
  return response.then(async([res])=>{
    check(res.statusCode===200);
    const result=await readBody(res,512*1024);
    const tokens=inspectResponse(tag,result);
    timings.push({tag,total_tokens:tokens,elapsed_ms:ms(start),discarded:!!cancel});
    if(cancel)cancel.finishedAt=performance.now();
    return result;
  }).finally(()=>{active--;});
}

const model=observe(async(req,res)=>{
  check(req.method==="POST"&&req.url===path&&!req.headers.authorization);
  const body=await readBody(req,16384);
  const tag=inspectRequest(body);
  if(pending){
    const cancel=pending;
    check(!cancel.started&&tag===cancel.tag);
    cancel.started=true;
    // 不发送迟到的响应。只有真实客户端断开连接后才允许进入下一阶段。
    res.once("close",()=>{
      cancel.closedAt=performance.now();
      cancel.closed.resolve();
    });
    await infer({body,tag},cancel);
    cancel.done.resolve();
    return;
  }
  check(current()==="start"&&normal.length<6);
  normal.push(tag);
  if(normal.length<=2){
    check(["minutes.plan","recon.plan"].includes(tag)&&normal.indexOf(tag)===normal.length-1);
    pair.push({body,tag,res});
    if(pair.length===2){
      // 先等两个独立 Rust 工作区都发来规划，再同时写入 MLX 的两个连接。
      await Promise.all(pair.map(async item=>reply(item.res,await infer(item))));
      pair=[];
    }
    return;
  }
  check(tag===["minutes.review","recon.review","weekly.plan","weekly.review"][normal.length-3]);
  reply(res,await infer({body,tag}));
});

const control=observe(async(req,res)=>{
  const next=stages[cursor];
  check(next&&req.method==="GET"&&req.url==="/v1/test/"+next);
  cursor++;
  if(next.startsWith("cancel-")){
    checkSchedule(normal);
    check(!pending&&peak===2&&active===0);
    pending={tag:next==="cancel-plan"?"minutes.plan":"minutes.review",
      sent:Promise.withResolvers(),closed:Promise.withResolvers(),done:Promise.withResolvers()};
  }else if(next==="sent"){
    await pending.sent.promise;
    pending.ackAt=performance.now();
  }else if(next==="drain"){
    await Promise.all([pending.closed.promise,pending.done.promise]);
    check(pending.closedAt>=pending.ackAt&&pending.ackAt>=pending.sentAt);
    cancels.push({tag:pending.tag,client_disconnect_ms:Math.round(pending.closedAt-pending.ackAt),
      returned_after_disconnect:pending.finishedAt>pending.closedAt});
    pending=null;
  }else if(next==="stop"){
    check(active===0&&cancels.length===2);
    await close(model);
  }
  reply(res,{ok:true,port});
});

try{
  port=await launch(model);
  const controlPort=await launch(control);
  const child=spawn("cargo",["test","--locked","--offline","--manifest-path","apps/desktop/src-tauri/Cargo.toml",
    "--lib","trial::jobs::tests::live_model::t40_two_in_flight_cancel_and_outage","--","--exact","--ignored","--nocapture"],{
    cwd:new URL("../../",import.meta.url),timeout:240000,stdio:["ignore","pipe","pipe"],
    env:{...process.env,RH_LOCAL_PROBE_CONTROL:String(controlPort)},
  });
  let stdout="",stderr="";
  child.stdout.setEncoding("utf8").on("data",chunk=>{stdout+=chunk;});
  child.stderr.setEncoding("utf8").on("data",chunk=>{stderr+=chunk;});
  const [code]=await once(child,"close");
  if(code!==0){
    const reason=stderr.split("\n").find(line=>line.includes("panicked at src/trial/jobs/tests/live_model.rs:"));
    if(reason)console.error(reason.slice(0,168));
  }
  check(code===0&&stdout.includes("T40_CLIENT_ASSERTIONS_DONE")&&!failed&&current()==="finish");
  check(normal.length===6&&peak===2&&active===0&&timings.length===8&&cancels.length===2);
  console.log(JSON.stringify({
    passed:true,observed_at:new Date().toISOString(),platform:process.platform,arch:process.arch,
    endpoint:"127.0.0.1:18638",requested_model:"default_model",temperature:0,max_tokens:192,
    normal_calls:normal.length,max_in_flight:peak,cancelled_calls:cancels.length,
    cancellation:cancels,upstream_generation_cancelled:null,results:timings,
    planning_cancel_new_drafts:0,review_cancel_draft_unchanged:true,
    publication_intents:0,exports:0,stopped_relay_plan:"failed",stopped_relay_review:"failed",
    network_capture:false,
  },null,2));
}catch{
  console.error("T40 未通过。阶段 "+current()+"，已核验响应 "+timings.length+"，峰值并发 "+peak+"。");
  process.exitCode=1;
}finally{
  await Promise.all([close(model),close(control)]);
}
