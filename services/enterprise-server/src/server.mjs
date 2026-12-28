#!/usr/bin/env node
import { once } from "node:events";
import { SigningError } from "./signing.mjs";
import { StorageError } from "./database.mjs";
import { PostgresChannelError } from "./postgres.mjs";
import { createEnterpriseServer } from "./app.mjs";

const env = process.env;
let ctx;
try {
  const port = Number(env.PORT ?? "8787");
  if (!Number.isInteger(port) || port < 0 || port > 65535 ||
      (env.HOST && env.HOST !== "127.0.0.1")) throw new Error("请使用回环监听地址");
  const mode = env.RH_MODE ?? "trial";
  ctx = createEnterpriseServer({
    mode, adminToken:env.ADMIN_TOKEN, tenantId:env.RH_TENANT_ID,
    database:env.RH_DATABASE,
    postgres:env.RH_PG_SERVICE ? {service:env.RH_PG_SERVICE} : undefined,
    modelEndpoint:env.RH_MODEL_ENDPOINT, modelName:env.RH_MODEL_NAME,
    timeoutMs:Number(env.RH_MODEL_TIMEOUT_MS ?? "60000"),
    signingPem:env.RH_SIGNING_KEY_PEM, signingPassphrase:env.RH_SIGNING_PASSPHRASE,
    expectedPublicKey:env.RH_SIGNING_EXPECTED_PUBLIC_KEY,
  });
  await ctx.ready;
  ctx.server.listen(port, "127.0.0.1");
  await once(ctx.server, "listening");
  console.log("[rh-enterprise-server] " + mode + " http://127.0.0.1:" + ctx.server.address().port + "/admin/");
  const stop = () => {
    ctx.server.close(async () => {
      try { await ctx.close(); }
      catch { process.exitCode = 1; console.error("存储关闭异常，请在下次启动前核对独立流水。"); }
    });
  };
  process.once("SIGTERM", stop);
  process.once("SIGINT", stop);
} catch (error) {
  process.exitCode = 1;
  const known = error instanceof SigningError || error instanceof StorageError || error instanceof PostgresChannelError;
  console.error(known ? error.message : "企业服务启动失败。请核对模式、租户、管理员凭证、数据库与独立流水、签名及本机模型配置。");
  if (ctx) await ctx.close();
}
