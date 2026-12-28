import { check, identifier, validateInference } from "./contract.mjs";
import { audit } from "./database.mjs";
import { fingerprint } from "./access.mjs";

// 本机试用额度，以虚拟分为单位。它不对应任何第三方付款。
const price = { reserve: 100, price_version: "trial-flat-v1" };

function receipt(row) {
  const {request_id, payload_digest, model, status, cost, reserve, ts, price_version, usage_data} = row;
  return {request_id, payload_digest, model, status, cost_cents:cost, reserved_cents:reserve, ts,
    price_version, usage:usage_data ? JSON.parse(usage_data) : null};
}

export async function query(tx, id, subject) {
  const row = await tx.one("SELECT * FROM journal.rh_ledger WHERE request_id=? AND subject=?", identifier(id), subject);
  check(row, 404, "未找到该请求");
  return receipt(row);
}

export async function resolvePending(tx, body, now) {
  const id = identifier(body.request_id);
  const evidence = identifier(body.evidence_id);
  const cost = body.settled_cents;
  const row = await tx.one("SELECT * FROM journal.rh_ledger WHERE request_id=?", id);
  check(row, 404, "未找到该请求");
  check(row.payload_digest === body.payload_digest, 409, "请核对原请求摘要");
  check(Number.isSafeInteger(cost) && cost >= 0 && cost <= row.reserve, 400, "结算额须在预占范围内");
  if (row.status === "settled" && row.cost === cost && row.evidence === evidence) return receipt(row);
  check(row.status === "needs_review", 409, "该请求还在执行或已经结算");
  await tx.run("UPDATE journal.rh_ledger SET status='settled',cost=?,evidence=? WHERE request_id=?", cost, evidence, id);
  await tx.run("UPDATE journal.rh_register SET remaining=remaining+? WHERE id=1", row.reserve - cost);
  await audit(tx, now, "admin.resolve", fingerprint(id));
  return receipt({ ...row, status:"settled", cost });
}

export function createBilling({ db, access, mode, upstream, now, timeoutMs }) {
  const running = new Map();
  let calls = 0;

  async function reserve(tx, token, body) {
    const session = await access.authorize(tx, token);
    check(body.tenant_id === undefined || body.tenant_id === session.tenant_id, 403, "不允许跨企业请求");
    check(body.claimed_tenant === undefined || body.claimed_tenant === session.tenant_id, 403, "不允许跨企业请求");
    const register = await tx.one("SELECT * FROM journal.rh_register WHERE id=1");
    check(register.online, 503, "新请求已冻结，仍可查单");
    const request = await validateInference(body, session, mode);
    const { request_id, model, payload_digest } = request;
    const prior = await tx.one("SELECT * FROM journal.rh_ledger WHERE request_id=?", request_id);
    if (prior) {
      check(prior.subject === session.subject && prior.payload_digest === payload_digest, 409, "请求号已用于其他请求");
      return { request, prior };
    }
    check(upstream, 503, "未连接获准的本机模型");
    check(register.remaining >= price.reserve, 402, "试用额度不足");
    await tx.run("UPDATE journal.rh_register SET remaining=remaining-? WHERE id=1", price.reserve);
    await tx.run("INSERT INTO journal.rh_ledger (request_id,subject,model,payload_digest,status,reserve,price_version,ts) VALUES (?,?,?,?,'reserved',?,?,?)",
      request_id, session.subject, model, payload_digest, price.reserve, price.price_version, now());
    await audit(tx, now(), "gateway.reserved", fingerprint(request_id));
    return { request };
  }

  async function run(request) {
    let result;
    const { request_id, model, summary } = request;
    const signal = AbortSignal.timeout(timeoutMs);
    try {
      calls++;
      const response = await upstream({ model, approvedSummary:summary, signal });
      signal.throwIfAborted();
      if (typeof response.output === "string" && response.output.trim() && response.output.length <= 4096) {
        result = { model, output:response.output, usage:response.usage ?? {} };
      }
    } catch {
      // 超时、协议错误和重定向均无法证明上游没有执行。原始错误和正文不得进入日志。
    }
    await db.run(async tx => {
      if (result) {
        await tx.run("UPDATE journal.rh_ledger SET status='settled',cost=reserve,usage_data=? WHERE request_id=? AND status='reserved'",
          JSON.stringify(result.usage), request_id);
      } else {
        await tx.run("UPDATE journal.rh_ledger SET status='needs_review' WHERE request_id=? AND status='reserved'", request_id);
      }
      await audit(tx, now(), result ? "gateway.settled" : "gateway.needs_review", fingerprint(request_id));
    });
    return result;
  }

  async function infer(token, body) {
    const { request, prior } = await db.run(tx => reserve(tx, token, body));
    const id = request.request_id;
    let result;
    if (!prior) {
      const task = run(request).finally(() => running.delete(id));
      running.set(id, task);
      result = await task;
    } else if (prior.status === "reserved") {
      // 同号并发只等待已提交的请求，不发第二个上游调用。
      await running.get(id);
    }
    return db.run(async tx => {
      // 在途撤权仍须先对账，禁止将模型输出返回已失权的设备。
      const session = await access.authorize(tx, token);
      const row = await query(tx, id, session.subject);
      return { ...row, reused:Boolean(prior), result:result ?? null };
    });
  }

  return { infer, calls: () => calls };
}
