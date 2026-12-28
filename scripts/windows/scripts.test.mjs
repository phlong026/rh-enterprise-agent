// 在没有 Windows 的开发机上预查打包入口。产品安装及文件复验由 Test-Trial.ps1 实跑。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, writeFileSync, readdirSync, rmSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const load = file => readFileSync(new URL(file, import.meta.url), "utf8");
test("安装包校验行可直接在 Mac 和 Windows 复核",()=>{
  const script=load("Build-Trial.ps1");
  assert.ok(script.includes("GetFileName($output) + [char]10"));
  assert.ok(!script.includes("[Environment]::NewLine"));
});
test("WinPS 5.1 source is BOM encoded, bootstraps are ASCII and never change execution policy",()=>{
  for(const file of ["Install.cmd","Install-Trial.ps1","Uninstall-Trial.ps1","Trial-Common.ps1","Test-Trial.ps1","Test-Shortcut.ps1","Build-Trial.ps1"]){
    const source=load(file);
    if(file.endsWith(".cmd")) {
      assert.match(source,/^[\x09\x0a\x0d\x20-\x7e]+$/);
      assert.match(source,/-File "%~dp0Install-Trial.ps1"/);
    } else assert.equal(source.charCodeAt(0),0xfeff);
    assert.doesNotMatch(source,/Set-ExecutionPolicy|ExecutionPolicy\s+Bypass|EncodedCommand|Invoke-Expression|Invoke-WebRequest|DownloadString|Unblock-File/i);
  }
});
test("installer, manifest and uninstaller are scoped to known files, including changed-file retention",()=>{
  const code=load("Trial-Common.ps1")+load("Install-Trial.ps1")+load("Uninstall-Trial.ps1");
  assert.match(code,/ReparsePoint/);
  assert.match(code,/SHA256/);
  assert.match(code,/LocalApplicationData/);
  assert.match(code,/New-TrialShortcut/);
  assert.match(code,/GetFileSystemEntries/);
  assert.doesNotMatch(code,/Remove-Item\s+[^\r\n]*-Recurse|::Delete\([^,\r\n]+,\s*\$true/i);
});
test("the Windows test checks the actual executable and all three hash receipts",()=>{
  const code=load("Test-Trial.ps1");
  assert.match(code,/--trial-smoke/);
  assert.match(code,/negative_cases/);
  assert.match(code,/Ronghe-Trial-Check-/);
  assert.match(code,/report\.json/);
  for(const name of ["xlsx","pptx","docx","Install.cmd","Invoke-TrialUninstall"])assert.ok(code.includes(name));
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

test("菜单快捷方式经 Windows 宽字符接口往返安装、回读和卸载的中文目录",()=>{
  const scripts=["Install-Trial.ps1","Uninstall-Trial.ps1","Test-Trial.ps1"].map(load);
  const common=load("Trial-Common.ps1");
  for(const name of ["IShellLinkW","UnmanagedType.LPWStr","IPersistFile","GetWorkingDirectory","SetPath","GetPath"]){
    assert.ok(common.includes(name),name);
  }
  for(const script of scripts){
    assert.ok(!script.includes("WScript.Shell"));
    assert.ok(script.includes("Assert-TrialShortcut"));
  }
  assert.ok(scripts[2].includes("荣赫 试用"));
  assert.ok(load("../../.github/workflows/ci.yml").includes("Test-Shortcut.ps1"));
});

test("在 Windows 已安装程序中驱动三类技能与预览界面并核对回执",()=>{
  const code=load("Test-Trial.ps1");
  for(const part of ["--trial-ui-smoke","ui-report.json","packaged_webview","workflow_steps","$ui.model_calls","Ronghe-UI-Check-"]){
    assert.ok(code.includes(part),part);
  }
  const ci=load("../../.github/workflows/ci.yml");
  assert.ok(ci.includes("dist/ui-report.json"));
});

test("安装版在独立测试端点核对六次协议请求，随包 Node 驱动且证据单列",()=>{
  const script=load("Test-Trial.ps1");
  assert.ok(script.includes("probe-local-model\\installed.mjs"));
  assert.ok(script.includes("--fixture"));
  assert.ok(script.includes("ui-loopback-fixture.json"));
  assert.ok(load("../../.github/workflows/ci.yml").includes("dist/ui-loopback-fixture.json"));
});

test("卸载前让真实安装副本与配套 ZIP 联验，将配对和撤权证据单列",()=>{
 const code=load("Test-Trial.ps1");
 const marker=code.indexOf("enterprise-kit\\verify-installed.mjs");
 assert.ok(marker>0&&marker<code.indexOf("Invoke-TrialUninstall $dest"));
 for(const name of ["Ronghe-Enterprise-Kit.zip","installed-enterprise.json","$enterpriseQA $kit $app $enterpriseReport"])assert.ok(code.includes(name),name);
 assert.ok(load("../../.github/workflows/ci.yml").includes("dist/installed-enterprise.json"));
});

test("卸载前在安装副本中跨进程复验技能升级和回退，并保留独立记录",()=>{
  const code=load("Test-Trial.ps1"), ci=load("../../.github/workflows/ci.yml");
  const marker=code.indexOf("check-installed\\skill_lifecycle.py");
  assert.ok(marker>0&&marker<code.indexOf("Invoke-TrialUninstall $dest"));
  for(const part of ["skill-lifecycle.json","$skillQA $app $skillReport","Exists($skillReport)"])assert.ok(code.includes(part),part);
  assert.ok(ci.includes("dist/skill-lifecycle.json"));
  assert.ok(ci.includes("scripts/check-installed -p 'test_*.py'"));
});

test("卸载从安装目录外直接启动 PowerShell，避免删除仍在解释的批处理文件",()=>{
  const common=load("Trial-Common.ps1"), install=load("Install-Trial.ps1"), uninstall=load("Uninstall-Trial.ps1");
  assert.ok(!common.includes("Uninstall.cmd"));
  for(const part of ["New-TrialUninstallLink","Assert-TrialUninstallLink","link.SetArguments(","link.GetArguments(","Uninstall-Trial.ps1","卸载荣赫企业 Agent.lnk"])assert.ok(common.includes(part),part);
  assert.ok(install.includes("uninstallLinkHash"));
  assert.ok(uninstall.includes("Get-TrialHash $uninstallLink"));
  assert.ok(uninstall.includes("$receipt.uninstallLinkHash"));
  const script=load("Test-Trial.ps1");
  assert.ok(script.includes("Invoke-TrialUninstall"));
  assert.ok(script.includes("Assert-TrialUninstallLink"));
  assert.ok(script.includes("$settings.Arguments"));
  assert.ok(script.includes("改动后的卸载入口"));
});

test("实装双任务中断须独占测试端口，完成后保留独立报告",()=>{
  const script=load("Test-Trial.ps1");
  const loopback=script.indexOf("probe-local-model\\installed.mjs");
  const overlap=script.indexOf("probe-local-model\\overlap.mjs");
  const offline=script.indexOf("check-installed\\check_installed.py");
  assert.ok(loopback>=0&&overlap>loopback&&offline>overlap);
  const part=script.slice(overlap,offline);
  for(const mark of ["ui-overlap-fixture.json","runtime\\node.exe","--fixture $app","$LASTEXITCODE -ne 0","[IO.File]::Exists"]){
    assert.ok(part.includes(mark),mark);
  }
  const ci=load("../../.github/workflows/ci.yml");
  assert.ok(ci.includes("scripts/probe-local-model/overlap.test.mjs"));
  assert.ok(ci.includes("dist/ui-overlap-fixture.json"));
});

test("安装验收在应用仍完整时复核运行中工具中断并上传独立报告",()=>{
  const script=load("Test-Trial.ps1");
  const start=script.indexOf("check-installed\\interruption.py");
  const end=script.indexOf("check-installed\\check_installed.py");
  assert.ok(start>script.indexOf("ui-overlap-fixture.json")&&end>start);
  for(const mark of ["interruption.json","python -B","$app $interruptProof","$LASTEXITCODE -ne 0","[IO.File]::Exists($interruptProof)"]){
    assert.ok(script.slice(start,end).includes(mark),mark);
  }
  assert.ok(load("../../.github/workflows/ci.yml").includes("dist/interruption.json"));
});

test("安装自检在读取成果前核对重复单号、五种异常表格及零发布意图",()=>{
  const script=load("Test-Trial.ps1");
  const block=script.slice(script.indexOf("$report.negative_cases"),script.indexOf("$artifacts = Join-Path"));
  for(const field of ["negative_evidence","publish_intents","can_finalize","net_difference_cents","needs_review","flow_rows","ledger_rows","group_status","3,5","E1:金额:1","E2:币种:3","E3:单据号:2","E4:金额:2","E5:日期:2"]){
    assert.ok(block.includes(field),field);
  }
});
