// 真实 HTTP 端到端测试：覆盖 T18/T19/T22/T31–T35 核心安全与幂等契约。
import test from "node:test";
import assert from "node:assert/strict";
import { createEnterpriseServer } from "../src/app.mjs";
import {
  catalogEntryCanonical,
  policyCanonical,
  verifyEd25519Hex,
} from "../src/crypto.mjs";

async function startTestServer() {
  const ctx = createEnterpriseServer({
    mode: "demo",
    masterKey: "SUPER-SECRET-MASTER-KEY-DO-NOT-LEAK",
    adminToken: "admin-secret-token-for-test",
  });
  await new Promise((resolve) => ctx.server.listen(0, "127.0.0.1", resolve));
  const { port } = ctx.server.address();
  const baseUrl = `http://127.0.0.1:${port}`;
  const close = () => new Promise((resolve) => ctx.server.close(resolve));
  return { ...ctx, baseUrl, close };
}

async function postJson(url, body, token) {
  const res = await fetch(url, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(token ? { authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify(body),
  });
  return { status: res.status, data: await res.json() };
}

test("T18/T31/T32/T33 身份签发、Ed25519 策略与技能清单验签、停用撤权", async () => {
  const s = await startTestServer();
  try {
    // 1. 签发短期凭证（响应不得含总密钥）
    const auth = await postJson(`${s.baseUrl}/v1/auth/issue`, {
      tenant_id: "ronghe-demo",
      subject: "alice",
      device_id: "dev-001",
    });
    assert.equal(auth.status, 200);
    assert.ok(!JSON.stringify(auth.data).includes("SUPER-SECRET-MASTER-KEY"));
    const token = auth.data.credential_token;
    assert.match(token, /^tok-[0-9a-f]{64}$/);

    // 2. 拉取岗位策略并验证 Ed25519 签名（与 Rust canonical 完全一致）
    const polRes = await fetch(`${s.baseUrl}/v1/policy`, {
      headers: { authorization: `Bearer ${token}` },
    });
    assert.equal(polRes.status, 200);
    const { policy, public_key_hex } = await polRes.json();
    assert.equal(
      verifyEd25519Hex(
        public_key_hex,
        `rh-policy-v1|${policyCanonical(policy)}`,
        policy.signature,
      ),
      true,
    );

    // 3. 拉取技能分发清单：工程岗只见 s-weekly，不见财务 s-recon，且签名有效
    const catRes = await fetch(`${s.baseUrl}/v1/skills/catalog`, {
      headers: { authorization: `Bearer ${token}` },
    });
    const cat = await catRes.json();
    assert.equal(cat.public_fallback, false);
    assert.deepEqual(cat.entries.map((e) => e.skill_id), ["s-weekly"]);
    assert.equal(
      verifyEd25519Hex(
        public_key_hex,
        `rh-dist-catalog-v1|${catalogEntryCanonical(cat.entries[0])}`,
        cat.entries[0].signature,
      ),
      true,
    );

    // 4. 普通用户请求管理接口返回 403（AC35B）
    const denied = await postJson(`${s.baseUrl}/v1/admin/revoke`, { tenant_id: "ronghe-demo", subject: "bob" }, token);
    assert.equal(denied.status, 403);

    // 5. 管理员停用 alice 后再次请求策略即刻被拒（AC31B）
    const rev = await postJson(
      `${s.baseUrl}/v1/admin/revoke`,
      { tenant_id: "ronghe-demo", subject: "alice" },
      s.adminToken,
    );
    assert.equal(rev.status, 200);
    assert.ok(rev.data.revocation_seq >= 2);
    const afterRevoke = await fetch(`${s.baseUrl}/v1/policy`, {
      headers: { authorization: `Bearer ${token}` },
    });
    assert.equal(afterRevoke.status, 403);
  } finally {
    await s.close();
  }
});

test("T18/T19/T22/T34/T35 网关白名单、标记零泄露、保密禁公网、幂等预占结算与额度库冻结", async () => {
  const s = await startTestServer();
  try {
    const auth = await postJson(`${s.baseUrl}/v1/auth/issue`, {
      tenant_id: "ronghe-demo",
      subject: "bob",
      device_id: "dev-002",
    });
    const token = auth.data.credential_token;

    // 1. 跨企业拒绝（零上游调用）
    const cross = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      { request_id: "r-cross", model: "intranet-qwen", claimed_tenant: "other-tenant" },
      token,
    );
    assert.equal(cross.status, 403);
    assert.equal(s.getUpstreamCalls(), 0);

    // 2. 保密任务路由到公网云模型 → 拒绝，零上游调用（AC22B）
    const conf = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      { request_id: "r-conf", model: "cloud-approved", confidential: true },
      token,
    );
    assert.equal(conf.status, 403);
    assert.equal(s.getUpstreamCalls(), 0);

    // 3. 合规请求含未授权标记字段 → 仅放行批准字段，禁止标记零命中（AC19B）
    const ok1 = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      {
        request_id: "r-ok-1",
        model: "intranet-qwen",
        confidential: true,
        summary_fields: { store: "云栖庭院", diff_yuan: -80, secret_marker: "CANARY-XYZ-999" },
        raw_prompt: "CANARY-PROMPT-888",
      },
      token,
    );
    assert.equal(ok1.status, 200);
    assert.equal(s.getUpstreamCalls(), 1);
    assert.ok(!JSON.stringify(ok1.data).includes("CANARY-"));

    // 4. 同请求号同载荷幂等：不再调用上游（AC34A）
    const dup = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      {
        request_id: "r-ok-1",
        model: "intranet-qwen",
        confidential: true,
        summary_fields: { store: "云栖庭院", diff_yuan: -80 },
      },
      token,
    );
    assert.equal(dup.status, 200);
    assert.equal(dup.data.reused, true);
    assert.equal(s.getUpstreamCalls(), 1);

    // 5. 同请求号异载荷返回 409（V2-16）
    const conflict = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      {
        request_id: "r-ok-1",
        model: "intranet-qwen",
        confidential: true,
        summary_fields: { store: "望山别院", diff_yuan: 99 },
      },
      token,
    );
    assert.equal(conflict.status, 409);

    // 6. 额度库停机 → 冻结新付费请求（503，V2-16）
    await postJson(`${s.baseUrl}/v1/admin/budget-db-status`, { online: false }, s.adminToken);
    const frozen = await postJson(
      `${s.baseUrl}/v1/gateway/infer`,
      { request_id: "r-frozen", model: "intranet-qwen" },
      token,
    );
    assert.equal(frozen.status, 503);
    assert.equal(s.getUpstreamCalls(), 1);

    // 7. 审计日志不含总密钥与禁止标记
    const auditRes = await fetch(`${s.baseUrl}/v1/admin/audit`, {
      headers: { authorization: `Bearer ${s.adminToken}` },
    });
    const auditText = await auditRes.text();
    assert.ok(!auditText.includes("SUPER-SECRET-MASTER-KEY"));
    assert.ok(!auditText.includes("CANARY-"));
    assert.ok(!auditText.includes(token));
  } finally {
    await s.close();
  }
});

test("T42 演示账号和演示管理员都不能签发离线授权或撤权介质",async()=>{
  const s=await startTestServer();
  try {
    const identity={tenant_id:"ronghe-demo",subject:"alice",device_id:"dev-001"};
    const auth=await postJson(s.baseUrl+"/v1/auth/issue",identity);
    assert.equal(auth.status,200);
    const lease=await postJson(s.baseUrl+"/v1/auth/offline",{},auth.data.credential_token);
    const media=await postJson(s.baseUrl+"/v1/admin/revocation-media",{},s.adminToken);
    for(const route of ["pilot","offline-kit"]) {
      const response=await postJson(s.baseUrl+"/v1/admin/"+route,{},s.adminToken);
      assert.equal(response.status,403);
      assert.ok(!response.data.signature);
    }
    assert.equal(lease.status,403);
    assert.equal(media.status,403);
    assert.ok(!lease.data.signature&&!media.data.signature);
  } finally {await s.close();}
});
