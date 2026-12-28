// AC41B 在非 Windows 节点检查安装顺序。在 Windows 上再实际调用安装脚本验证中文错误。
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const read = name => readFileSync(new URL(name, import.meta.url), "utf8");
const missing = ["runtime/node.exe", "runtime/agent-host.mjs"];
const prefix = "缺少或无法读取安装包组件 ";
const suffix = "。请完整解压并确认文件可读后重试。安装器不会联网下载。";

test("安装及卸载核对文件流的摘要，不依赖宿主的 Get-FileHash 模块", () => {
  const code = read("Trial-Common.ps1");
  const hash = code.slice(code.indexOf("function Get-TrialHash"), code.indexOf("function Assert-PlainTrialPath"));
  assert.ok(!hash.includes("Get-FileHash"));
  for (const marker of ["[IO.File]::OpenRead", "SHA256]::Create()", ".ComputeHash(", ".ToLowerInvariant()",
                        "$stream.Dispose()", "$sha.Dispose()"]) assert.ok(hash.includes(marker), marker);
});

test("Windows PowerShell 对含空格、中括号的文件逐字节校验并释放句柄", {skip:process.platform!=="win32"}, t => {
  const dir = mkdtempSync(join(tmpdir(),"RH-摘要 "));
  t.after(()=>rmSync(dir,{recursive:true,force:true,maxRetries:3}));
  const bytes = Buffer.from([0,255,128,0,13,10,65,0]);
  writeFileSync(join(dir,"工具 [2].bin"), bytes);
  writeFileSync(join(dir,"Trial-Common.ps1"), read("Trial-Common.ps1"));
  const shell = join(process.env.SystemRoot,"System32","WindowsPowerShell","v1.0","powershell.exe");
  const check = [
    "$ErrorActionPreference = 'Stop'",
    ". '.\\Trial-Common.ps1'",
    "$item = [IO.Path]::Combine([IO.Directory]::GetCurrentDirectory(),'工具 [2].bin')",
    "[Console]::Write((Get-TrialHash $item))",
    "[IO.File]::Move($item, ($item + '.checked'))",
  ].join("\n");
  const result = spawnSync(shell, ["-NoLogo","-NoProfile","-NonInteractive","-Command",check],
                           {cwd:dir,timeout:30000,windowsHide:true});
  assert.ifError(result.error);
  assert.equal(result.status,0);
  assert.equal(result.stdout.toString(),createHash("sha256").update(bytes).digest("hex"));
  assert.deepEqual(readFileSync(join(dir,"工具 [2].bin.checked")),bytes);
});

test("AC41B 先检查清单内实体文件，再校验摘要，拒绝时不得创建目录或快捷方式", () => {
  const text=read("Install-Trial.ps1");
  const loop=text.indexOf("foreach ($item in $manifest.files)");
  const exists=text.indexOf("[IO.File]::Exists($sourceFile)",loop);
  const digest=text.indexOf("Get-TrialHash $sourceFile",loop);
  const mismatch=text.indexOf("文件不完整",loop);
  assert.ok(loop>=0&&exists>loop&&digest>exists&&mismatch>digest,"缺件检查必须早于计算源文件摘要");
  const preflight=text.slice(loop,mismatch);
  for(const expected of ["Get-TrialFile $PSScriptRoot $item.name",prefix,"$item.name",suffix,"catch","$item.sha256"]){
    assert.ok(preflight.includes(expected),expected);
  }
  for(const later of ["Assert-TrialWebView","[IO.Directory]::CreateDirectory($target)","New-TrialShortcut"]){
    assert.ok(text.indexOf(later)>mismatch,later);
  }
});

test("安装版验收移走两项必需组件，逐项核对中文提示和启动入口，并恢复原件",()=>{
  const text=read("Test-Trial.ps1");
  const probe=text.indexOf("[IO.File]::Move($componentPath,$held)");
  const restore=text.indexOf("[IO.File]::Move($held,$componentPath)");
  assert.ok(probe>0&&restore>probe&&restore<text.indexOf("Invoke-TrialCommand $install $options $true"));
  const before=text.slice(0,probe);
  for(const name of missing)assert.ok(before.includes("'"+name+"'"),name);
  const check=text.slice(probe,restore);
  for(const value of ["Install-Trial.ps1","$_.Exception.Message",prefix,suffix,"-cne",
    "Invoke-TrialCommand $install","'-NoShortcut'","$false","[IO.Directory]::Exists($missingTarget)","finally"]){
    assert.ok(check.includes(value),value);
  }
  assert.ok(text.indexOf("Get-TrialHash $componentPath",restore)>restore);
  assert.ok(text.includes("QA-CORRUPT"),"保留 LICENSE 被改动的独立负例");
});

for(const absent of missing){
  test("清单仍在但没有 "+absent+"，中文提示只含相对名且目标不存在",{skip:process.platform!=="win32"},t=>{
    const dir=mkdtempSync(join(tmpdir(),"RH-缺件 "));
    t.after(()=>rmSync(dir,{recursive:true,force:true,maxRetries:3}));
    const scripts=["Trial-Common.ps1","Uninstall-Trial.ps1"];
    const names=["enterprise-agent.exe",...missing,"runtime/LICENSE","runtime/manifest.json",
      ...scripts,"runtime/samples/合成.csv"];
    const files=names.map(name=>{
      const bytes=Buffer.from(scripts.includes(name)?read(name):"合成占位");
      const path=join(dir,name);
      mkdirSync(dirname(path),{recursive:true});
      if(name!==absent)writeFileSync(path,bytes);
      return {name,sha256:createHash("sha256").update(bytes).digest("hex")};
    });
    writeFileSync(join(dir,"trial-files.json"),JSON.stringify({
      product:"com.ronghe.enterprise-agent.windows-trial",format:1,arch:"x64",files,
    }));
    writeFileSync(join(dir,"Install-Trial.ps1"),read("Install-Trial.ps1"));
    // 只向临时目录写入原始异常消息，避开 Windows 控制台默认编码造成的失真。
    const check=[
      "$ErrorActionPreference = 'Stop'",
      "$base = [IO.Directory]::GetCurrentDirectory()",
      "try { & '.\\Install-Trial.ps1' -Silent -NoShortcut -InstallDir (Join-Path $base 'missing-target') }",
      "catch { [IO.File]::WriteAllText((Join-Path $base 'reason.txt'),$_.Exception.Message); exit 23 }",
      "exit 0",
    ].join("\n");
    const shell=join(process.env.SystemRoot,"System32","WindowsPowerShell","v1.0","powershell.exe");
    const result=spawnSync(shell,["-NoLogo","-NoProfile","-NonInteractive","-Command",check],
      {cwd:dir,timeout:30000,windowsHide:true});
    assert.ifError(result.error);
    assert.equal(result.status,23);
    assert.equal(readFileSync(join(dir,"reason.txt"),"utf8"),prefix+absent+suffix);
    assert.equal(existsSync(join(dir,"missing-target")),false);
    assert.equal(existsSync(join(dir,absent)),false);
  });
}
