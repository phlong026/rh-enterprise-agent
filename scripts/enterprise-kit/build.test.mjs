import {test} from "node:test";
import {strict as assert} from "node:assert";
import {spawnSync} from "node:child_process";
import {fileURLToPath} from "node:url";
import {readFile,mkdtemp,rm,access} from "node:fs/promises";
import {join} from "node:path";

const builder=fileURLToPath(new URL("./build.py",import.meta.url));
const executable=process.platform==="win32"?"python":"python3";
const command=args=>spawnSync(executable,["-I","-B",builder,...args],{encoding:"utf8",timeout:15000});
const base=fileURLToPath(new URL("../../../outputs/.trial-work/enterprise-kit/",import.meta.url));

test("配套包只装固定文件，覆盖已有包或将测试文件带入交付均不允许",async t=>{
  const {mkdir}=await import("node:fs/promises");
  await mkdir(base,{recursive:true});
  const out=await mkdtemp(join(base,"assemble-"));
  t.after(()=>rm(out,{recursive:true,force:true}));
  const first=command(["--output",out]);
  assert.equal(first.status,0,first.stderr);
  const zip=join(out,"Ronghe-Enterprise-Kit.zip");
  const before=await readFile(zip);
  assert.notEqual(command(["--output",out]).status,0);
  assert.ok(before.equals(await readFile(zip)));
  const unpacked=join(out,"isolated");
  assert.equal(command(["--unpack-test",zip,unpacked]).status,0);
  const info=JSON.parse(await readFile(join(unpacked,"kit-files.json"),"utf8"));
  assert.ok(info.files["services/enterprise-server/deploy/trial-v2.sql"]);
  assert.ok(info.files["services/enterprise-server/deploy/trial-v3.sql"]);
  assert.ok(info.files["services/enterprise-server/deploy/trial-v4.sql"]);
  assert.ok(info.files["apps/admin-web/index.html"]&&info.files.LICENSE);
  assert.ok(info.files["Start.cmd"]&&info.files["Start.command"]);
  assert.ok(!Object.keys(info.files).some(name=>/node_modules|\.test\.|(^|\/)test\/|\.env|\.db|\.sqlite|\.pem|\.git/.test(name)));
  await assert.rejects(access(join(unpacked,"apps","admin-web","app.test.js")));
  assert.notEqual(command(["--unpack-test",zip,unpacked]).status,0);
});
