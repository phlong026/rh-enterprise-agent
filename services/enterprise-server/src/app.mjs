import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { configureSigning } from "./signing.mjs";
import { check, ContractError, identifier, record, requireMediaRequest, signedPolicy, signedModelPolicy, skillPackages, validatePercentageSource } from "./contract.mjs";
import { audit, openStorage } from "./database.mjs";
import { createAccess, fingerprint } from "./access.mjs";
import { createUpstream } from "./upstream.mjs";
import { createBilling, query } from "./billing.mjs";
import { handleAdmin } from "./admin.mjs";

const adminFiles = new Map([
  ["/admin/", ["index.html", "text/html"]],
  ["/admin/app.js", ["app.js", "text/javascript"]],
  ["/admin/style.css", ["style.css", "text/css"]],
]);

function headers(res) {
  res.setHeader("cache-control", "no-store");
  res.setHeader("x-content-type-options", "nosniff");
  res.setHeader("referrer-policy", "no-referrer");
  res.setHeader("cross-origin-resource-policy", "same-origin");
  res.setHeader("content-security-policy", "default-src 'self'; object-src 'none'; connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'");
}

function json(res, status, data) {
  if (res.destroyed) return;
  res.writeHead(status, { "content-type":"application/json; charset=utf-8" });
  res.end(JSON.stringify(data));
}

async function readBody(req) {
  check(req.headers["content-type"]?.split(";")[0].trim().toLowerCase() === "application/json", 415, "请提交 JSON 数据");
  const chunks = [];
  let n = 0;
  for await (const chunk of req) {
    n += chunk.length;
    check(n <= 32_768, 413, "请求超出大小限制");
    chunks.push(chunk);
  }
  let body;
  try { body = JSON.parse(Buffer.concat(chunks).toString("utf8"), validatePercentageSource); }
  catch (error) {
    if (error instanceof ContractError) throw error;
    throw new ContractError(400, "请求格式无效");
  }
  check(record(body), 400, "请提交 JSON 对象");
  return body;
}

async function dispatch(tx, route, url, body, token, state) {
  const { access, keypair, now, mode } = state;
  const public_key_hex = keypair.publicKeyHex;
  if (route === "GET /health") {
    const row = await tx.one("SELECT seq,online FROM journal.rh_register WHERE id=1");
    return { ok:true, service:"rh-enterprise-server", public_key_hex, mode, storage:tx.name,
      revocation_seq:row.seq, budget_db_online:Boolean(row.online) };
  }
  if (url.pathname.startsWith("/v1/admin/")) {
    access.admin(token);
    return handleAdmin(tx, route, url, body, state);
  }
  if (route === "POST /v1/auth/issue") return access.issue(tx, body);
  if (route === "POST /v1/auth/logout") return access.logout(tx, token);
  if (route === "POST /v1/auth/offline") {
    requireMediaRequest(mode, url, body);
    return access.offline(tx, token);
  }
  check(url.pathname.startsWith("/v1/"), 404, "未找到该服务");
  const session = await access.authorize(tx, token);
  switch (route) {
    case "GET /v1/model-policy":
      return signedModelPolicy(session, keypair);
    case "GET /v1/policy":
      return { public_key_hex, policy:signedPolicy(session, keypair, now()) };
    case "GET /v1/skills/catalog":
      return { public_key_hex, public_fallback:false, entries:session.allowed.map(item => item.entry) };
    case "GET /v1/skills/package": {
      const id = identifier(url.searchParams.get("skill_id"));
      const pack = session.allowed.find(item => item.entry.skill_id === id);
      check(pack, 403, "此岗位暂不可使用该技能");
      check(pack.entry.digest === url.searchParams.get("digest"), 409, "技能版本已变更，请刷新目录");
      await audit(tx, now(), "skills.download", fingerprint(id));
      return pack;
    }
    case "GET /v1/budget/query":
      return query(tx, url.searchParams.get("request_id"), session, keypair);
    default:
      if (route.startsWith("GET /v1/requests/")) return query(tx, route.slice("GET /v1/requests/".length), session, keypair);
      throw new ContractError(404, "未找到该服务");
  }
}

