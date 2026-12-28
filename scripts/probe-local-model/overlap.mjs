// 双单安装验收只接收一条固定的合成规划请求。保持连接，等待应用主动取消。
import childProcess from "node:child_process";
import { once } from "node:events";
import { lstatSync, writeFileSync } from "node:fs";
import { lstat, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import http from "node:http";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import { inspectRequest } from "./protocol.mjs";

function check(ok){
  if(!ok)throw Error("双任务的请求、中断或草稿记录不符");
}

export function overlapObserver(){
  let state="new";
  return {
    receive(body){
      try{
        check(state==="new"&&inspectRequest(body)==="weekly.plan");
        state="waiting";
      }catch(error){state="failed";throw error;}
    },
    disconnected(afterBoth){
      if(state!=="waiting"||!afterBoth){state="failed";check(false);}
      state="cancelled";
    },
    verify(report){
      check(state==="cancelled"&&isDeepStrictEqual(report,{
        source:"packaged_webview",scenario:"overlap",verified:true,
        os:process.platform==="win32"?"windows":"macos",arch:process.arch==="x64"?"x86_64":"aarch64",
        tasks:2,drafts:1,publications:0,
        weekly:{status:"cancelled",revision:0,completed:0,total:3},
        recon:{status:"review",revision:1,completed:3,net_difference_cents:-8000,unchanged:true},
      }));
      return {test:"installed_overlap_fixture",real_model:false,confirmed_requests:1,
        requests:["weekly.plan"],client_cancelled:true,host_report:report};
    },
  };
}

async function desktopEnvironment(dir){
  const system=Object.fromEntries(["SystemRoot","WINDIR","SystemDrive","ProgramFiles","ProgramFiles(x86)"]
    .filter(key=>process.env[key]).map(key=>[key,process.env[key]]));
  for(const folder of ["home","empty","appdata","local"])await mkdir(join(dir,folder));
  return {...system,HOME:join(dir,"home"),USERPROFILE:join(dir,"home"),LANG:"zh_CN.UTF-8",
    APPDATA:join(dir,"appdata"),LOCALAPPDATA:join(dir,"local"),TMPDIR:dir,TMP:dir,TEMP:dir,PATH:join(dir,"empty")};
}

export async function exercise(executable,destination){
  const app=resolve(executable);
  check(basename(app)===(process.platform==="win32"?"enterprise-agent.exe":"enterprise-agent"));
  try{
    await lstat(destination);
    throw Object.assign(Error("请使用全新的报告路径"),{code:"EEXIST"});
  }catch(error){if(error.code!=="ENOENT")throw error;}
  const probe=overlapObserver();
  let dir,base,closing,failed=false,requests=0;
  const server=http.createServer({headersTimeout:8000,requestTimeout:10000},async(req,res)=>{
    try{
      check(++requests===1&&!failed&&base&&req.method==="POST"&&req.url==="/v1/chat/completions"&&
        req.headers.host==="127.0.0.1:18638"&&req.headers["content-type"]==="application/json"&&
        !Object.hasOwn(req.headers,"authorization")&&!Object.hasOwn(req.headers,"cookie")&&
        Number(req.headers["content-length"])<8192);
      const chunks=[];
      let size=0;
      for await(const part of req){size+=part.length;check(size<8192);chunks.push(part);}
      check(size===Number(req.headers["content-length"])&&!res.destroyed);
      probe.receive(JSON.parse(Buffer.concat(chunks).toString("utf8")));
      writeFileSync(join(base,"overlap.received"),"",{flag:"wx"});
      // 先于宿主 90 秒预算超时失败，绝不把超时或验收程序的退出记为用户停止。
      const timer=setTimeout(()=>{failed=true;res.destroy();},75000);
      res.once("close",()=>{
        clearTimeout(timer);
        try{
          const before=lstatSync(join(base,"overlap.both"));
          probe.disconnected(!failed&&!closing&&!res.writableEnded&&before.isFile()&&before.size===0);
          writeFileSync(join(base,"overlap.closed"),"",{flag:"wx"});
        }catch{failed=true;}
      });
    }catch{failed=true;res.writeHead(400);res.end();}
  });
  // 必须在创建验收窗口前独占该端口，不能借用正在运行的服务。
  server.listen({port:18638,host:"127.0.0.1",exclusive:true});
  await once(server,"listening");
  function shutdown(){
    if(!closing){
      closing=once(server,"close");
      server.close();
      server.closeAllConnections();
    }
    return closing;
  }
  try{
    dir=await mkdtemp(join(tmpdir(),"Ronghe-Overlap-"));
    const child=childProcess.spawn(app,["--trial-ui-overlap"],{stdio:"ignore",timeout:150000,
      windowsHide:true,killSignal:"SIGKILL",cwd:dir,env:await desktopEnvironment(dir)});
    const exited=once(child,"exit");
    if(child.pid){
      base=join(dir,"Ronghe-UI-Check-"+child.pid);
      try{writeFileSync(join(dir,"overlap-"+child.pid+".ready"),"",{flag:"wx"});}
      catch(error){child.kill("SIGKILL");await exited;throw error;}
    }
    const [code]=await exited;
    await shutdown();
    const file=join(base,"ui-report.json"),info=await lstat(file);
    check(info.isFile()&&info.size<8192);
    const report=JSON.parse(await readFile(file,"utf8"));
    if(code!==0)throw Object.assign(Error("界面验收中断"),{phase:Number(report.stopped_at)});
    check(!failed&&requests===1);
    const proof=probe.verify(report);
    await writeFile(destination,JSON.stringify(proof,null,2)+"\n",{flag:"wx"});
  }finally{
    await shutdown();
    if(dir)await rm(dir,{recursive:true,force:true,maxRetries:4});
  }
}

if(process.argv[1]&&resolve(process.argv[1])===fileURLToPath(import.meta.url)){
  try{
    if(process.argv[2]!=="--fixture"||process.argv.length!==5)throw Error("参数无效");
    await exercise(process.argv[3],process.argv[4]);
    console.log("安装版双任务验收通过。周报规划已停止，对账保留一份待确认草稿，未另存或调用真实模型。");
  }catch(error){
    console.error(error.code==="EADDRINUSE"?"本机 18638 端口已占用，没有启动试装程序。":
      error.code==="EEXIST"?"请使用全新报告路径。":
      Number.isSafeInteger(error.phase)?"双任务界面验收中断，步骤 "+error.phase:
      "双任务验收未通过，请核对 --fixture、试装程序、全新报告路径和界面运行环境。");
    process.exitCode=1;
  }
}
