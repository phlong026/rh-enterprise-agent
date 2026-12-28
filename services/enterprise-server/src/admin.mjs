import { audit, changePolicy } from "./database.mjs";
import { check, identifier, defaults, baseline, restrictRole, requireMediaRequest, signedRevocation } from "./contract.mjs";
import { roleConfig, fingerprint } from "./access.mjs";
import { resolvePending } from "./billing.mjs";

function page(url) {
  const offset = Number(url.searchParams.get("offset") ?? 0);
  const limit = Number(url.searchParams.get("limit") ?? 50);
  check(Number.isSafeInteger(offset) && offset >= 0 && offset <= 1_000_000 &&
    Number.isSafeInteger(limit) && limit >= 1 && limit <= 100, 400, "分页参数无效");
  return { offset, limit };
}

async function overview(tx, url, state) {
  const { mode, tenantId, packs, upstream, keypair } = state;
  const { offset, limit } = page(url);
  const register = await tx.one("SELECT * FROM journal.rh_register WHERE id=1");
  const stats = await tx.one("SELECT COUNT(*) AS total, COUNT(cost) AS settlements, COALESCE(SUM(cost),0) AS spent, COALESCE(SUM(CASE WHEN cost IS NULL THEN reserve ELSE 0 END),0) AS held FROM journal.rh_ledger");
  const pending = await tx.all("SELECT request_id,model,payload_digest,reserve,ts,status FROM journal.rh_ledger WHERE cost IS NULL ORDER BY ts,request_id LIMIT 100");
  const bindings = await tx.all("SELECT u.subject,u.role,u.department,u.active AS user_active,d.device_id,d.active AS device_active FROM rh_users u JOIN rh_devices d ON d.subject=u.subject ORDER BY u.subject,d.device_id LIMIT ? OFFSET ?", limit, offset);
  // 只取当前页的员工及设备，不逐行查询或暴露其他页上设备的试投明细。
  const subjects=[...new Set(bindings.map(row=>row.subject))];
  const devices=bindings.map(row=>row.device_id);
  const placeholders=items=>items.map(()=>"?").join(",");
  const pilot_targets=!bindings.length ? [] : await tx.all(
    "SELECT subject,device_id,skill_id,version FROM rh_skill_targets WHERE (device_id='' AND subject IN ("+
      placeholders(subjects)+")) OR device_id IN ("+placeholders(devices)+") ORDER BY subject,device_id,skill_id",...subjects,...devices);
  const counts = await tx.one("SELECT (SELECT COUNT(*) FROM rh_users) AS users, COUNT(*) AS devices FROM rh_devices");
  const selections = await tx.all("SELECT * FROM rh_catalog");
  const catalog = [];
  for (const { entry } of packs) {
    if (mode === "demo" && entry.skill_id === "s-minutes") continue;
    const known = catalog.find(item => item.skill_id === entry.skill_id);
    if (known) { known.versions.push(entry.version); continue; }
    const current = selections.find(row => row.skill_id === entry.skill_id);
    catalog.push({ skill_id:entry.skill_id, roles:entry.roles, versions:[entry.version],
      version:current?.version ?? entry.version, paused:Boolean(current?.paused) });
  }
  const roles = [];
  for (const role of ["工程", "财务"]) {
    roles.push({ role, baseline:baseline(role, mode), config:await roleConfig(tx, role, mode) });
  }
  return {
    mode, storage:tx.name, public_key_hex:keypair.publicKeyHex,
    model_route:mode === "demo" ? "simulated" : upstream ? "loopback" : "unconfigured",
    revocation_seq:register.seq, budget_db_online:Boolean(register.online),
    tenants:[{tenant_id:tenantId, budget_remaining_cents:register.remaining, quota_cents:register.quota}],
    users:counts.users, devices:counts.devices, bindings, offset, limit, roles, catalog, pilot_targets,
    catalog_count:catalog.filter(item => !item.paused).length, ledger_count:stats.total,
    settlements:stats.settlements, spent_cents:stats.spent, reserved_cents:stats.held, pending,
  };
}

