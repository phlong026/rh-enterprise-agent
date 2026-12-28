import {test} from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, rmSync, symlinkSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {dirname, join} from "node:path";
import {fileURLToPath} from "node:url";
import * as trial from "./build-trial.mjs";

const scripts=dirname(fileURLToPath(import.meta.url));
const posix={skip:process.platform==="win32"};
const expected=[
  "A_流水.csv","A_台账.csv","B_流水.csv","B_台账.csv","C_进度表.csv","现场照片-1.png","现场照片-2.png",
  "C_说明.md","D_会议记录.txt","E1_缺金额列.csv","E2_混合币种.csv","E3_空单据号.csv","E4_错误金额精度.csv","E5_无效日期.csv",
  "trial-skills/minutes/SKILL.md","trial-skills/recon/SKILL.md","trial-skills/weekly-v1/SKILL.md",
  "trial-skills/weekly-v2.zip","trial-skills/needs-adaptation.zip",
];

// 全部输入和输出都在本次测试目录中。占位字体和公钥仅检查文件整理行为。
function fixture(t){
  const root=realpathSync(mkdtempSync(join(tmpdir(),"rh-materials-")));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  const repo=join(root,"项目 仓库");
  const out=join(root,"素材 副本");
  function put(name,value="synthetic"){
    const file=join(root,name);
    mkdirSync(dirname(file),{recursive:true});
    writeFileSync(file,value);
    return file;
  }
  mkdirSync(join(repo,"scripts"),{recursive:true});
  for(const name of ["prepare-offline-bundle.sh","build-trial.mjs","offline-materials.mjs"]){
    if(existsSync(join(scripts,name)))copyFileSync(join(scripts,name),join(repo,"scripts",name));
  }
  for(const name of expected)put("项目 仓库/samples/"+name,name);
  put("项目 仓库/samples/未授权样例.csv");
  put("项目 仓库/samples/trial-skills/weekly-v1/额外文件");
  put("项目 仓库/packages/agent-host/agent-host.mjs");
  const fonts=join(root,"字体");
  mkdirSync(fonts);
  const env={PATH:dirname(process.execPath)+":/usr/bin:/bin",BUNDLED_NODE_PATH:put("工具/node"),
    BUNDLED_FONTS_DIR:fonts,TRUSTED_PUBKEY_FILE:put("公钥.hex","1b".repeat(32)+"\n")};
  const run=(target=out)=>spawnSync("bash",[join(repo,"scripts/prepare-offline-bundle.sh"),target],
    {cwd:root,env,timeout:10000,encoding:"utf8"});
  return {root,repo,out,env,run,put};
}

test("AC41 只整理随包 19 份样例并逐项核对含空格的路径",posix,t=>{
  const {put,out,run}=fixture(t);
  put("字体/授权 字体/中文 样本.ttf");
  put("字体/授权 字体/LICENSE.txt","测试授权说明");
  mkdirSync(out);
  const result=run();
  assert.equal(result.status,0,result.stderr);
  assert.deepEqual(trial.samples,expected);
  const paths=readFileSync(join(out,"SHA256SUMS"),"utf8").trimEnd().split("\n");
  const files=[...expected.map(s=>"samples/"+s),"agent-host/agent-host.mjs","runtime/node",
    "fonts/授权 字体/中文 样本.ttf","fonts/授权 字体/LICENSE.txt","trust/trusted_enterprise_pubkey.hex"];
  assert.deepEqual(paths.map(s=>s.slice(66)).sort(),files.map(s=>"./"+s).sort());
  assert.equal(existsSync(join(out,"samples/未授权样例.csv")),false);
  assert.equal(existsSync(join(out,"samples/trial-skills/weekly-v1/额外文件")),false);
  const verify=process.platform==="darwin"?["shasum","-a","256"]:["sha256sum"];
  const check=spawnSync(verify[0],[...verify.slice(1),"-c","SHA256SUMS"],{cwd:out,encoding:"utf8",timeout:10000});
  assert.equal(check.status,0,check.stderr);
});

test("AC41 已有文件的输出目录原样保留",posix,t=>{
  const {put,run,out}=fixture(t);
  put("字体/测试.otf");
  put("素材 副本/保留","untouched");
  const result=run();
  assert.notEqual(result.status,0);
  assert.deepEqual(readdirSync(out),["保留"]);
  assert.equal(readFileSync(join(out,"保留"),"utf8"),"untouched");
});

test("AC41 误选原件目录内部时不写入样例或字体目录",posix,t=>{
  const {repo,put,run,env}=fixture(t);
  put("字体/授权字体.otf");
  for(const parent of [join(repo,"samples"),env.BUNDLED_FONTS_DIR]){
    const out=join(parent,"整理结果");
    assert.notEqual(run(out).status,0);
    assert.equal(existsSync(out),false);
  }
});

test("AC41 缺件提示仅列未设置的变量，不打印文件内容",posix,t=>{
  const {env,run,out}=fixture(t);
  delete env.BUNDLED_NODE_PATH;
  delete env.BUNDLED_FONTS_DIR;
  const result=run();
  assert.notEqual(result.status,0);
  assert.ok(result.stderr.includes("BUNDLED_NODE_PATH")&&result.stderr.includes("BUNDLED_FONTS_DIR"));
  assert.ok(!result.stderr.includes("1b".repeat(32)));
  assert.equal(existsSync(out),false);
});

for(const problem of ["空字体目录","空字体文件","仅有许可","其他资料","空公钥","错误公钥","空运行时","缺少样例","字体链接","样例目录链接","公钥链接","输出目录链接"]){
  test("AC41 离线素材前置拒绝"+problem,posix,t=>{
    const {root,repo,out,put,env,run}=fixture(t);
    if(!["空字体目录","仅有许可"].includes(problem))put("字体/测试.otf",problem==="空字体文件"?"":"synthetic");
    if(problem==="仅有许可")put("字体/LICENSE.txt");
    if(problem==="其他资料")put("字体/无关.csv");
    if(problem==="空公钥")writeFileSync(env.TRUSTED_PUBKEY_FILE,"");
    if(problem==="错误公钥")writeFileSync(env.TRUSTED_PUBKEY_FILE,"不是公钥");
    if(problem==="空运行时")writeFileSync(env.BUNDLED_NODE_PATH,"");
    if(problem==="缺少样例")rmSync(join(repo,"samples/A_流水.csv"));
    if(problem==="字体链接")symlinkSync(put("其他/测试.ttf"),join(env.BUNDLED_FONTS_DIR,"链接.ttf"));
    if(problem==="样例目录链接"){
      const folder=join(repo,"samples/trial-skills/weekly-v1");
      rmSync(folder,{recursive:true});
      put("其他/SKILL.md");
      symlinkSync(join(root,"其他"),folder,"dir");
    }
    if(problem==="公钥链接"){
      symlinkSync(env.TRUSTED_PUBKEY_FILE,join(root,"链接.hex"));
      env.TRUSTED_PUBKEY_FILE=join(root,"链接.hex");
    }
    if(problem==="输出目录链接"){
      mkdirSync(join(root,"其他"));
      symlinkSync(join(root,"其他"),out,"dir");
    }
    const result=run();
    assert.notEqual(result.status,0,problem);
    assert.ok(result.stderr.includes("[FAIL]"));
    if(problem==="输出目录链接")assert.deepEqual(readdirSync(out),[]);
    else assert.equal(existsSync(out),false);
  });
}
