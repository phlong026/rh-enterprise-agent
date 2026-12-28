// 在没有 Windows 的开发机上预查打包入口。产品安装及文件复验由 Test-Trial.ps1 实跑。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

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
