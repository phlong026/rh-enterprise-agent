// 本机一次性实例，使用合成身份和签名岗位策略，不接入模型。
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createEnterpriseServer } from "../services/enterprise-server/src/app.mjs";

const dir = await mkdtemp(join(tmpdir(), "rh-managed-library-"));
const adminToken = randomBytes(32).toString("hex");
const ctx = createEnterpriseServer({
  mode: "trial", tenantId: "trial", adminToken, database: join(dir, "trial.db"),
  signingPassphrase: randomBytes(32).toString("hex"),
});
try {
  await ctx.ready;
  let issued = 0, changes = 0, gateway = 0, packages = 0;
  ctx.server.prependListener("request", (request, response) => {
    const path = request.url.split("?")[0];
    if (path === "/v1/gateway/infer") gateway++;
    response.once("finish", () => {
      if (response.statusCode !== 200) return;
      if (path === "/v1/auth/issue") issued++;
      if (path === "/v1/admin/role") changes++;
      if (path === "/v1/skills/package") packages++;
    });
  });
  ctx.server.listen(0, "127.0.0.1");
  await once(ctx.server, "listening");
  const child = spawn("cargo", [
    "test", "--locked", "--offline", "--manifest-path", "apps/desktop/src-tauri/Cargo.toml", "--lib",
    "trial::jobs::tests::managed_library::managed_library_and_preference_roundtrip", "--", "--exact", "--ignored", "--nocapture",
  ], {
    cwd: new URL("../", import.meta.url), stdio: "inherit", timeout: 180_000,
    env: { ...process.env, RH_TEST_PORT: String(ctx.server.address().port), RH_TEST_ADMIN: adminToken },
  });
  const [code] = await once(child, "exit");
  if (code !== 0 || issued !== 7 || changes !== 4 || packages < 1 || gateway !== 0 || ctx.getUpstreamCalls() !== 0) {
    throw Error("受管资料与偏好验收未通过，请核对配对、权限变更、技能取包和模型调用。");
  }
  console.log("LIBRARY_SERVICE paired=%d grants=%d packages=%d model_requests=0 upstream_calls=0", issued, changes, packages);
} finally {
  if (ctx.server.listening) await new Promise(resolve => ctx.server.close(resolve));
  await ctx.close();
  await rm(dir, { recursive: true, force: true });
}