export function createEnterpriseServer(options = {}) {
  const { mode, adminToken } = options;
  check(mode === "demo" || mode === "trial", 400, "须明确指定 trial 或 demo 模式");
  const upstream = createUpstream(options);
  const demo = mode === "demo";
  const tenantId = demo ? "ronghe-demo" : identifier(options.tenantId);
  check(typeof adminToken === "string" && /^[A-Za-z0-9_-]{1,256}$/.test(adminToken) &&
    (demo || adminToken.length >= 32), 400, "请由管理员注入独立高强度令牌");
  if (demo) {
    check(!options.postgres && !options.database && !options.tenantId, 400, "演示仅支持独立内存数据");
  } else {
    const hasSqlite = Boolean(options.database && options.database !== ":memory:");
    check(options.database !== ":memory:" && hasSqlite !== Boolean(options.postgres), 400, "试用服务须指定唯一的持久数据源");
  }
  const timeoutMs = options.timeoutMs ?? 60_000;
  check(Number.isInteger(timeoutMs) && timeoutMs > 0 && timeoutMs <= 180_000, 400, "模型超时无效");
  const now = options.now ?? Date.now;
  const db = openStorage({ mode, tenantId, database:demo ? ":memory:" : options.database,
    postgres:options.postgres, initialBudgetCents:options.initialBudgetCents, loadSigning:configureSigning(options) });
  let state, billing;
  const ready = db.ready.then(keypair => {
    const packs = skillPackages(keypair);
    const access = createAccess({ mode, tenantId, keypair, adminToken, packs, now });
    billing = createBilling({ db, mode, access, keypair, upstream, now, timeoutMs });
    state = { mode, tenantId, keypair, packs, access, upstream, now };
  });

  const server = createServer({ headersTimeout:10_000, requestTimeout:15_000 }, async (req, res) => {
    headers(res);
    try {
      await ready;
      const url = new URL(req.url, "http://127.0.0.1");
      const route = req.method + " " + url.pathname;
      const file = req.method === "GET" && adminFiles.get(url.pathname);
      if (file) {
        const data = await readFile(new URL("../../../apps/admin-web/" + file[0], import.meta.url));
        res.writeHead(200, { "content-type":file[1] + "; charset=utf-8" });
        res.end(data);
        return;
      }
      const auth = req.headers.authorization;
      const token = auth?.startsWith("Bearer ") ? auth.slice(7) : "";
      const body = req.method === "POST" ? await readBody(req) : {};
      if (route === "POST /v1/gateway/infer") {
        const data = await billing.infer(token, body);
        if (data.status === "not_accepted") {
          const error = {quota:"试用额度不足",frozen:"新请求已冻结，仍可查单",not_configured:"未连接获准的本机模型"}[data.reason];
          json(res, data.reason === "quota" ? 402 : 503, {error,receipt:data});
          return;
        }
        json(res, data.status === "settled" ? 200 : 202, data);
        return;
      }
      const data = await db.run(tx => dispatch(tx, route, url, body, token, state));
      json(res, 200, data);
    } catch (error) {
      if (error instanceof ContractError) {
        if ([401,402,403,409].includes(error.status)) {
          try { await db.run(tx => audit(tx, now(), "request.denied", String(error.status))); }
          catch { json(res, 503, {error:"审计存储不可用，服务已冻结"}); return; }
        }
        json(res, error.status, { error:error.message });
      } else {
        json(res, 503, { error:"服务暂不可用，请先查单，勿重复提交" });
      }
    }
  });

  return {
    server, ready, close:db.close,
    get publicKeyHex() { return state?.keypair.publicKeyHex; },
    getUpstreamCalls:() => billing?.calls() ?? 0,
    ...(demo ? { adminToken } : {}),
  };
}
