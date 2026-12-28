// 只在新临时目录中验收当前仓库构建的企业 ZIP。业务程序只收到当前步骤所需的最小环境。
import {spawn,spawnSync} from "node:child_process";
import {tmpdir} from "node:os";
import {createHash,randomBytes} from "node:crypto";
import {lstat,mkdir,mkdtemp,readFile,readdir,realpath,rename,rm,writeFile} from "node:fs/promises";
import {basename,dirname,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {setTimeout as delay} from "node:timers/promises";
import {mediaText,offlineBlob,registrationScope} from "../../apps/admin-web/app.js";

const windows=process.platform==="win32";
const python=windows?"python":"python3";
const onlineId={tenant_id:"trial-qa",subject:"member-qa",device_id:"desk-01"};
const isolatedId={tenant_id:"trial-qa",subject:"offline-qa",device_id:"desk-02"};
const versions={online:["s-weekly","1.0.0"],isolated:["s-recon","2.0.0"]};
const digest=data=>createHash("sha256").update(data).digest("hex");
const hex=value=>typeof value==="string"&&/^[0-9a-f]{64}$/.test(value);
const exact=(value,keys)=>value&&typeof value==="object"&&!Array.isArray(value)&&
  Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const secret=()=>randomBytes(32).toString("hex");
const osEnv=Object.fromEntries(["SystemRoot","WINDIR","SystemDrive"].filter(name=>process.env[name]).map(name=>[name,process.env[name]]));
class CheckFailure extends Error {}
function check(condition,message) {if(!condition)throw new CheckFailure(message);}

export function verificationOptions(flags) {
  check(new Set(flags).size===flags.length&&flags.every(flag=>flag==="--mlx"||flag==="--deny-isolated"),
    "验收选项仅支持 --mlx 与 --deny-isolated，且不得重复");
  const deny=flags.includes("--deny-isolated"),mlx=flags.includes("--mlx");
  return {deny,mlx,onlineFlag:mlx?"--trial-managed-model-check":"--trial-managed-check",
    serverEnv:mlx?{RH_MODEL_ENDPOINT:"http://127.0.0.1:18638/v1/chat/completions",RH_MODEL_NAME:"default_model"}:{},
    readyMs:mlx?120000:35000,onlineMs:mlx?180000:90000};
}

function checkedReview(value) {
  const fields=["status","route","model","tokens","trial_units","actual_pct","plan_pct","request_fingerprint","duplicate_blocked"];
  check(exact(value,fields)&&value.status==="settled"&&value.route==="enterprise"&&value.model==="intranet-qwen"&&
    Number.isSafeInteger(value.tokens)&&value.tokens>0&&value.trial_units===100&&value.actual_pct===74&&value.plan_pct===79&&
    typeof value.request_fingerprint==="string"&&/^[0-9a-f]{16}$/.test(value.request_fingerprint)&&value.duplicate_blocked===true,
    "在线模型复核字段、授权模型、试用额度或防重复检查不符");
  return value;
}

// 审计只含请求号摘要，按该摘要与桌面回执核对。不输出请求号、模型回复或整笔流水。
export function checkedGateway(data,logs,review) {
  const enabled=review!==undefined;
  const count=enabled?1:0,units=count*100;
  const company=data.tenants[0];
  const events=logs.filter(row=>row.event.startsWith("gateway."));
  check(data.model_route===(enabled?"loopback":"unconfigured")&&data.ledger_count===count&&
    data.settlements===count&&data.spent_cents===units&&data.reserved_cents===0&&
    Array.isArray(data.pending)&&data.pending.length===0&&Number.isSafeInteger(company.quota_cents)&&
    company.budget_remaining_cents===company.quota_cents-units&&events.length===count*2&&
    !logs.some(row=>row.event==="admin.resolve"),"企业模型路由、结算次数、预占或待核对流水不符");
  if(!enabled)return;
  const {request_fingerprint}=checkedReview(review);
  const reserved=events.find(row=>row.event==="gateway.reserved");
  const settled=events.find(row=>row.event==="gateway.settled");
  check(reserved?.ref===request_fingerprint&&settled?.ref===request_fingerprint&&
    Number.isSafeInteger(reserved.id)&&Number.isSafeInteger(settled.id)&&reserved.id<settled.id,
    "服务端预占、结算和桌面回执的顺序或请求指纹不符");
  return {model_route:"loopback",request_fingerprint,reservations:1,settlements:1,trial_units:units,pending:0};
}

export function checkedResult(value,flow,sha256,mlx=false) {
  const [skill_id,version]=versions[flow];
  const guard=flow==="online"?"revoked_blocked":"model_blocked";
  const fields=["verified","flow","skill_id","version","sha256","receipt","cross_role_blocked","model_requests",guard];
  const withReview=mlx&&flow==="online";
  if(withReview)fields.push("model_review");
  check(exact(value,fields)&&value.verified===true&&value.flow===flow&&value.skill_id===skill_id&&value.version===version&&
    hex(sha256)&&value.sha256===sha256&&typeof value.receipt==="string"&&/^receipt-[0-9a-f]{64}$/.test(value.receipt)&&
    value.cross_role_blocked===true&&value.model_requests===(withReview?1:0)&&value[guard]===true,"回执、成果摘要、版本或授权边界不符");
  return {verified:true,flow,skill_id,version,sha256,receipt_sha256:digest(value.receipt),
    cross_role_blocked:true,model_requests:value.model_requests,[guard]:true,
    ...(withReview?{model_review:checkedReview(value.model_review)}:{})};
}

async function regular(path,limit) {
  const info=await lstat(path);
  check(info.isFile()&&!info.isSymbolicLink()&&info.nlink===1&&info.size>0&&info.size<=limit,"验收文件类型或大小不符");
  return info;
}
async function directory(path) {
  const info=await lstat(path);
  check(info.isDirectory()&&!info.isSymbolicLink()&&await realpath(path)===path,"验收目录不可信");
}
async function absent(path) {
  try {await lstat(path);}
  catch(error){if(error.code==="ENOENT")return;throw error;}
  throw new CheckFailure("文件已存在，请使用新的报告文件或验收目录");
}
async function input(path,limit=96*1024) {
  await regular(path,limit);
  return readFile(path);
}
const readJson=async path=>JSON.parse((await input(path)).toString("utf8"));
async function signal(folder,name,text) {
  await directory(folder);
  const final=join(folder,name);
  await absent(final);
  const temp=join(folder,secret()+".part");
  await writeFile(temp,text,{mode:0o600,flag:"wx"});
  await rename(temp,final);
}
function invokePython(args,error) {
  const result=spawnSync(python,["-I","-B",...args],{stdio:"ignore",windowsHide:true,
    env:{...osEnv,PATH:process.env.PATH},timeout:15000,killSignal:"SIGKILL"});
  check(result.status===0,error);
}
async function artifact(folder,flow,mlx=false) {
  await directory(folder);
  const name=flow==="online"?"weekly.pptx":"recon.xlsx";
  const file=join(folder,name);
  const sha256=digest(await input(file,32*1024*1024));
  const value=await readJson(join(folder,"report.json"));
  const checked=checkedResult(value,flow,sha256,mlx);
  // 和普通安装验收共用 OOXML、CRC、合成业务数字和图片检查。
  invokePython(["-c","import sys; from pathlib import Path; sys.path.insert(0,sys.argv[1]); from check_installed import verify_office; verify_office(Path(sys.argv[2]),sys.argv[3],False)",
    fileURLToPath(new URL("../check-installed/",import.meta.url)),file,flow==="online"?"weekly":"recon"],"成果结构或合成内容复核失败");
  return checked;
}
async function snapshot(folder) {
  await directory(folder);
  const rows=[];
  for(const name of ["report.json","recon.xlsx"]) {
    const path=join(folder,name);
    const stat=await regular(path,32*1024*1024);
    rows.push([name,stat.ino,stat.mtimeMs,digest(await readFile(path))]);
  }
  return JSON.stringify(rows);
}

// 仅管理本次直接启动的进程。超时后终止该组，不按进程名查找或结束其他应用。
function launch(command,cwd,env,timeout,redactions) {
  const [file,...args]=command;
  const child=spawn(file,args,{cwd,env,windowsHide:true,detached:!windows,stdio:["pipe","pipe","pipe"]});
  let done=false,failed=false,logs="";
  child.stdin.on("error",()=>{failed=true;});
  const terminate=()=>{
    if(done||!child.pid||child.exitCode!==null||child.signalCode!==null)return;
    failed=true;
    if(windows) {
      const result=spawnSync(join(osEnv.SystemRoot,"System32","taskkill.exe"),["/T","/F","/PID",String(child.pid)],
        {env:osEnv,stdio:"ignore",windowsHide:true,timeout:5000});
      if(result.status!==0)child.kill("SIGKILL");
    } else {
      try {process.kill(-child.pid,"SIGKILL");}
      catch(error){if(error.code!=="ESRCH")child.kill("SIGKILL");}
    }
  };
  const timer=setTimeout(terminate,timeout);
  const closed=new Promise(resolve=>{
    child.once("error",()=>{failed=true;});
    child.once("close",(code,signal)=>{
      done=true;
      clearTimeout(timer);
      if(code!==0||signal)failed=true;
      resolve();
    });
  });
  for(const stream of [child.stdout,child.stderr])stream.on("data",chunk=>{
    if(logs.length<65536)logs+=chunk;
    if(logs.length>=65536)terminate();
  });
  function trustedLogs() {
    return !redactions.some(value=>logs.includes(value))&&!/tok-[a-f0-9]{64}|BEGIN (?:ENCRYPTED )?PRIVATE KEY/.test(logs);
  }
  return {
    pid:child.pid,done:()=>done,port:()=>Number(logs.match(/http:\/\/127\.0\.0\.1:(\d{1,5})\/admin\//)?.[1]),
    diagnostic(){
      const steps=["pair","sync","weekly","publish","second","ready"];
      const last=logs.split("\n").map(line=>line.trim()).filter(line=>steps.some(step=>line==="RH_QA_STAGE="+step)).at(-1);
      return (last?.slice("RH_QA_STAGE=".length)??"startup")+"，退出码 "+(child.exitCode??"未知");
    },
    async finish(label,stop=false) {
      if(stop&&!done)child.stdin.end("stop\n");
      const limit=stop?setTimeout(terminate,8000):null;
      await closed;
      clearTimeout(limit);
      check(!failed,label);
      check(trustedLogs(),"进程输出包含敏感值，已中止联验");
    },
    async abort(){terminate();await closed;},
  };
}

async function start(root,work,redactions,options) {
  const [admin,passphrase]=redactions;
  const env={...osEnv,PATH:process.env.PATH,HOME:work,USERPROFILE:work,LOCALAPPDATA:work,TEMP:work,TMP:work,TMPDIR:work,
    RH_KIT_NODE:process.execPath,RH_KIT_DATA_HOME:join(work,"server-state"),RH_TENANT_ID:onlineId.tenant_id,PORT:"0",
    ADMIN_TOKEN:admin,RH_SIGNING_PASSPHRASE:passphrase,...options.serverEnv};
  const command=windows?[join(osEnv.SystemRoot,"System32","cmd.exe"),"/d","/s","/c","Start.cmd"]:["/bin/sh","./Start.command"];
  const server=launch(command,root,env,options.mlx?360000:240000,redactions);
  try {
    for(let i=0;i<240&&!server.done()&&!server.port();i++)await delay(50);
    const port=server.port();
    check(!server.done()&&port>0&&port<=65535,"企业配套服务未在本机启动");
    async function call(path,body,expected=200) {
      const response=await fetch("http://127.0.0.1:"+port+"/v1/admin/"+path,{
        method:body?"POST":"GET",redirect:"error",credentials:"omit",cache:"no-store",signal:AbortSignal.timeout(6000),
        headers:{authorization:"Bearer "+admin,"content-type":"application/json"},
        body:body?JSON.stringify(body):undefined,
      });
      check(response.status===expected,"企业管理接口返回状态不符 "+path);
      return response.json();
    }
    return {port,call,stop:()=>server.finish("企业配套服务无法正常停止",true)};
  } catch(error){await server.abort();throw error;}
}

async function desktopEnvironment(work) {
  const state=join(work,"desktop");
  await mkdir(state);
  for(const name of ["home","appdata","local","empty","tmp"])await mkdir(join(state,name));
  const home=join(state,"home"),temp=join(state,"tmp");
  return {...osEnv,HOME:home,USERPROFILE:home,PATH:join(state,"empty"),LANG:"zh_CN.UTF-8",
    APPDATA:join(state,"appdata"),LOCALAPPDATA:join(state,"local"),TMPDIR:temp,TEMP:temp,TMP:temp};
}
async function waitForReady(processInfo,folder,readyMs) {
  const ready=join(folder,"ready.json");
  for(let i=0;i<readyMs/50&&!processInfo.done();i++) {
    try {
      await directory(folder);
      const data=await readJson(ready);
      check(exact(data,["ready"])&&data.ready===true,"桌面撤权同步标记无效");
      return;
    } catch(error) {
      if(error.code!=="ENOENT"&&!(error instanceof SyntaxError))throw error;
    }
    await delay(50);
  }
  if(processInfo.done())throw new CheckFailure("在线桌面提前退出，最后阶段 "+processInfo.diagnostic());
  throw new CheckFailure("在线桌面未在时限内完成首份成果并准备第二次确认，最后阶段 "+processInfo.diagnostic());
}

async function auditRows(call) {
  const rows=[];
  for(let offset=0;offset<1000;offset+=100) {
    const page=await call("audit?limit=100&offset="+offset);
    check(page.limit===100&&page.offset===offset&&Array.isArray(page.logs)&&page.logs.length<=100,"验收审计分页异常");
    rows.push(...page.logs);
    if(page.logs.length<100)return rows;
  }
  throw new CheckFailure("本次空库验收的审计记录异常过多");
}

async function exercise(work,server,command,options,redactions) {
  const {deny,mlx,onlineFlag,onlineMs,readyMs}=options;
  const {call,port}=server;
  const env=await desktopEnvironment(work);
  const initial=await call("overview");
  const key=initial.public_key_hex;
  check(initial.mode==="trial"&&initial.storage==="sqlite"&&initial.model_route===(mlx?"loopback":"unconfigured")&&
    initial.users===0&&initial.devices===0&&initial.ledger_count===0&&hex(key)&&
    initial.tenants[0].tenant_id===onlineId.tenant_id,"企业试用初始状态不符合联验要求");
  redactions.push(key);
  const member=(identity,role)=>call("members",{...identity,role,department:"合成试用组"});
  const revoke=async identity=>{
    const value=await call("revoke",{tenant_id:identity.tenant_id,device_id:identity.device_id});
    check(value.ok===true&&Number.isSafeInteger(value.revocation_seq),"停用设备未生效");
    await call("pair",identity,403);
    return value.revocation_seq;
  };
  const launchDesktop=async (flag,pair)=>{
    const online=flag===onlineFlag;
    const cmd=deny&&!online?["/usr/bin/sandbox-exec","-p","(version 1)(allow default)(deny network*)",...command]:command;
    const variables=online?{RH_TRIAL_PAIR:JSON.stringify(pair)}:{RH_TRIAL_PUBLIC_KEY:key};
    const proc=launch([...cmd,flag],dirname(env.TMPDIR),{...env,...variables},online?onlineMs:55000,redactions);
    const folder=join(env.TMPDIR,(online?"Ronghe-Managed-Check-":"Ronghe-Isolated-Check-")+proc.pid);
    try {
      if(online) {
        await waitForReady(proc,folder,readyMs);
        const logs=await auditRows(call);
        check(logs.some(item=>item.event==="auth.issued")&&logs.some(item=>item.event==="skills.download"&&
          item.ref===digest("s-weekly").slice(0,16)),"没有服务端配对及周报下载记录");
        await revoke(onlineId);
        await signal(folder,"revoked.json",JSON.stringify({revoked:true}));
      }
      await proc.finish("桌面验收未正常退出 "+flag.split("=")[0]);
      check((await readdir(env.PATH)).length===0,"桌面验收写入了空 PATH");
      return {folder,pid:proc.pid};
    } finally {await proc.abort();}
  };

  await member(onlineId,"工程");
  await call("pilot",{subject:onlineId.subject,device_id:onlineId.device_id,skill_id:"s-weekly",version:"1.0.0"});
  const pair=await call("pair",onlineId);
  check(exact(pair,["tenant_id","subject","device_id","public_key_hex","pairing_code","expires_at"])&&
    Object.entries(onlineId).every(([k,v])=>pair[k]===v)&&pair.public_key_hex===key&&
    /^pair-[a-f0-9]{64}$/.test(pair.pairing_code)&&pair.expires_at>Date.now(),"配对记录不属于本次验收");
  redactions.push(pair.pairing_code);
  const {expires_at,...oneTime}=pair;
  const managed=await launchDesktop(onlineFlag,{...oneTime,port});
  const online=await artifact(managed.folder,"online",mlx);
  if(mlx)checkedGateway(await call("overview"),await auditRows(call),online.model_review);

  await member(isolatedId,"财务");
  const registered=await launchDesktop("--trial-isolated-register");
  await directory(registered.folder);
  const registration=(await input(join(registered.folder,"registration.json"),4096)).toString("utf8");
  const data=await call("overview");
  const scope=registrationScope(registration,data);
  check(Object.entries(isolatedId).every(([k,v])=>scope.registration[k]===v)&&data.public_key_hex===key&&
    scope.role==="财务"&&scope.skills.length===1&&scope.skills[0].skill_id==="s-recon","目标设备身份或岗位不符");
  const enrollment={subject:isolatedId.subject,device_id:isolatedId.device_id,challenge:scope.registration.challenge,skills:["s-recon"]};
  const kit=await call("offline-kit",enrollment);
  await signal(registered.folder,"kit.json",await offlineBlob(kit,data,scope,enrollment.skills).text());
  await launchDesktop("--trial-isolated-open="+registered.pid);
  const isolated=await artifact(registered.folder,"isolated");
  check(online.receipt_sha256!==isolated.receipt_sha256,"两份成果回执重复");
  const before=await snapshot(registered.folder);
  const revoked=await revoke(isolatedId);
  const after=await call("overview");
  check(after.revocation_seq===revoked&&revoked>kit.grant.policy.revocation_seq&&
    after.public_key_hex===key&&after.bindings.length===2&&
    after.bindings.every(row=>!row.device_active),"撤权、签名或模型流水状态不符");
  const media=await call("revocation-media",{});
  await signal(registered.folder,"revocation.json",mediaText(media,after));
  const logs=await auditRows(call);
  const gateway=checkedGateway(after,logs,online.model_review);
  check(logs.filter(row=>row.event==="admin.revoke").length===2&&
    logs.filter(row=>row.event==="admin.offline_kit").length===1&&
    logs.filter(row=>row.event==="admin.revocation_media").length===1,"服务端撤权或签发审计不符");
  await server.stop();
  await absent(join(registered.folder,"recheck.json"));
  await launchDesktop("--trial-isolated-revoke="+registered.pid);
  const recheck=await readJson(join(registered.folder,"recheck.json"));
  check(exact(recheck,["verified","unchanged","revoked_blocked","replay_blocked"])&&
    Object.values(recheck).every(value=>value===true)&&before===await snapshot(registered.folder),
    "撤权复验未通过，或先前成果和回执发生变化");
  return {online,isolated,recheck,server_stopped_before_recheck:true,isolated_network_denied:deny,
    model_requests:online.model_requests,...(mlx?{gateway}:{}),service_revocations:2,enterprise_identity_sha256:digest(key)};
}

export async function runChecks(archive,command,flags=[]) {
  // 沿用早期脚本直接传入的 deny 布尔值。只有命令行明确提供 --mlx 才配置模型。
  const options=verificationOptions(typeof flags==="boolean"?(flags?["--deny-isolated"]:[]):flags);
  const {deny}=options;
  check(process.versions.node.split(".")[0]==="24","请使用现有 Node.js 24");
  check(!deny||process.platform==="darwin","仅 macOS 支持 --deny-isolated");
  if(deny)check((await lstat("/usr/bin/sandbox-exec")).isFile(),"缺少 macOS 隔离工具");
  const zip_sha256=digest(await input(archive,16*1024*1024));
  const checksum=(await input(archive+".sha256",1024)).toString("ascii").trim();
  check(checksum===zip_sha256+"  "+basename(archive),"配套 ZIP 校验失败");
  // 试用包可能放在很深的目录。Windows 工作目录还需要给租户隔离路径、子进程与 SQLite 留空间。
  const work=await mkdtemp(join(await realpath(tmpdir()),"rh-"));
  const root=join(work,"企业包");
  try {
    invokePython([fileURLToPath(new URL("build.py",import.meta.url)),"--unpack-test",archive,root],
      "ZIP 文件清单、许可或内容与本次构建不符");
    const redactions=[secret(),secret()];
    const server=await start(root,work,redactions,options);
    try {
      const result=await exercise(work,server,command,options,redactions);
      return {zip_sha256,...result};
    } finally {await server.stop();}
  } finally {await rm(work,{recursive:true,force:true,maxRetries:4,retryDelay:150});}
}

async function main(args) {
  check(args.length>=3&&args.length<=5,
    "用法 node scripts/enterprise-kit/verify-installed.mjs <企业包ZIP> <桌面程序> <新报告.json> [--mlx] [--deny-isolated]");
  const [archive,exe,report]=args.slice(0,3).map(path=>resolve(path));
  check(basename(exe)===(windows?"enterprise-agent.exe":"enterprise-agent")&&report.endsWith(".json"),
    "请指定安装目录下的桌面程序和新 JSON 报告");
  await absent(report);
  const before=digest(await input(exe,512*1024*1024));
  const result=await runChecks(archive,[exe],args.slice(3));
  check(before===digest(await input(exe,512*1024*1024)),"验收期间桌面程序发生变化");
  const evidence={verified:true,synthetic:true,platform:process.platform,arch:process.arch,runtime:process.version,
    verified_at_utc:new Date().toISOString(),desktop_sha256:before,...result};
  await writeFile(report,JSON.stringify(evidence,null,2)+"\n",{flag:"wx",mode:0o600});
  console.log(result.model_requests===1
    ?"企业包与桌面程序联验通过，已核对本机模型单次结算、在线试投、隔离对账和撤权。"
    :"企业包与桌面程序联验通过，已核对在线试投、隔离对账、成果回执和撤权。");
}

if(import.meta.main) {
  try { await main(process.argv.slice(2)); }
  catch(error) {
    console.error(error instanceof CheckFailure?error.message:"企业安装联验失败，请核对本次 ZIP、运行环境及桌面回执。");
    process.exitCode=1;
  }
}