// 独立聚合，不读取成员明细、日志原文、上游请求或查单详情。
async function diagnostics(tx, url, body, now) {
  check(!url.search, 400, "诊断不接受查询参数");
  check(!["tenant_id","department","subject","device_id"].some(key => Object.hasOwn(body,key)), 403, "诊断不支持按身份或部门导出");
  check(body.manual === true && Object.keys(body).length === 1, 400, "请手动下载脱敏诊断");
  const counts = await tx.one(`SELECT p.revision AS schema_version,r.seq AS revocation_seq,r.online,
    (SELECT COUNT(*) FROM rh_users) AS users,
    (SELECT COUNT(*) FROM rh_devices) AS devices,
    (SELECT COUNT(*) FROM journal.rh_audit WHERE event='request.denied') AS denied_requests
    FROM rh_profile p JOIN journal.rh_register r ON p.id=r.id WHERE p.id=1`);
  const ledger = await tx.one(`SELECT
    COUNT(CASE WHEN status='reserved' THEN 1 END) AS reserved,
    COUNT(CASE WHEN status='needs_review' THEN 1 END) AS needs_review,
    COUNT(CASE WHEN status='settled' THEN 1 END) AS settled
    FROM journal.rh_ledger`);
  check(counts && [0,1].includes(counts.online) && [...Object.values(counts),...Object.values(ledger)]
    .every(n => Number.isSafeInteger(n) && n >= 0), 503, "诊断统计异常，已停止导出");
  await audit(tx, now(), "admin.diagnostics");
  return {
    format_version:1, schema_version:counts.schema_version, revocation_seq:counts.revocation_seq,
    users:counts.users, devices:counts.devices, denied_requests:counts.denied_requests,
    ledger:{frozen:counts.online===0, reserved:ledger.reserved, needs_review:ledger.needs_review, settled:ledger.settled},
  };
}

async function member(tx, body) {
  const { role, department } = body;
  defaults(role);
  const subject = identifier(body.subject);
  const device_id = identifier(body.device_id);
  check(typeof department === "string" && /^[\p{L}\p{N} _-]{1,48}$/u.test(department) && department.trim(), 400, "请填写部门名称");
  const device = await tx.one("SELECT * FROM rh_devices WHERE device_id=?", device_id);
  const user = await tx.one("SELECT active FROM rh_users WHERE subject=?", subject);
  check(!device || device.subject === subject, 409, "设备已归属其他账号");
  check(body.reactivate === true || (user?.active !== 0 && device?.active !== 0), 409, "请明确确认重新启用已撤权账号或设备");
  return { subject, device_id, role, department:department.trim() };
}

async function revoke(tx, body) {
  const target = {};
  if (body.subject !== undefined) {
    target.subject = identifier(body.subject);
    check(await tx.one("SELECT subject FROM rh_users WHERE subject=?", target.subject), 404, "未找到账号");
  }
  if (body.device_id !== undefined) {
    target.device_id = identifier(body.device_id);
    const row = await tx.one("SELECT subject FROM rh_devices WHERE device_id=?", target.device_id);
    check(row && (!target.subject || row.subject === target.subject), 404, "未找到对应设备");
  }
  check(target.subject || target.device_id, 400, "请先指定账号或设备");
  return target;
}

function exactRequest(url,body,keys) {
  check(!url.search&&Object.keys(body).length===keys.length&&keys.every(key=>Object.hasOwn(body,key)),400,"请只提交本次操作所需字段");
}

async function pilot(tx,url,body,state) {
  const scoped=Object.hasOwn(body,"device_id");
  exactRequest(url,body,scoped ? ["subject","device_id","skill_id","version"] : ["subject","skill_id","version"]);
  const subject=identifier(body.subject),device_id=scoped?identifier(body.device_id):"";
  const skill_id=identifier(body.skill_id),{version}=body;
  if(version===null) {
    check(await tx.one("SELECT version FROM rh_skill_targets WHERE subject=? AND device_id=? AND skill_id=?",
      subject,device_id,skill_id),404,"未找到这项试投");
  } else {
    const member=await tx.one("SELECT u.role FROM rh_users u JOIN rh_devices d ON d.subject=u.subject WHERE u.active=1 AND d.active=1 AND u.subject=? AND (?='' OR d.device_id=?) LIMIT 1",
      subject,device_id,device_id);
    check(member,403,"账号或设备未获授权");
    const pack=state.packs.find(p=>p.entry.skill_id===skill_id&&p.entry.version===version);
    check(pack,404,"未找到获准的技能版本");
    const config=await roleConfig(tx,member.role,state.mode);
    const selected=await tx.one("SELECT paused FROM rh_catalog WHERE skill_id=?",skill_id);
    check(!selected?.paused&&pack.entry.roles.includes(member.role)&&config.allowed_skills.includes(skill_id),403,"技能已暂停或不在该岗位授权范围内");
  }
  return {subject,device_id,skill_id,version};
}

