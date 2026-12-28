// 管理台联调测试：真实对接 @rh/enterprise-server 验证总览、撤权、冻结与 403 鉴权拒绝。
import test from "node:test";
import assert from "node:assert/strict";
import { createEnterpriseServer } from "../../services/enterprise-server/src/app.mjs";
import { fetchAudit, fetchOverview, revokeTarget, setBudgetDbOnline } from "./app.js";

test("T35 管理台可拉取总览/审计、执行撤权与冻结，普通令牌被拒", async () => {
  const ctx = createEnterpriseServer({ mode: "demo", adminToken: "adm-test-only" });
  await new Promise((resolve) => ctx.server.listen(0, "127.0.0.1", resolve));
  const { port } = ctx.server.address();
  const baseUrl = `http://127.0.0.1:${port}`;
  try {
    await assert.rejects(() => fetchOverview(baseUrl, "not-admin"), /管理员/);

    const ov = await fetchOverview(baseUrl, "adm-test-only");
    assert.equal(ov.revocation_seq, 1);
    assert.equal(ov.budget_db_online, true);

    const rev = await revokeTarget(baseUrl, "adm-test-only", {
      tenant_id: "ronghe-demo",
      subject: "alice",
    });
    assert.equal(rev.revocation_seq, 2);

    const frozen = await setBudgetDbOnline(baseUrl, "adm-test-only", false);
    assert.equal(frozen.budget_db_online, false);

    const au = await fetchAudit(baseUrl, "adm-test-only");
    assert.ok(au.logs.length >= 2);
  } finally {
    await new Promise((resolve) => ctx.server.close(resolve));
  }
});

test("T35 只在同源管理台配置令牌，配对、技能、对账工具均可加载", async t => {
  const ctx = createEnterpriseServer({ mode:"demo", adminToken:"demo-test-admin" });
  await ctx.ready;
  await new Promise(resolve => ctx.server.listen(0,"127.0.0.1",resolve));
  t.after(async()=>{
    await new Promise(resolve=>ctx.server.close(resolve));
    await ctx.close();
  });
  const base = "http://127.0.0.1:" + ctx.server.address().port;
  const page = await fetch(base+"/admin/");
  assert.equal(page.status,200);
  assert.match(page.headers.get("content-security-policy"), /connect-src 'self'/);
  assert.equal(page.headers.get("access-control-allow-origin"),null);
  const html=await page.text();
  assert.ok(!html.includes("api-base")&&!html.includes("demo-test-admin"));
  for (const id of ["admin-token","member","skill-list","pending","copy-pair","public-key"]) assert.ok(html.includes('id="'+id+'"'));
  const css=await fetch(base+"/admin/style.css");
  assert.match(css.headers.get("content-type"),/^text\/css/);
  const script=await fetch(base+"/admin/app.js");
  assert.match(script.headers.get("content-type"),/^text\/javascript/);
  const js=await script.text();
  assert.ok(!/localStorage|sessionStorage|innerHTML/.test(js));
  assert.equal((await fetch(base+"/admin/app.test.js")).status,404);
  const auth=await fetch(base+"/v1/admin/overview",{headers:{authorization:"Bearer demo-test-admin"}});
  assert.equal((await auth.json()).mode,"demo");
});
