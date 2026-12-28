// 沿用桌面试用版的样例清单和摘要方法。只复制操作者指定的目标运行时，不运行该文件。
import {constants} from "node:fs";
import {copyFile,lstat,mkdir,readFile,readdir,writeFile} from "node:fs/promises";
import {basename,dirname,extname,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {hashFile,samples} from "./build-trial.mjs";

const repo=fileURLToPath(new URL("../",import.meta.url));
class Invalid extends Error {}

async function inspect(path,label,sourceDirs=[]){
  // 阻止中间目录链接绕过输入或输出位置。macOS 的 /tmp、/var、/etc 本身是系统别名。
  let info;
  for(let current=path;current!==dirname(current);current=dirname(current)){
    if(process.platform==="darwin"&&["/var","/tmp","/etc"].includes(current))break;
    let item;
    try{item=await lstat(current);}
    catch(error){if(error.code!=="ENOENT")throw error;continue;}
    if(item.isSymbolicLink())throw new Invalid(label+" 不允许包含符号链接。");
    if(sourceDirs.some(dir=>dir.dev===item.dev&&dir.ino===item.ino)){
      throw new Invalid("输出位置须在字体及样例原件目录之外。");
    }
    if(current===path)info=item;
  }
  return info;
}

function component(name){
  if(!name||name.includes("\n")||name.includes("\r")||name.includes("\\")){
    throw new Invalid("素材名称含有不支持的换行或反斜杠。");
  }
}

async function collectFonts(directory,entries,prefix="fonts"){
  let count=0;
  for(const file of await readdir(directory,{withFileTypes:true})){
    component(file.name);
    const path=join(directory,file.name);
    const name=prefix+"/"+file.name;
    if(file.isDirectory()){
      count+=await collectFonts(path,entries,name);
      continue;
    }
    const ext=extname(file.name);
    const font=[".otf",".otc",".ttf",".ttc",".woff",".woff2"].includes(ext.toLowerCase());
    const license=["",".txt",".md"].includes(ext.toLowerCase())&&
      ["license","notice","ofl","copyright"].includes(basename(file.name,ext).toLowerCase());
    if(!file.isFile()||(!font&&!license)){
      throw new Invalid("字体目录只允许普通字体和对应许可文件，请单独整理获准素材。");
    }
    if(font)count++;
    entries.push([name,path]);
  }
  return count;
}

async function prepare(){
  if(process.argv.length>3||process.argv[2]==="")throw new Invalid("请指定一个新目录或空目录。");
  const required=["BUNDLED_NODE_PATH","BUNDLED_FONTS_DIR","TRUSTED_PUBKEY_FILE"];
  const missing=required.filter(name=>!process.env[name]);
  if(missing.length)throw new Invalid("请先提供获准的素材，缺少 "+missing.join("、")+"。");
  const [runtime,fonts,key]=required.map(name=>resolve(process.env[name]));
  const output=resolve(process.argv[2]??join(repo,"dist-offline"));
  const fontDir=await inspect(fonts,"BUNDLED_FONTS_DIR");
  const sampleDir=await inspect(join(repo,"samples"),"samples");
  if(!fontDir?.isDirectory())throw new Invalid("缺少获准的字体目录。");
  if(!sampleDir?.isDirectory())throw new Invalid("缺少随包样例目录。");
  const existing=await inspect(output,"输出位置",[fontDir,sampleDir]);
  if(existing&&(!existing.isDirectory()||(await readdir(output)).length!==0)){
    throw new Invalid("请使用新目录或空目录，原有内容未改动。");
  }
  component(basename(runtime));
  const entries=[
    ["runtime/"+basename(runtime),runtime],
    ["agent-host/agent-host.mjs",join(repo,"packages/agent-host/agent-host.mjs")],
    ["trust/trusted_enterprise_pubkey.hex",key],
    ...samples.map(name=>["samples/"+name,join(repo,"samples",name)]),
  ];
  if(!(await collectFonts(fonts,entries)))throw new Invalid("字体目录没有可供核对的字体。");
  for(const [name,path] of entries){
    const info=await inspect(path,name);
    if(!info?.isFile()||!info.size||info.nlink!==1)throw new Invalid(name+" 缺失、为空或不是独立普通文件。");
    if(path===key&&info.size>66)throw new Invalid("企业公钥文件格式不符。");
  }
  const value=(await readFile(key,"utf8")).trim();
  if(value.length!==64||![...value].every(ch=>"0123456789abcdef".includes(ch))){
    throw new Invalid("请使用已独立核实的 64 位小写十六进制公钥。");
  }
  // 所有前置条件通过才开始写入，摘要清单最后独占创建。
  await mkdir(output,{recursive:true});
  const checks=[];
  for(const [name,path] of entries){
    const target=join(output,name);
    await mkdir(dirname(target),{recursive:true});
    await copyFile(path,target,constants.COPYFILE_EXCL);
    const digest=await hashFile(target);
    if(await hashFile(path)!==digest)throw new Invalid("复制期间素材已变化，请重新核实。");
    checks.push([name,digest]);
  }
  const rows=checks.sort(([a],[b])=>a<b?-1:a>b?1:0).map(([name,digest])=>digest+"  ./"+name);
  await writeFile(join(output,"SHA256SUMS"),rows.join("\n")+"\n",{flag:"wx"});
  console.log("[OK] 已整理 "+samples.length+" 份试用样例及指定素材，请复核 SHA256SUMS。安装和设备验收须另行完成。");
}

try{await prepare();}
catch(error){
  console.error("[FAIL] "+(error instanceof Invalid?error.message:"整理未完成，请核对材料和目录权限，勿分发不完整的副本。"));
  process.exitCode=1;
}
