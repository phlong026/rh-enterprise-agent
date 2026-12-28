// 只从正在执行的、已有的 Node 发行版组装运行时。无网络安装或模型下载。
import {createHash} from "node:crypto";
import {createReadStream,constants} from "node:fs";
import {readFile,lstat,mkdir,writeFile,copyFile,rename,mkdtemp} from "node:fs/promises";
import {join,dirname,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {spawnSync} from "node:child_process";

const repo=fileURLToPath(new URL("../",import.meta.url));
const desktop=join(repo,"apps","desktop");
const release=join(desktop,"src-tauri","target","release");
export const samples=[
 "A_流水.csv","A_台账.csv","B_流水.csv","B_台账.csv","C_进度表.csv","现场照片-1.png","现场照片-2.png",
 "C_说明.md","D_会议记录.txt","E1_缺金额列.csv","E2_混合币种.csv","E3_空单据号.csv","E4_错误金额精度.csv","E5_无效日期.csv",
 "trial-skills/minutes/SKILL.md","trial-skills/recon/SKILL.md","trial-skills/weekly-v1/SKILL.md",
 "trial-skills/weekly-v2.zip","trial-skills/needs-adaptation.zip",
];

export async function hashFile(file){
 const digest=createHash("sha256");
 for await (const chunk of createReadStream(file))digest.update(chunk);
 return digest.digest("hex");
}

async function nodeLicense(){
 const bin=dirname(process.execPath);
 for(const candidate of [join(bin,"LICENSE"),join(bin,"..","LICENSE"),join(bin,"LICENSE.txt")]){
   try{
     const text=await readFile(candidate,"utf8");
     if(text.toLowerCase().includes("node.js") && text.includes("Permission is hereby granted"))return candidate;
   }catch(error){if(error.code!=="ENOENT")throw error;}
 }
 throw Error("请使用包含同版 LICENSE 的现有 Node 发行版。");
}

export async function stageRuntime(target){
 const nodeName=process.platform==="win32"?"node.exe":"node";
 await mkdir(target);
 const entries=[
   [nodeName,process.execPath],["LICENSE",await nodeLicense()],["agent-host.mjs",join(repo,"packages","agent-host","agent-host.mjs")],
   ...samples.map(name=>["samples/"+name,join(repo,"samples",name)]),
 ];
 const files={};
 for (const [name,source] of entries) {
   if(!(await lstat(source)).isFile())throw Error("试用材料必须为普通文件。");
   const dest=join(target,name);
   await mkdir(dirname(dest),{recursive:true});
   await copyFile(source,dest,constants.COPYFILE_EXCL);
   files[name]=await hashFile(dest);
 }
 const result={version:1,node_version:process.version,arch:process.arch,platform:process.platform,node_sha256:files[nodeName],files};
 await writeFile(join(target,"manifest.json"),JSON.stringify(result,null,2)+"\n",{flag:"wx"});
 return result;
}

export async function publishRuntime(stage,dest){
 const previous=join(dirname(stage),"previous-runtime");
 const existing=await lstat(dest).catch(error=>{
   if(error.code!=="ENOENT")throw error;
   return null;
 });
 if(existing){
   if(!existing.isDirectory())throw Error("运行时目标不是普通目录。");
   const path=join(dest,"manifest.json");
   if(!(await lstat(path)).isFile())throw Error("运行时清单不可用。");
   const prior=JSON.parse(await readFile(path,"utf8"));
   if(prior.version!==1 || !prior.node_sha256 || !prior.files?.["agent-host.mjs"] ||
      prior.files[process.platform==="win32"?"node.exe":"node"]!==prior.node_sha256)throw Error("目录并非本项目的试用构建。");
   await rename(dest,previous);
 }
 try{
   await mkdir(dirname(dest),{recursive:true});
   await rename(stage,dest);
 }catch(error){
   if(existing)await rename(previous,dest);
   throw error;
 }
}

function run(command,args,options={}){
 const result=spawnSync(command,args,{stdio:"inherit",timeout:45*60*1000,...options});
 if(result.error)throw result.error;
 if(result.status!==0)throw Error("构建或自检未通过，退出码 "+result.status);
}

async function build(){
 const mac=process.platform==="darwin";
 if(!(mac||process.platform==="win32"))throw Error("当前仅打包 Windows 和 macOS。");
 if(Number(process.versions.node.split(".")[0])<22)throw Error("试用构建须使用现有 Node 22 或以上发行版。");
 const tauri=join(desktop,"node_modules","@tauri-apps","cli","tauri.js");
 const target=join(desktop,"src-tauri","target");
 await mkdir(target,{recursive:true});
 const dir=await mkdtemp(join(target,"trial-build-"));
 const stage=join(dir,"runtime");
 const manifest=await stageRuntime(stage);
 console.log("本机运行时",manifest.node_version,manifest.arch,manifest.node_sha256);
 run(process.execPath,[tauri,"build",...(mac?["--bundles","app"]:["--no-bundle"]),"--","--locked","--offline"],
   {cwd:desktop,env:{...process.env,RH_BUNDLED_NODE_SHA256:manifest.node_sha256}});
 const app=join(release,"bundle","macos","荣赫企业Agent.app");
 const dest=mac?join(app,"Contents","Resources","runtime"):join(release,"runtime");
 await publishRuntime(stage,dest);
 if(mac){
   run("/usr/bin/codesign",["--force","--sign","-","--timestamp=none",app]);
   run("/usr/bin/codesign",["--verify","--strict","--deep",app]);
   run(join(app,"Contents","MacOS","enterprise-agent"),["--trial-smoke"],{timeout:180000});
 }
 console.log("试用构建完成",mac?app:release);
}

if(process.argv[1]&&resolve(process.argv[1])===fileURLToPath(import.meta.url)){
 await build();
}
