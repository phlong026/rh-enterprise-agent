// 荣赫企业 Agent 内网受控服务核心逻辑（T18 / T19 / T22 / T23 / T31–T35）。
// 注意：总密钥仅保留在服务端闭包内，严禁进入任何响应体、审计日志或管理视图。

import http from "node:http";
import {
  catalogEntryCanonical,
  generateEd25519Keypair,
  policyCanonical,
  randomToken,
  sha256Hex,
  signEd25519Hex,
} from "./crypto.mjs";

const ALLOWED_INFER_FIELDS = new Set([
  "request_id",
  "model",
  "confidential",
  "summary_fields",
]);

const DEFAULT_ROLE_POLICIES = {
  工程: {
    allowed_tools: ["list_local_files", "read_template_summary", "inspect_table_header"],
    allowed_skills: ["s-weekly", "s-review", "s-minutes"],
  },
  财务: {
    allowed_tools: ["inspect_table_header"],
    allowed_skills: ["s-recon"],
  },
};

function sendJson(res, status, data) {
  const body = JSON.stringify(data);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "x-content-type-options": "nosniff",
    "cache-control": "no-store",
  });
  res.end(body);
}

async function readJsonBody(req) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > 1024 * 1024) {
      throw new Error("请求体超限（1 MiB）");
    }
    chunks.push(chunk);
  }
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) return {};
  return JSON.parse(raw);
}

function redactText(text, secrets) {
  let out = String(text ?? "");
  for (const s of secrets) {
    if (s && s.length >= 6) {
      out = out.replaceAll(s, "[REDACTED]");
    }
  }
  return out;
}

