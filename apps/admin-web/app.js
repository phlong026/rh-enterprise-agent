// 荣赫企业 Agent 内网管理台前端（T35）：零外部依赖、严格 CSP、对接 @rh/enterprise-server。
export function buildAdminHeaders(adminToken) {
  return {
    "content-type": "application/json",
    authorization: `Bearer ${adminToken.trim()}`,
  };
}

export async function fetchOverview(baseUrl, adminToken) {
  const res = await fetch(`${baseUrl}/v1/admin/overview`, {
    headers: buildAdminHeaders(adminToken),
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error ?? `HTTP ${res.status}`);
  return data;
}

export async function fetchAudit(baseUrl, adminToken) {
  const res = await fetch(`${baseUrl}/v1/admin/audit`, {
    headers: buildAdminHeaders(adminToken),
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error ?? `HTTP ${res.status}`);
  return data;
}

export async function revokeTarget(baseUrl, adminToken, payload) {
  const res = await fetch(`${baseUrl}/v1/admin/revoke`, {
    method: "POST",
    headers: buildAdminHeaders(adminToken),
    body: JSON.stringify(payload),
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error ?? `HTTP ${res.status}`);
  return data;
}

export async function setBudgetDbOnline(baseUrl, adminToken, online) {
  const res = await fetch(`${baseUrl}/v1/admin/budget-db-status`, {
    method: "POST",
    headers: buildAdminHeaders(adminToken),
    body: JSON.stringify({ online }),
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error ?? `HTTP ${res.status}`);
  return data;
}

if (typeof document !== "undefined") {
  let budgetOnline = true;
  const $ = (id) => document.getElementById(id);
  const msg = (text, ok = false) => {
    const el = $("msg");
    el.className = ok ? "ok" : "err";
    el.textContent = text;
  };

  async function refresh() {
    const base = $("api-base").value.trim().replace(/\/$/, "");
    const tok = $("admin-token").value;
    try {
      const [ov, au] = await Promise.all([fetchOverview(base, tok), fetchAudit(base, tok)]);
      budgetOnline = ov.budget_db_online;
      $("status-badge").textContent = `在线 · 撤销序列 #${ov.revocation_seq}`;
      $("overview").textContent = JSON.stringify(ov, null, 2);
      $("audit").textContent = JSON.stringify(au.logs, null, 2);
      msg("已刷新最新受管状态", true);
    } catch (err) {
      $("status-badge").textContent = "鉴权失败或不可达";
      msg(String(err));
    }
  }

  $("btn-load").addEventListener("click", () => void refresh());
  $("btn-revoke").addEventListener("click", async () => {
    const base = $("api-base").value.trim().replace(/\/$/, "");
    const tok = $("admin-token").value;
    try {
      const r = await revokeTarget(base, tok, {
        tenant_id: $("rev-tenant").value.trim(),
        subject: $("rev-subject").value.trim() || undefined,
        device_id: $("rev-device").value.trim() || undefined,
      });
      msg(`已执行撤权，新撤销序列 #${r.revocation_seq}`, true);
      await refresh();
    } catch (err) {
      msg(String(err));
    }
  });
  $("btn-freeze").addEventListener("click", async () => {
    const base = $("api-base").value.trim().replace(/\/$/, "");
    const tok = $("admin-token").value;
    try {
      await setBudgetDbOnline(base, tok, !budgetOnline);
      await refresh();
    } catch (err) {
      msg(String(err));
    }
  });
}
