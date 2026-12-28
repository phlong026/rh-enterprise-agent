// 每次都由独立测试实例签发。真实登记和跨进程重开另由安装包验收覆盖。
import { spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const work=await mkdtemp(join(tmpdir(),"rh-isolated-"));
try {
  const media=join(work,"isolated");
  const cwd=new URL("../",import.meta.url);
  const issue=spawnSync(process.execPath,["scripts/enterprise-kit/isolated-fixture.mjs",
    "--challenge",randomBytes(32).toString("hex"),"--output",media],{cwd,stdio:"inherit",timeout:30_000});
  if (issue.status!==0) throw Error("隔离验收签发失败");
  const check=spawnSync("cargo",["test","--locked","--offline","--manifest-path","apps/desktop/src-tauri/Cargo.toml",
    "--lib","trial::session::lease::kit::tests::isolated_issuer_roundtrip","--","--ignored","--nocapture","--exact"],{
    cwd,encoding:"utf8",stdio:["ignore","pipe","inherit"],timeout:180_000,
    env:{...process.env,RH_TEST_ISOLATED:media}
  });
  process.stdout.write(check.stdout??"");
  if (check.status!==0 || !check.stdout?.includes("ISOLATED verified=2 activated=1 restart=true revoked=true replay_rejected=true")) {
    throw Error("断网单机验收未通过");
  }
} finally {
  await rm(work,{recursive:true,force:true});
}
