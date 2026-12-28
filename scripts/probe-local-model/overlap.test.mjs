import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import childProcess from "node:child_process";
import http from "node:http";
import { EventEmitter } from "node:events";
import { Readable } from "node:stream";
import { mkdtemp, readFile, writeFile, mkdir, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { overlapObserver } from "./overlap.mjs";

const model=readFileSync(new URL("../../apps/desktop/src-tauri/src/trial/model.rs",import.meta.url),"utf8");
const instruction=model.split('const PLAN: &str = r#"')[1].split('"#;')[0];
const request=(data={documents:0,images:2,tables:1})=>({
  model:"default_model",temperature:0,stream:false,max_tokens:192,chat_template_kwargs:{enable_thinking:false},
  messages:[{role:"system",content:instruction},{role:"user",content:JSON.stringify(data)}],
});
const report={source:"packaged_webview",scenario:"overlap",verified:true,
  os:process.platform==="win32"?"windows":"macos",arch:process.arch==="x64"?"x86_64":"aarch64",
  tasks:2,drafts:1,publications:0,weekly:{status:"cancelled",revision:0,completed:0,total:3},
  recon:{status:"review",revision:1,completed:3,net_difference_cents:-8000,unchanged:true}};

test("只接受一条周报规划，确认双单并存后客户端主动断开才可出报告",()=>{
  const probe=overlapObserver();
  assert.throws(()=>probe.verify(report));
  probe.receive(request());
  assert.throws(()=>probe.verify(report));
  probe.disconnected(true);
  assert.deepEqual(probe.verify(report),{test:"installed_overlap_fixture",real_model:false,confirmed_requests:1,
    requests:["weekly.plan"],client_cancelled:true,host_report:report});
  for(const bad of [
    {scenario:"smoke"},{source:"mock"},{tasks:3},{drafts:2},{publications:1},{verified:false},{os:"unknown"},
    {weekly:{...report.weekly,status:"failed"}},{weekly:{...report.weekly,completed:1}},
    {recon:{...report.recon,revision:2}},{recon:{...report.recon,unchanged:false}},
    {recon:{...report.recon,net_difference_cents:8000}},{path:"RH_PRIV_path"},
  ])assert.throws(()=>probe.verify({...report,...bad}));
  assert.throws(()=>probe.receive(request()));
  assert.throws(()=>probe.verify(report));
});

test("拒绝提前断开、重复提交、其它业务、改写提示或夹带材料",()=>{
  for(const attempt of [
    p=>p.disconnected(true),
    p=>{p.receive(request());p.disconnected(false);},
    p=>{p.receive(request());p.receive(request());},
    p=>p.receive(request({documents:0,images:0,tables:2})),
    p=>p.receive({...request(),tools:[]}),
    p=>p.receive(request({documents:0,images:2,tables:1,body:"RH_PRIV_text"})),
  ]){
    const p=overlapObserver();
    assert.throws(()=>attempt(p));
    assert.throws(()=>p.receive(request()));
    assert.throws(()=>p.verify(report));
  }
});

// 默认单测替换监听和子进程，不能占用机器上的真实服务或启动任何窗口。
async function mockLaunch(t,busy=false,repeat=false){
  const {exercise}=await import("./overlap.mjs");
  const dir=await mkdtemp(join(tmpdir(),"rh-overlap-test-"));
  t.after(()=>rm(dir,{recursive:true,force:true,maxRetries:3}));
  const file=join(dir,"proof.json"),app=join(dir,process.platform==="win32"?"enterprise-agent.exe":"enterprise-agent");
  let handler,bound=false;
  const listener=t.mock.method(http,"createServer",(_,callback)=>{
    handler=callback;
    const server=new EventEmitter();
    server.listen=options=>{
      assert.deepEqual(options,{host:"127.0.0.1",port:18638,exclusive:true});
      queueMicrotask(()=>{
        if(busy)server.emit("error",Object.assign(Error("busy"),{code:"EADDRINUSE"}));
        else {bound=true;server.emit("listening");}
      });
    };
    server.close=()=>{bound=false;server.emit("close");};
    server.closeAllConnections=()=>assert.equal(bound,false);
    return server;
  });
  const launch=t.mock.method(childProcess,"spawn",(binary,flags,{env})=>{
    assert.equal(bound,true);
    assert.equal(binary,app);
    assert.deepEqual(flags,["--trial-ui-overlap"]);
    assert.equal(env.TEMP,env.TMPDIR);
    assert.equal(env.TMP,env.TMPDIR);
    assert.ok(env.HOME.startsWith(env.TMPDIR));
    assert.ok(!env.ADMIN_TOKEN&&!env.NODE_OPTIONS);
    const child=new EventEmitter();
    child.pid=process.pid;
    const base=join(env.TMPDIR,"Ronghe-UI-Check-"+child.pid);
    setImmediate(async()=>{
      try{
        assert.equal((await readdir(env.PATH)).length,0);
        assert.equal((await readFile(join(env.TMPDIR,"overlap-"+child.pid+".ready"))).length,0);
        await mkdir(base);
        const payload=Buffer.from(JSON.stringify(request()));
        const req=Object.assign(Readable.from([payload]),{method:"POST",url:"/v1/chat/completions",
          headers:{host:"127.0.0.1:18638","content-type":"application/json","content-length":String(payload.length)}});
        const res=new EventEmitter();
        await handler(req,res);
        assert.equal((await readFile(join(base,"overlap.received"))).length,0);
        await writeFile(join(base,"overlap.both"),"",{flag:"wx"});
        res.emit("close");
        assert.equal((await readFile(join(base,"overlap.closed"))).length,0);
        if(repeat){
          // 第二条只发请求头。不能等到读完整个请求才发现多了一次调用。
          const partial=Object.assign(new Readable({read(){}}),{method:req.method,url:req.url,headers:req.headers});
          void handler(partial,{writeHead(){},end(){}});
        }
        await writeFile(join(base,"ui-report.json"),JSON.stringify(report));
        child.emit("exit",0);
      }catch(error){child.emit("error",error);}
    });
    return child;
  });
  return {run:()=>exercise(app,file),file,listener,launch};
}

test("独占固定地址失败时不启动应用、不发样例",async t=>{
  const {run,launch}=await mockLaunch(t,true);
  await assert.rejects(run,{code:"EADDRINUSE"});
  assert.equal(launch.mock.callCount(),0);
});

test("拒绝已有报告，连临时测试端口也不打开",async t=>{
  const {run,file,listener}=await mockLaunch(t);
  await writeFile(file,"preserve");
  await assert.rejects(run);
  assert.equal(listener.mock.callCount(),0);
  assert.equal(await readFile(file,"utf8"),"preserve");
});

test("固定子进程参数、隔离工作区、三处握手与脱敏报告相符",async t=>{
  const {run,file,launch}=await mockLaunch(t);
  await run();
  const result=JSON.parse(await readFile(file,"utf8"));
  assert.deepEqual(result.host_report,report);
  assert.equal(result.real_model,false);
  assert.equal(result.client_cancelled,true);
  assert.equal(launch.mock.callCount(),1);
});

test("中断后的额外请求即使只有头部也使本次报告失效",async t=>{
  const {run,file}=await mockLaunch(t,false,true);
  await assert.rejects(run);
  await assert.rejects(readFile(file),{code:"ENOENT"});
});
