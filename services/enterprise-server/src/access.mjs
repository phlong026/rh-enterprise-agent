import { timingSafeEqual } from "node:crypto";
import { randomToken, sha256Hex } from "./crypto.mjs";
import { activePackages, check, defaults, identifier, restrictRole, signedOffline } from "./contract.mjs";
import { audit } from "./database.mjs";

const hash = value => sha256Hex(typeof value === "string" ? value : "");
export const fingerprint = value => hash(value).slice(0, 16);

export async function roleConfig(tx, role, mode) {
  const row = await tx.one("SELECT config FROM rh_roles WHERE role=?", role);
  return row ? restrictRole(role, JSON.parse(row.config), mode) : defaults(role);
}

export function createAccess({ tenantId, mode, adminToken, packs, keypair, now }) {
  const adminHash = Buffer.from(hash(adminToken), "hex");
  const pairs = new Map();
  const sessions = new Map();

  function admin(token) {
    check(timingSafeEqual(adminHash, Buffer.from(hash(token), "hex")), 403, "需要管理员授权");
  }

  function scope({ tenant_id, subject, device_id }) {
    check(tenant_id === tenantId, 403, "企业不匹配");
    return { tenant_id, subject: identifier(subject), device_id: identifier(device_id) };
  }

  async function account(tx, id) {
    const row = await tx.one(
      "SELECT u.role,p.seq FROM rh_users u JOIN rh_devices d ON d.subject=u.subject CROSS JOIN rh_profile p WHERE u.subject=? AND d.device_id=? AND u.active=1 AND d.active=1 AND p.id=1",
      id.subject, id.device_id);
    check(row, 403, "账号或设备未获授权");
    return row;
  }

  function limit(map) {
    for (const [key, item] of map) if (item.expires_at <= now()) map.delete(key);
    check(map.size < 4096, 429, "同时授权数量已达上限");
  }

  async function pair(tx, body) {
    const id = scope(body);
    const { seq } = await account(tx, id);
    // 同设备重发时立即废弃原配对码，持久层只记录动作和标识摘要。
    for (const [key, item] of pairs) if (item.device_id === id.device_id) pairs.delete(key);
    limit(pairs);
    const pairing_code = randomToken("pair");
    const expires_at = now() + 300_000;
    await audit(tx, now(), "admin.pair", fingerprint(id.device_id));
    pairs.set(hash(pairing_code), { ...id, seq, expires_at });
    return { ...id, pairing_code, expires_at, public_key_hex:keypair.publicKeyHex };
  }

  async function issue(tx, body) {
    const id = scope(body);
    const code = hash(body.pairing_code);
    const grant = pairs.get(code);
    const { role, seq } = await account(tx, id);
    if (mode === "trial" || body.pairing_code !== undefined) {
      check(grant && grant.expires_at > now() && grant.seq === seq &&
        grant.subject === id.subject && grant.device_id === id.device_id, 403, "配对无效，请联系管理员重新配对");
      pairs.delete(code);
    }
    limit(sessions);
    const credential_token = randomToken("tok");
    const expires_at = now() + 1_800_000;
    await audit(tx, now(), "auth.issued", fingerprint(id.device_id));
    sessions.set(hash(credential_token), { ...id, seq, role, expires_at });
    return { ...id, role, expires_at, credential_token, public_key_hex: keypair.publicKeyHex, mode };
  }

  async function authorize(tx, token) {
    const session = sessions.get(hash(token));
    check(session && session.expires_at > now(), 401, "请重新配对登录");
    const { role, seq } = await account(tx, session);
    check(seq === session.seq && role === session.role, 403, "企业策略已变更，请重新配对");
    const config = await roleConfig(tx, role, mode);
    const active = activePackages(packs, await tx.all("SELECT * FROM rh_catalog"), mode);
    const allowed = active.filter(({entry}) => entry.roles.includes(role) && config.allowed_skills.includes(entry.skill_id));
    return { ...session, config: { ...config, allowed_skills: allowed.map(p => p.entry.skill_id) }, allowed };
  }

  async function offline(tx, token) {
    const session = await authorize(tx, token);
    const lease = signedOffline(session, keypair, now());
    // 同一实例的授权、审计、注销位于同一个串行事务中，提交前不返回签名。
    await audit(tx, lease.issued_at, "auth.offline", fingerprint(session.device_id));
    check(sessions.delete(hash(token)), 401, "请重新配对登录");
    return lease;
  }

  async function logout(tx, token) {
    const successful = sessions.delete(hash(token));
    if (successful) await audit(tx, now(), "auth.logout");
    return { ok: true };
  }

  return { admin, pair, issue, authorize, offline, logout };
}
