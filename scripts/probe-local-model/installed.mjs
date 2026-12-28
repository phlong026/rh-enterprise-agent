// 安装版协议对照。只在本机临时端点应答六个已核对请求，绝不连接任何上游。
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import { inspectRequest, inspectResponse } from "./protocol.mjs";

const advice={
  weekly:"实际完成率 74%，低于计划 5 个百分点。",
  recon:"流水减台账的差额为 -80 元。",
  minutes:"请核对 2 项行动。",
};
const steps=Object.keys(advice).flatMap(kind=>[kind+".plan",kind+".review"]);
function requireMatch(ok){
  if(!ok)throw Error("安装界面与本机测试端点的六次记录不符");
}
export function installedObserver(){
  const seen=new Map();
  let failed=false;
  return {
    receive(body){
      try{
        const tag=inspectRequest(body);
        requireMatch(!failed&&steps[seen.size]===tag);
        const [kind,stage]=tag.split(".");
        const content=stage==="plan"?JSON.stringify({kind}):advice[kind];
        // 用不同的模拟用量将每次应答绑定到界面保存的对应记录。
        const result={choices:[{finish_reason:"stop",message:{role:"assistant",content}}],
          usage:{total_tokens:701+seen.size}};
        seen.set(tag,{tokens:inspectResponse(tag,result),fields:JSON.parse(body.messages[1].content)});
        return result;
      }catch(error){failed=true;throw error;}
    },
    verify(report){
      requireMatch(!failed&&seen.size===6&&report.verified===true&&report.source==="packaged_webview"&&
        report.model_calls===6&&Array.isArray(report.artifacts)&&report.artifacts.length===3);
      for(const kind of Object.keys(advice)){
        const model=report.artifacts.find(row=>row.kind===kind)?.model;
        const plan=seen.get(kind+".plan"),review=seen.get(kind+".review");
        requireMatch(model?.planning?.kind===kind&&model.planning.tokens===plan.tokens&&
          model.review?.tokens===review.tokens&&model.review.status==="settled"&&
          model.review.route==="local"&&isDeepStrictEqual(model.review.fields,review.fields));
      }
      return {test:"installed_loopback_fixture",real_model:false,confirmed_requests:seen.size,
        requests:[...seen.keys()],host_report:report};
    }
  };
}

async function exercise(executable,destination){
  const app=resolve(executable);
  requireMatch(basename(app)===(process.platform==="win32"?"enterprise-agent.exe":"enterprise-agent"));
  const probe=installedObserver();
  const dir=await mkdtemp(join(tmpdir(),"荣赫-合成协议-"));
  let failed=false;
  const server=createServer({headersTimeout:8000,requestTimeout:10000},async(req,res)=>{
    try{
      requireMatch(req.method==="POST"&&req.url==="/v1/chat/completions"&&!req.headers.authorization);
      const chunks=[];
      let size=0;
      for await(const part of req){size+=part.length;requireMatch(size<8192);chunks.push(part);}
      const result=probe.receive(JSON.parse(Buffer.concat(chunks).toString("utf8")));
      const text=JSON.stringify(result);
      res.writeHead(200,{"Content-Type":"application/json","Content-Length":Buffer.byteLength(text),"Connection":"close"});
      res.end(text);
    }catch{failed=true;res.writeHead(400);res.end();}
  });
  // 必须先独占固定测试端口。若已有其他服务，不启动应用，也不向它提交样例。
  server.listen(18638,"127.0.0.1");
  await once(server,"listening");
  try{
    const child=spawn(app,["--trial-ui-model"],{stdio:["ignore","ignore","inherit"],timeout:240000,
      windowsHide:true,env:{...process.env,TMPDIR:dir,TMP:dir,TEMP:dir}});
    const [code]=await once(child,"exit");
    const path=join(dir,"Ronghe-UI-Check-"+child.pid,"ui-report.json");
    const report=JSON.parse(await readFile(path,"utf8"));
    if(code!==0)throw Error("安装界面流程中断，步骤 "+Number(report.stopped_at));
    requireMatch(!failed&&report.os===(process.platform==="win32"?"windows":"macos")&&
      report.arch===(process.arch==="x64"?"x86_64":"aarch64"));
    const proof=probe.verify(report);
    await writeFile(destination,JSON.stringify(proof,null,2)+"\n",{flag:"wx"});
    console.log("安装版三类任务的六次请求已逐笔核对。使用固定合成应答，未调用真实模型。");
  }finally{
    const closed=once(server,"close");
    server.close();
    server.closeAllConnections();
    await closed;
  }
}

if(process.argv[1]&&resolve(process.argv[1])===fileURLToPath(import.meta.url)){
  if(process.argv[2]!=="--fixture"||process.argv.length!==5)throw Error("请指定 --fixture、试装程序和全新报告路径");
  await exercise(process.argv[3],process.argv[4]);
}
