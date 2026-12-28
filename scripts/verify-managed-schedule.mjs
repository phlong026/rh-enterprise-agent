// 仅启动本机合成企业与一个 Rust 测试进程，不访问任何已安装工作区。
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { spawn } from "node:child_process";
import { createEnterpriseServer } from "../services/enterprise-server/src/app.mjs";

const dir = await mkdtemp(join(tmpdir(), "rh-schedules-"));
const adminToken = randomBytes(32).toString("hex");
const ctx = createEnterpriseServer({
  mode: "trial", tenantId: "trial", adminToken, database: join(dir, "trial.db"),
  signingPassphrase: randomBytes(32).toString("hex"),
  upstreamFn: async () => { throw Error("统计不应调用模型"); },
});
try {
  await ctx.ready;
  let issued = 0, models = 0, offline = false, afterOffline = 0;
  ctx.server.prependListener("request", (request, response) => {
    const path = request.url.split("?")[0];
    if (offline) afterOffline++;
    if (path === "/v1/gateway/infer") models++;
    response.once("finish", () => {
      if (response.statusCode !== 200) return;
      if (path === "/v1/auth/issue") issued++;
      if (path === "/v1/auth/offline") offline = true;
    });
  });
  ctx.server.listen(0, "127.0.0.1");
  await once(ctx.server, "listening");
  const child = spawn("cargo", [
    "test", "--locked", "--offline", "--manifest-path", "apps/desktop/src-tauri/Cargo.toml",
    "--lib", "managed_schedule_two_accounts_and_revocation", "--", "--ignored", "--nocapture",
  ], {
    cwd: new URL("../", import.meta.url), stdio: "inherit", timeout: 240_000,
    env: { ...process.env, RH_TEST_PORT: String(ctx.server.address().port), RH_TEST_ADMIN: adminToken },
  });
  const [status] = await once(child, "exit");
  if (status !== 0 || issued !== 5 || !offline || afterOffline || models || ctx.getUpstreamCalls()) {
    throw Error("受管计划实测未通过，请核对配对、撤权、离线隔离与零模型调用");
  }
  console.log("SCHEDULE_ISOLATION issued=5 offline_http=0 model_requests=0 upstream_calls=0");
} finally {
  if (ctx.server.listening) await new Promise(resolve => ctx.server.close(resolve));
  await ctx.close();
  await rm(dir, { recursive: true, force: true });
}