export async function handleAdmin(tx, route, url, body, state) {
  const { tenantId, access, now, packs } = state;
  const update = async (kind, data, ref) => {
    const revocation_seq = await changePolicy(tx, kind, data, now());
    await audit(tx, now(), "admin." + kind, fingerprint(ref));
    return { ok:true, revocation_seq };
  };
  if (body.tenant_id !== undefined) check(body.tenant_id === tenantId, 403, "企业不匹配");
  switch (route) {
    case "GET /v1/admin/overview": return overview(tx, url, state);
    case "POST /v1/admin/diagnostics": return diagnostics(tx, url, body, now);
    case "GET /v1/admin/audit": {
      const { offset, limit } = page(url);
      const logs = await tx.all("SELECT * FROM journal.rh_audit ORDER BY id DESC LIMIT ? OFFSET ?", limit, offset);
      return { logs, offset, limit };
    }
    case "POST /v1/admin/members":
      check(body.tenant_id === tenantId, 403, "请指定当前企业");
      return update("member", await member(tx, body), body.subject);
    case "POST /v1/admin/revoke":
      check(body.tenant_id === tenantId, 403, "请指定当前企业");
      return update("revoke", await revoke(tx, body), body.subject ?? body.device_id);
    case "POST /v1/admin/pair": return access.pair(tx, body);
    case "POST /v1/admin/pilot":
      check(state.mode==="trial",403,"演示环境不支持定向试投");
      return update("pilot",await pilot(tx,url,body,state),body.device_id??body.subject);
    case "POST /v1/admin/offline-kit":
      check(state.mode==="trial",403,"演示环境不签发离线介质");
      exactRequest(url,body,["subject","device_id","challenge","skills"]);
      return access.offlineKit(tx,body);
    case "POST /v1/admin/revocation-media": {
      requireMediaRequest(state.mode, url, body);
      const { seq } = await tx.one("SELECT seq FROM journal.rh_register WHERE id=1");
      const media = signedRevocation(tenantId, seq, state.keypair, now());
      await audit(tx, media.issued_at, "admin.revocation_media", String(seq));
      return media;
    }
    case "POST /v1/admin/role": {
      const {role,config}=body;
      // 旧版管理台没有强制项控件，不能因其调整其他权限而隐式解除锁定。
      if(typeof role==="string"&&config&&typeof config==="object"&&!Object.hasOwn(config,"mandatory_skills")) {
        config.mandatory_skills=(await roleConfig(tx,role,state.mode)).mandatory_skills;
      }
      return update("role",{role,config:restrictRole(role,config,state.mode)},role);
    }
    case "POST /v1/admin/catalog": {
      const {skill_id, version, paused} = body;
      check(typeof paused === "boolean", 400, "请明确是否暂停");
      check(packs.some(p => p.entry.skill_id === skill_id && p.entry.version === version), 404, "未找到获准的技能版本");
      return update("catalog", {skill_id, version, paused}, skill_id);
    }
    case "POST /v1/admin/quota": {
      const quota = body.quota_cents;
      const row = await tx.one("SELECT quota,remaining FROM journal.rh_register WHERE id=1");
      check(Number.isSafeInteger(quota) && quota >= row.quota - row.remaining && quota <= 1_000_000_000,
        400, "试用总额度须覆盖已结算及在途预占");
      await tx.run("UPDATE journal.rh_register SET quota=?,remaining=? WHERE id=1", quota, quota - row.quota + row.remaining);
      await audit(tx, now(), "admin.quota");
      return { quota_cents:quota };
    }
    case "POST /v1/admin/budget-db-status": {
      check(typeof body.online === "boolean", 400, "请明确冻结状态");
      await tx.run("UPDATE journal.rh_register SET online=? WHERE id=1", Number(body.online));
      await audit(tx, now(), body.online ? "admin.unfreeze" : "admin.freeze");
      return { ok:true, budget_db_online:body.online };
    }
    case "POST /v1/admin/resolve":
      return resolvePending(tx, body, now());
    default: check(false, 404, "未找到管理操作");
  }
}
