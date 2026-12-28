// 在没有 Windows 的开发机上预查打包入口。产品安装及文件复验由 Test-Trial.ps1 实跑。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, writeFileSync, readdirSync, rmSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const load = file => readFileSync(new URL(file, import.meta.url), "utf8");
test("WinPS 5.1 source is BOM encoded, bootstraps are ASCII and never change execution policy",()=>{
  for(const file of ["Install.cmd","Uninstall.cmd","Install-Trial.ps1","Uninstall-Trial.ps1","Trial-Common.ps1","Test-Trial.ps1","Build-Trial.ps1"]){
    const source=load(file);
    if(file.endsWith(".cmd")) {
      assert.match(source,/^[\x09\x0a\x0d\x20-\x7e]+$/);
      assert.match(source,/-File "%~dp0(?:Uninstall|Install)-Trial.ps1"/);
    } else assert.equal(source.charCodeAt(0),0xfeff);
    assert.doesNotMatch(source,/Set-ExecutionPolicy|ExecutionPolicy\s+Bypass|EncodedCommand|Invoke-Expression|Invoke-WebRequest|DownloadString|Unblock-File/i);
  }
});
test("installer, manifest and uninstaller are scoped to known files, including changed-file retention",()=>{
  const code=load("Trial-Common.ps1")+load("Install-Trial.ps1")+load("Uninstall-Trial.ps1");
  assert.match(code,/ReparsePoint/);
  assert.match(code,/SHA256/);
  assert.match(code,/LocalApplicationData/);
  assert.match(code,/CreateShortcut/);
  assert.match(code,/GetFileSystemEntries/);
  assert.doesNotMatch(code,/Remove-Item\s+[^\r\n]*-Recurse|::Delete\([^,\r\n]+,\s*\$true/i);
});
test("the Windows test checks the actual executable and all three hash receipts",()=>{
  const code=load("Test-Trial.ps1");
  assert.match(code,/--trial-smoke/);
  assert.match(code,/negative_cases/);
  assert.match(code,/Ronghe-Trial-Check-/);
  assert.match(code,/report\.json/);
  for(const name of ["xlsx","pptx","docx","Install.cmd","Uninstall.cmd"])assert.ok(code.includes(name));
});

test("install launcher returns the child error outside grouped cmd blocks",()=>{
  const code=load("Install.cmd").replaceAll("\r\n","\n");
  assert.ok(code.includes('set "InstallResult=%ERRORLEVEL%"'));
  assert.ok(code.trimEnd().endsWith("exit /b %InstallResult%"));
  assert.ok(!code.includes("\n(\n"));
  assert.ok(load("Test-Trial.ps1").includes("if (($child.ExitCode -eq 0) -ne $ExpectOk)"));
});

test("Windows 安装到非空目录须返回失败且保留唯一测试文件",{skip:process.platform!=="win32"},t=>{
  const blocked=mkdtempSync(join(tmpdir(),"RH-existing-"));
  t.after(()=>rmSync(blocked,{recursive:true,force:true}));
  writeFileSync(join(blocked,"keep.txt"),"keep");
  const script=fileURLToPath(new URL("./Install.cmd",import.meta.url));
  const result=spawnSync(join(process.env.SystemRoot,"System32","cmd.exe"),
    ["/d","/s","/c",`""${script}" -Silent -InstallDir "${blocked}" -NoShortcut"`],
    {windowsVerbatimArguments:true,timeout:30000,windowsHide:true});
  assert.ifError(result.error);
  assert.equal(result.status,1);
  assert.deepEqual(readdirSync(blocked),["keep.txt"]);
  assert.equal(readFileSync(join(blocked,"keep.txt"),"utf8"),"keep");
});

test("Windows 缺少 WebView2 时在安装前说明原因，不下载组件",()=>{
 const script=load("Install-Trial.ps1");
 assert.ok(script.includes("Assert-TrialWebView"));
 assert.ok(script.indexOf("Assert-TrialWebView")<script.indexOf("[IO.Directory]::CreateDirectory"));
 const common=load("Trial-Common.ps1");
 for(const part of ["F3017226-FE2A-4295-8BDF-00C3A9A7E4C5","HKEY_CURRENT_USER","HKEY_LOCAL_MACHINE","WOW6432Node","0.0.0.0","'pv'"])assert.ok(common.includes(part));
});

test("Windows 菜单用未包装的绝对路径写入 COM，回读中文和空格目录",()=>{
  const installer=load("Install-Trial.ps1");
  assert.ok(installer.includes("$link.TargetPath = [IO.Path]::Combine("));
  assert.ok(installer.includes("$link.WorkingDirectory = [string]$target"));
  assert.ok(!installer.includes("$link.TargetPath = Join-Path"));
  const check=load("Test-Trial.ps1");
  assert.ok(check.includes("荣赫 试用")&&check.includes("$menuItem.TargetPath -ne $app"));
});

test("在 Windows 已安装程序中驱动三类技能与预览界面并核对回执",()=>{
  const code=load("Test-Trial.ps1");
  for(const part of ["--trial-ui-smoke","ui-report.json","packaged_webview","workflow_steps","$ui.model_calls","Ronghe-UI-Check-"]){
    assert.ok(code.includes(part),part);
  }
  const ci=load("../../.github/workflows/ci.yml");
  assert.ok(ci.includes("dist/ui-report.json"));
});
