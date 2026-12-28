// 同一台试用服务串行执行短事务。绝不在数据库事务内等待模型响应。
import { DatabaseSync } from "node:sqlite";
import { chmodSync, existsSync, lstatSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { randomToken } from "./crypto.mjs";
import { connectPostgres } from "./postgres.mjs";

const [baseDDL,signerDDL] = ["trial-v1.sql","trial-v2.sql"].map(name =>
  readFileSync(new URL("../deploy/" + name, import.meta.url), "utf8")
    .split(";").map(statement => statement.trim()).filter(Boolean));
const targetDDL = readFileSync(new URL("../deploy/trial-v3.sql",import.meta.url),"utf8").trim().replace(/;$/, "");
const declinesDDL = readFileSync(new URL("../deploy/trial-v4.sql",import.meta.url),"utf8").trim().replace(/;$/, "");
// 启动入口只展示本模块内的固定诊断，不传递数据库原始文本。
export class StorageError extends Error {}
const stateFailure = () => new StorageError("恢复流水不一致，冻结服务。请核对实例、版本、撤权及额度快照。");

// 与 trial-v1…v4 的物理列顺序一致。按位置插入的表不能静默接受调序的列。
const required = [
  [1,"rh_profile","id tenant instance seq revision","企业标识"],
  [1,"rh_users","subject department role active","成员"],
  [1,"rh_devices","device_id subject active","设备"],
  [1,"rh_catalog","skill_id version paused","技能目录"],
  [1,"rh_roles","role config","岗位策略"],
  [1,"journal.rh_register","id tenant instance seq quota remaining online","流水登记"],
  [1,"journal.rh_changes","seq kind data ts","策略变更"],
  [1,"journal.rh_ledger","request_id subject model payload_digest status reserve cost price_version usage_data evidence ts","计费流水"],
  [1,"journal.rh_audit","id ts event ref","审计记录"],
  [2,"rh_signer_pin","id instance public_key","签名绑定"],
  [2,"journal.rh_signer","id instance public_key encrypted_key","签名记录"],
  [3,"rh_skill_targets","subject device_id skill_id version","试投"],
  [4,"journal.rh_declines","request_hash actor_hash model payload_digest reason ts","未受理记录"],
];

async function readLayout(tx) {
  const result = new Map();
  for (const {area,name,field} of await tx.columns()) {
    const key = area === "journal" ? "journal." + name : name;
    if (!result.has(key)) result.set(key, []);
    result.get(key).push(field);
  }
  return result;
}

function requireLayout(layout, revision) {
  for (const [since,name,expected,label] of required) {
    if ((since <= revision || layout.has(name)) && !isDeepStrictEqual(layout.get(name),expected.split(" "))) {
      throw new StorageError(label + "结构缺失或版本不符。服务未启动，请核对库版本并恢复完整快照和独立流水。");
    }
  }
}

// 独立流水可能比主库新。一次明确拒收与一次审计在同一事务中使用相同的时点。
// 按时点汇总，避免把同毫秒发生的多次拒收合并为一次，不需要原始请求号。
async function checkDeclines(tx, layout) {
  const mismatch = layout.has("journal.rh_declines")
    ? await tx.one(`SELECT 1 AS mismatch FROM (
        SELECT ts,1 AS delta FROM journal.rh_declines
        UNION ALL SELECT ts,-1 AS delta FROM journal.rh_audit WHERE event='gateway.not_accepted'
      ) events GROUP BY ts HAVING SUM(delta)<>0 LIMIT 1`)
    : await tx.one("SELECT 1 AS mismatch FROM journal.rh_audit WHERE event='gateway.not_accepted' LIMIT 1");
  if (mismatch) throw new StorageError("未受理记录与审计流水不一致。服务未启动，请恢复完整快照和独立流水。");
}

function connectSqlite(filename) {
  const memory = filename === ":memory:";
  const path = memory ? filename : resolve(filename);
  const journal = memory ? filename : path + ".journal.db";
  const exists = !memory && existsSync(path);
  if (!memory) {
    if (exists !== existsSync(journal)) throw stateFailure();
    if (exists && (!lstatSync(path).isFile() || !lstatSync(journal).isFile())) throw stateFailure();
    mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
  }
  const db = new DatabaseSync(path);
  try {
    db.prepare("ATTACH DATABASE ? AS journal").run(journal);
    // SQLite 多库原子性要求主库在磁盘且使用回滚日志，不能切换 WAL。
    if (!memory) {
      for (const file of [path, journal]) chmodSync(file, 0o600);
      db.exec("PRAGMA main.journal_mode=DELETE; PRAGMA journal.journal_mode=DELETE;");
      // 独占连接直到退出，防止第二实例把仍在执行的预占误判成崩溃遗留。
      db.exec("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;");
    }
    db.exec("PRAGMA busy_timeout=1000; PRAGMA main.synchronous=FULL; PRAGMA journal.synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;");
    return {
      exists,
      name: memory ? "memory" : "sqlite",
      begin: () => db.exec("BEGIN IMMEDIATE"),
      commit: () => db.exec("COMMIT"),
      rollback: () => db.exec("ROLLBACK"),
      close: () => db.close(),
      columns: () => db.prepare(`SELECT s.schema AS area, s.name, c.name AS field
        FROM pragma_table_list() s JOIN pragma_table_info(s.name,s.schema) c
        WHERE s.schema IN ('main','journal') AND s.type='table'
        ORDER BY s.schema,s.name,c.cid`).all(),
      run: (sql, ...args) => db.prepare(sql).run(...args),
      all: (sql, ...args) => db.prepare(sql).all(...args),
      one: (sql, ...args) => db.prepare(sql).get(...args),
    };
  } catch (e) {
    db.close();
    if (e.errcode === 5 || e.errcode === 6) throw new Error("已有企业服务占用该数据库");
    throw e;
  }
}

async function apply(tx, kind, body) {
  switch (kind) {
    case "member":
      await tx.run("INSERT INTO rh_users VALUES (?,?,?,1) ON CONFLICT(subject) DO UPDATE SET department=excluded.department, role=excluded.role, active=1", body.subject, body.department, body.role);
      await tx.run("INSERT INTO rh_devices VALUES (?,?,1) ON CONFLICT(device_id) DO UPDATE SET active=1", body.device_id, body.subject);
      break;
    case "revoke":
      if (body.subject) await tx.run("UPDATE rh_users SET active=0 WHERE subject=?", body.subject);
      if (body.device_id) await tx.run("UPDATE rh_devices SET active=0 WHERE device_id=?", body.device_id);
      if (body.subject) await tx.run("DELETE FROM rh_skill_targets WHERE subject=?",body.subject);
      else if (body.device_id) await tx.run("DELETE FROM rh_skill_targets WHERE device_id=?",body.device_id);
      break;
    case "pilot": {
      const {subject,device_id,skill_id,version}=body;
      if (version === null) {
        await tx.run("DELETE FROM rh_skill_targets WHERE subject=? AND device_id=? AND skill_id=?",subject,device_id,skill_id);
      } else {
        await tx.run("INSERT INTO rh_skill_targets VALUES(?,?,?,?) ON CONFLICT(subject,device_id,skill_id) DO UPDATE SET version=excluded.version",subject,device_id,skill_id,version);
      }
      break;
    }
    case "catalog":
      await tx.run("INSERT INTO rh_catalog VALUES (?,?,?) ON CONFLICT(skill_id) DO UPDATE SET version=excluded.version, paused=excluded.paused", body.skill_id, body.version, Number(body.paused));
      break;
    case "role":
      await tx.run("INSERT INTO rh_roles VALUES (?,?) ON CONFLICT(role) DO UPDATE SET config=excluded.config", body.role, JSON.stringify(body.config));
      break;
    default: throw stateFailure();
  }
}

export async function changePolicy(tx, kind, body, now) {
  await apply(tx, kind, body);
  const seq = (await tx.one("SELECT seq FROM journal.rh_register WHERE id=1")).seq + 1;
  await tx.run("INSERT INTO journal.rh_changes VALUES (?,?,?,?)", seq, kind, JSON.stringify(body), now);
  await tx.run("UPDATE journal.rh_register SET seq=? WHERE id=1", seq);
  await tx.run("UPDATE rh_profile SET seq=? WHERE id=1", seq);
  return seq;
}

export function audit(tx, now, event, ref = "") {
  return tx.run("INSERT INTO journal.rh_audit SELECT COALESCE(MAX(id),0)+1, ?,?,? FROM journal.rh_audit", now, event, ref);
}

// 先核验签名身份，再在现有启动事务中升级。已升级的库缺表必须停机核对。
async function prepareSchema(tx, revision) {
  if (revision < 3) {
    await tx.run(targetDDL);
    await tx.run("UPDATE rh_profile SET revision=3 WHERE id=1");
  }
  if (revision < 4) {
    await tx.run(declinesDDL);
    await tx.run("UPDATE rh_profile SET revision=4 WHERE id=1");
    // 旧主库可能搭配更新的流水，提交前再次核对迁移后的整组表。
    requireLayout(await readLayout(tx),4);
  }
}

async function initialize(tx, options) {
  if (!tx.exists) {
    if (tx.name === "postgresql") await tx.run("CREATE SCHEMA IF NOT EXISTS journal");
    for (const stmt of [...baseDDL,...signerDDL]) await tx.run(stmt);
    const id = randomToken("instance");
    const quota = options.initialBudgetCents ?? 50_000;
    if (!Number.isSafeInteger(quota) || quota < 0 || quota > 1_000_000_000) throw new Error("试用额度无效");
    await tx.run("INSERT INTO rh_profile VALUES (1,?,?,1,2)", options.tenantId, id);
    await tx.run("INSERT INTO journal.rh_register VALUES (1,?,?,1,?,?,1)", options.tenantId, id, quota, quota);
    if (options.mode === "demo") {
      await apply(tx, "member", { subject: "alice", department: "工程组", role: "工程", device_id:"dev-001" });
      await apply(tx, "member", { subject: "bob", department: "财务组", role: "财务", device_id:"dev-002" });
    }
    const keypair = await options.loadSigning(tx,id,0);
    await prepareSchema(tx,0);
    return keypair;
  }
  // 必须先读目录，旧库缺表不能用空表替代。直接查询不存在的表还会令 psql 结束会话。
  const layout = await readLayout(tx);
  requireLayout(layout,1);
  const profile = await tx.one("SELECT * FROM rh_profile WHERE id=1");
  const ledger = await tx.one("SELECT * FROM journal.rh_register WHERE id=1");
  if (!profile || !ledger || ![1,2,3,4].includes(profile.revision) || profile.tenant !== options.tenantId ||
      profile.instance !== ledger.instance || ledger.tenant !== profile.tenant || profile.seq > ledger.seq) {
    throw stateFailure();
  }
  requireLayout(layout,profile.revision);
  if (profile.revision === 1) {
    for (const stmt of signerDDL) await tx.run(stmt);
  }
  const keypair = await options.loadSigning(tx,profile.instance,profile.revision);
  await checkDeclines(tx,layout);
  await prepareSchema(tx,profile.revision);
  const totals = await tx.one("SELECT COALESCE(SUM(COALESCE(cost,reserve)),0) AS spent FROM journal.rh_ledger");
  const changes = await tx.one("SELECT COUNT(*) AS total, COALESCE(MAX(seq),1) AS latest FROM journal.rh_changes");
  if (ledger.remaining < 0 || totals.spent + ledger.remaining !== ledger.quota ||
      changes.total !== ledger.seq - 1 || changes.latest !== ledger.seq) throw stateFailure();
  let seq = profile.seq;
  while (seq < ledger.seq) {
    const events = await tx.all("SELECT * FROM journal.rh_changes WHERE seq>? ORDER BY seq LIMIT 100", seq);
    if (!events.length) throw stateFailure();
    for (const row of events) {
      if (row.seq !== ++seq) throw stateFailure();
      await apply(tx, row.kind, JSON.parse(row.data));
    }
  }
  if (profile.seq !== seq) {
    await tx.run("UPDATE rh_profile SET seq=? WHERE id=1", seq);
    await audit(tx, Date.now(), "restore.replayed");
  }
  // 单实例重新启动后在途请求的上游结果未知，只可查单。
  await tx.run("UPDATE journal.rh_ledger SET status='needs_review' WHERE status='reserved'");
  return keypair;
}

export function openStorage(options) {
  const tx = options.postgres ? connectPostgres(options.postgres) : connectSqlite(options.database);
  let closed = false;
  async function transaction(work) {
    if (closed) throw new Error("存储已关闭");
    await tx.begin();
    try {
      const value = await work(tx);
      await tx.commit();
      return value;
    } catch (e) {
      await tx.rollback();
      throw e;
    }
  }
  const ready = transaction(db => initialize(db, options));
  let tail = ready;
  return {
    ready, name: tx.name,
    run(work) {
      const pending = tail.then(() => transaction(work));
      tail = pending.then(() => undefined, () => undefined);
      return pending;
    },
    async close() {
      if (closed) return;
      await tail.catch(() => {});
      closed = true;
      await tx.close();
    },
  };
}