export function createEnterpriseServer(options = {}) {
  const masterKey = options.masterKey ?? randomToken("mk-server-only");
  const adminToken = options.adminToken ?? randomToken("adm");
  const keypair = options.keypair ?? generateEd25519Keypair();
  const nowFn = options.now ?? (() => Date.now());
  const upstreamFn =
    options.upstreamFn ??
    (async ({ model, approvedSummary }) => ({
      model,
      output: `[模拟受控上游已收悉] ${JSON.stringify(approvedSummary)}`,
    }));

  // 多租户受控实例数据（单实例强隔离）
  const tenants = new Map();
  const users = new Map(); // key = `${tenant_id}:${subject}`
  const devices = new Map(); // key = `${tenant_id}:${device_id}`
  const tokens = new Map(); // token -> { tenant_id, subject, device_id, role, expires_at }
  const ledger = new Map(); // request_id -> billing record
  const auditLogs = [];
  let revocationSeq = 1;
  let budgetDbOnline = true;
  let upstreamCalls = 0;

  // 默认种子租户与账号（演示与受管测试环境）
  function seedTenant(tenantId) {
    tenants.set(tenantId, {
      tenant_id: tenantId,
      budget_remaining_cents: 50_000,
      allowed_models: ["intranet-qwen", "local-llama", "cloud-approved"],
      private_models: ["intranet-qwen", "local-llama"],
    });
  }
  seedTenant("ronghe-demo");
  seedTenant("other-tenant");

  users.set("ronghe-demo:alice", {
    tenant_id: "ronghe-demo",
    subject: "alice",
    role: "工程",
    status: "active",
  });
  users.set("ronghe-demo:bob", {
    tenant_id: "ronghe-demo",
    subject: "bob",
    role: "财务",
    status: "active",
  });
  users.set("other-tenant:alice", {
    tenant_id: "other-tenant",
    subject: "alice",
    role: "工程",
    status: "active",
  });
  devices.set("ronghe-demo:dev-001", {
    tenant_id: "ronghe-demo",
    device_id: "dev-001",
    subject: "alice",
    status: "active",
  });
  devices.set("ronghe-demo:dev-002", {
    tenant_id: "ronghe-demo",
    device_id: "dev-002",
    subject: "bob",
    status: "active",
  });
  devices.set("other-tenant:dev-900", {
    tenant_id: "other-tenant",
    device_id: "dev-900",
    subject: "alice",
    status: "active",
  });

  // 签名后的岗位技能分发清单（与 Rust distribution.rs 格式一致）
  const catalogRaw = [
    {
      skill_id: "s-weekly",
      version: "2.0.0",
      digest: `sha256:${sha256Hex("rh-weekly-2.0.0")}`,
      roles: ["工程"],
    },
    {
      skill_id: "s-recon",
      version: "2.0.0",
      digest: `sha256:${sha256Hex("rh-recon-2.0.0")}`,
      roles: ["财务"],
    },
  ];
  const signedCatalog = catalogRaw.map((item) => {
    const entry = { ...item, signature: "" };
    entry.signature = signEd25519Hex(
      keypair.privateKey,
      `rh-dist-catalog-v1|${catalogEntryCanonical(entry)}`,
    );
    return entry;
  });

  function audit(event, detail) {
    const secrets = [masterKey, adminToken, ...tokens.keys()];
    auditLogs.push({
      ts: nowFn(),
      event,
      detail: redactText(JSON.stringify(detail), secrets),
    });
  }

  function extractBearer(req) {
    const header = req.headers.authorization ?? "";
    return header.startsWith("Bearer ") ? header.slice(7).trim() : "";
  }

  function requireAdmin(req) {
    return extractBearer(req) === adminToken;
  }

  function buildSignedPolicy(role) {
    const now = nowFn();
    const spec = DEFAULT_ROLE_POLICIES[role] ?? { allowed_tools: [], allowed_skills: [] };
    const p = {
      policy_version: `2026.12-${role}-r${revocationSeq}`,
      role,
      allowed_tools: spec.allowed_tools,
      allowed_skills: spec.allowed_skills,
      valid_until: now + 3_600_000,
      revocation_seq: revocationSeq,
      offline_lease_until: now + 1_800_000,
      signature: "",
    };
    p.signature = signEd25519Hex(keypair.privateKey, `rh-policy-v1|${policyCanonical(p)}`);
    return p;
  }

  function validateClientToken(req) {
    const tok = extractBearer(req);
    const session = tokens.get(tok);
    if (!session) return { ok: false, status: 401, error: "凭证无效" };
    if (nowFn() > session.expires_at) return { ok: false, status: 401, error: "凭证已过期" };
    const user = users.get(`${session.tenant_id}:${session.subject}`);
    if (!user || user.status !== "active") {
      return { ok: false, status: 403, error: "账号已停用，拒绝请求" };
    }
    const dev = devices.get(`${session.tenant_id}:${session.device_id}`);
    if (!dev || dev.status !== "active") {
      return { ok: false, status: 403, error: "设备已停用，拒绝请求" };
    }
    return { ok: true, session, user, token: tok };
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://127.0.0.1");
    const method = req.method ?? "GET";

    try {
      if (method === "GET" && url.pathname === "/health") {
        return sendJson(res, 200, {
          ok: true,
          service: "rh-enterprise-server",
          revocation_seq: revocationSeq,
          budget_db_online: budgetDbOnline,
          public_key_hex: keypair.publicKeyHex,
        });
      }

      if (method === "POST" && url.pathname === "/v1/auth/issue") {
        const body = await readJsonBody(req);
        const tenantId = String(body.tenant_id ?? "");
        const subject = String(body.subject ?? "");
        const deviceId = String(body.device_id ?? "");
        const user = users.get(`${tenantId}:${subject}`);
        if (!user || user.status !== "active") {
          audit("auth.denied", { tenantId, subject, reason: "user_inactive_or_missing" });
          return sendJson(res, 403, { error: "账号不存在或已停用" });
        }
        const dev = devices.get(`${tenantId}:${deviceId}`);
        if (!dev || dev.status !== "active" || dev.subject !== subject) {
          audit("auth.denied", { tenantId, subject, deviceId, reason: "device_invalid" });
          return sendJson(res, 403, { error: "设备未绑定或已停用" });
        }
        const token = randomToken("tok");
        const expiresAt = nowFn() + 1_800_000;
        tokens.set(token, { tenant_id: tenantId, subject, device_id: deviceId, role: user.role, expires_at: expiresAt });
        audit("auth.issued", { tenantId, subject, deviceId, role: user.role });
        return sendJson(res, 200, {
          tenant_id: tenantId,
          subject,
          device_id: deviceId,
          role: user.role,
          credential_token: token,
          expires_at: expiresAt,
          public_key_hex: keypair.publicKeyHex,
        });
      }

      if (method === "GET" && url.pathname === "/v1/policy") {
        const auth = validateClientToken(req);
        if (!auth.ok) return sendJson(res, auth.status, { error: auth.error });
        const policy = buildSignedPolicy(auth.user.role);
        return sendJson(res, 200, { public_key_hex: keypair.publicKeyHex, policy });
      }

      if (method === "GET" && url.pathname === "/v1/skills/catalog") {
        const auth = validateClientToken(req);
        if (!auth.ok) return sendJson(res, auth.status, { error: auth.error });
        const items = signedCatalog.filter((e) => e.roles.includes(auth.user.role));
        return sendJson(res, 200, {
          public_key_hex: keypair.publicKeyHex,
          public_fallback: false,
          entries: items,
        });
      }

      if (method === "POST" && url.pathname === "/v1/gateway/infer") {
        const auth = validateClientToken(req);
        if (!auth.ok) {
          audit("gateway.denied", { reason: auth.error });
          return sendJson(res, auth.status, { error: auth.error });
        }
        const body = await readJsonBody(req);
        const claimedTenant = body.claimed_tenant ? String(body.claimed_tenant) : auth.session.tenant_id;
        if (claimedTenant !== auth.session.tenant_id) {
          audit("gateway.denied", { reason: "cross_tenant", tenant: auth.session.tenant_id });
          return sendJson(res, 403, { error: "跨企业请求被拒绝" });
        }
        if (!budgetDbOnline) {
          audit("gateway.frozen", { reason: "budget_db_offline" });
          return sendJson(res, 503, { error: "额度库不可用：已冻结新付费请求，本机规则不受影响" });
        }
        const requestId = String(body.request_id ?? "").trim();
        const model = String(body.model ?? "").trim();
        const confidential = Boolean(body.confidential);
        if (!requestId || !model) {
          return sendJson(res, 400, { error: "缺少 request_id 或 model" });
        }

        // 外发白名单重建载荷（T19）：严禁原文透传额外字段
        const approvedSummary = {};
        const rawFields = body.summary_fields && typeof body.summary_fields === "object" ? body.summary_fields : {};
        for (const [k, v] of Object.entries(rawFields)) {
          if (["store", "period", "actual_pct", "diff_yuan"].includes(k)) {
            approvedSummary[k] = v;
          }
        }
        const payloadDigest = sha256Hex(
          JSON.stringify({ model, confidential, approvedSummary }),
        );

        // 幂等预占检查（T34 / V2-16）
        const existing = ledger.get(requestId);
        if (existing) {
          if (existing.payload_digest !== payloadDigest) {
            audit("budget.conflict", { request_id: requestId });
            return sendJson(res, 409, { error: "同请求号异载荷，拒绝" });
          }
          return sendJson(res, 200, {
            reused: true,
            status: existing.status,
            request_id: requestId,
            cost_cents: existing.cost_cents,
            result: existing.result,
          });
        }

        const tenant = tenants.get(auth.session.tenant_id);
        if (!tenant || !tenant.allowed_models.includes(model)) {
          return sendJson(res, 403, { error: `模型未获批准: ${model}` });
        }
        // T22：保密任务不得降级到公网云模型
        if (confidential && !tenant.private_models.includes(model)) {
          audit("gateway.denied", { reason: "confidential_public_blocked", model });
          return sendJson(res, 403, { error: "保密任务禁止路由到公网模型，公网零请求" });
        }
        const costCents = 100;
        if (tenant.budget_remaining_cents < costCents) {
          audit("gateway.denied", { reason: "budget_exceeded", tenant: tenant.tenant_id });
          return sendJson(res, 402, { error: "企业额度不足，上游零调用" });
        }

        // 预占 → 调用受控上游 → 结算
        tenant.budget_remaining_cents -= costCents;
        const record = {
          request_id: requestId,
          tenant_id: tenant.tenant_id,
          subject: auth.session.subject,
          model,
          payload_digest: payloadDigest,
          cost_cents: costCents,
          status: "reserved",
          result: null,
        };
        ledger.set(requestId, record);

        // 标记过滤掉的未授权字段仅做计数，不记录原文
        const droppedFieldCount = Object.keys(body).filter((k) => !ALLOWED_INFER_FIELDS.has(k) && k !== "claimed_tenant").length;
        upstreamCalls += 1;
        const result = await upstreamFn({ model, approvedSummary });
        record.status = "settled";
        record.result = result;

        audit("gateway.settled", {
          request_id: requestId,
          model,
          cost_cents: costCents,
          dropped_fields: droppedFieldCount,
        });
        return sendJson(res, 200, {
          reused: false,
          status: "settled",
          request_id: requestId,
          cost_cents: costCents,
          result,
        });
      }

      if (method === "GET" && url.pathname === "/v1/budget/query") {
        const auth = validateClientToken(req);
        if (!auth.ok) return sendJson(res, auth.status, { error: auth.error });
        const requestId = url.searchParams.get("request_id") ?? "";
        const rec = ledger.get(requestId);
        if (!rec || rec.tenant_id !== auth.session.tenant_id) {
          return sendJson(res, 404, { error: "未找到该请求流水" });
        }
        return sendJson(res, 200, {
          request_id: rec.request_id,
          status: rec.status,
          cost_cents: rec.cost_cents,
          payload_digest: rec.payload_digest,
        });
      }

      // ---- 管理员接口（普通用户一律 403） ----
      if (url.pathname.startsWith("/v1/admin/")) {
        if (!requireAdmin(req)) {
          audit("admin.denied", { path: url.pathname });
          return sendJson(res, 403, { error: "需要管理员权限" });
        }
        if (method === "POST" && url.pathname === "/v1/admin/revoke") {
          const body = await readJsonBody(req);
          revocationSeq += 1;
          if (body.tenant_id && body.subject) {
            const u = users.get(`${body.tenant_id}:${body.subject}`);
            if (u) u.status = "disabled";
          }
          if (body.tenant_id && body.device_id) {
            const d = devices.get(`${body.tenant_id}:${body.device_id}`);
            if (d) d.status = "disabled";
          }
          audit("admin.revoke", {
            revocation_seq: revocationSeq,
            tenant_id: body.tenant_id ?? null,
            subject: body.subject ?? null,
            device_id: body.device_id ?? null,
          });
          return sendJson(res, 200, { ok: true, revocation_seq: revocationSeq });
        }
        if (method === "POST" && url.pathname === "/v1/admin/budget-db-status") {
          const body = await readJsonBody(req);
          budgetDbOnline = Boolean(body.online);
          audit("admin.budget_db", { online: budgetDbOnline });
          return sendJson(res, 200, { ok: true, budget_db_online: budgetDbOnline });
        }
        if (method === "GET" && url.pathname === "/v1/admin/overview") {
          return sendJson(res, 200, {
            revocation_seq: revocationSeq,
            budget_db_online: budgetDbOnline,
            upstream_calls: upstreamCalls,
            public_key_hex: keypair.publicKeyHex,
            tenants: [...tenants.values()].map((t) => ({
              tenant_id: t.tenant_id,
              budget_remaining_cents: t.budget_remaining_cents,
            })),
            users: [...users.values()],
            devices: [...devices.values()],
            catalog_count: signedCatalog.length,
            ledger_count: ledger.size,
          });
        }
        if (method === "GET" && url.pathname === "/v1/admin/audit") {
          return sendJson(res, 200, { logs: auditLogs.slice(-100) });
        }
      }

      return sendJson(res, 404, { error: "接口不存在" });
    } catch (err) {
      audit("server.error", { message: err instanceof Error ? err.message : String(err) });
      return sendJson(res, 500, { error: "服务内部错误" });
    }
  });

  return {
    server,
    adminToken,
    publicKeyHex: keypair.publicKeyHex,
    getUpstreamCalls: () => upstreamCalls,
  };
}
