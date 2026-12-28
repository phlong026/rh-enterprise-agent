import {test} from "node:test";
import {strict as assert} from "node:assert";
import {mkdtemp,writeFile,readFile,access,rm} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {stageRuntime, hashFile} from "./build-trial.mjs";

test("只打包运行时、许可、固定脚本与试用样例，不复制工作区资料",async t=>{
 const root=await mkdtemp(join(tmpdir(),"rh-stage-"));
 t.after(()=>rm(root,{recursive:true,force:true}));
 const path=join(root,"runtime");
 const result=await stageRuntime(path);
 assert.equal(result.node_sha256,await hashFile(process.execPath));
 assert.ok(result.files["samples/C_进度表.csv"]);
 assert.ok(result.files["samples/trial-skills/weekly-v2.zip"]);
 assert.ok(result.files.LICENSE);
 assert.ok(result.files["agent-host.mjs"]);
 for(const name of Object.keys(result.files)){
   if(name==="agent-host.mjs"||name.startsWith("samples/")&&[".md",".csv",".txt"].some(ext=>name.endsWith(ext))){
     assert.ok(!(await readFile(join(path,name))).includes(13),name+" 在不同平台必须保留相同的 LF 字节");
   }
 }
 assert.ok(!Object.keys(result.files).some(f=>f.includes("..")||f.includes(".sqlite")||f.includes(".env")||f.startsWith("/")));
 assert.equal((JSON.parse(await readFile(join(path,"manifest.json"),"utf8"))).node_sha256,result.node_sha256);
 await writeFile(join(path,"keep.txt"),"用户文件");
 await assert.rejects(stageRuntime(path));
 await access(join(path,"keep.txt"));
});

test("重复打包时仅移动上一次的打包目录，未知目录保持原位",async t=>{
 const {publishRuntime}=await import("./build-trial.mjs");
 const root=await mkdtemp(join(tmpdir(),"rh-rebuild-"));
 t.after(()=>rm(root,{recursive:true,force:true}));
 const dest=join(root,"runtime");
 const one=join(await mkdtemp(join(root,"stage-")),"runtime");
 await stageRuntime(one);
 await publishRuntime(one,dest);
 await writeFile(join(dest,"keep.txt"),"用户文件");
 const two=join(await mkdtemp(join(root,"stage-")),"runtime");
 await stageRuntime(two);
 await publishRuntime(two,dest);
 await access(join(dest,"manifest.json"));
 await access(join(two,"..","previous-runtime","keep.txt"));
 const unknown=await mkdtemp(join(root,"unknown-"));
 await writeFile(join(unknown,"keep.txt"),"用户文件");
 await assert.rejects(publishRuntime(dest,unknown));
 await access(join(unknown,"keep.txt"));
 await access(join(dest,"manifest.json"));
});
