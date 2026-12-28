//! 预算与未决计费（R34 / T34 / AC34A、AC34B、V2-16）。
//!
//! 按请求号预占、结算、查单：同号同载荷幂等（上游调用与结算各一次），同号异载荷拒绝。
//! 超额零上游请求；计费回执未知保留未决项且不重复扣款（先查单再结算）。
//! 额度库/价格状态不可核时冻结新付费请求，保留对账；不影响本机规则（本模块不触碰规则功能）。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingStatus {
    /// 已预占，等待上游
    Pending,
    /// 已结算
    Settled,
    /// 上游结果未知：保留未决
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BillingRecord {
    pub request_id: String,
    pub tenant_id: String,
    /// 请求载荷摘要（同号异载荷判据）
    pub payload_digest: String,
    pub reserved_cents: i64,
    pub settled_cents: Option<i64>,
    pub status: BillingStatus,
    pub upstream_called: bool,
}

/// 企业预算台账。
#[derive(Debug, Clone)]
pub struct BudgetLedger {
    pub tenant_id: String,
    /// 可用余额（分）
    pub balance_cents: i64,
    /// 预占中金额（分）
    pub reserved_cents: i64,
    /// 额度库/价格状态是否可核；false 时冻结新付费请求
    pub store_available: bool,
    /// 上游调用次数
    pub upstream_calls: u32,
    /// 结算次数
    pub settlements: u32,
    pub records: Vec<BillingRecord>,
}

impl BudgetLedger {
    pub fn new(tenant_id: &str, balance_cents: i64) -> Self {
        Self {
            tenant_id: tenant_id.to_string(),
            balance_cents,
            reserved_cents: 0,
            store_available: true,
            upstream_calls: 0,
            settlements: 0,
            records: Vec::new(),
        }
    }

    pub fn query(&self, request_id: &str) -> Option<&BillingRecord> {
        self.records.iter().find(|r| r.request_id == request_id)
    }

    /// 未决项（Unknown/Pending）的请求号列表（换会话查单用）。
    pub fn pending_unknown(&self) -> Vec<String> {
        self.records
            .iter()
            .filter(|r| r.status != BillingStatus::Settled)
            .map(|r| r.request_id.clone())
            .collect()
    }

    /// 发起付费请求：校验额度库可用 → 同号判重 → 超额拒绝 → 预占 → 上游调用 → 结算/未决。
    /// `outcome_known=false` 模拟上游结果未知（回执丢失）。
    pub fn reserve_and_call(
        &mut self,
        request_id: &str,
        payload_digest: &str,
        cost_cents: i64,
        outcome_known: bool,
    ) -> Result<BillingRecord, String> {
        // 1) 额度/价格状态不可核 → 冻结新付费，保留对账
        if !self.store_available {
            return Err("额度库/价格状态不可核：冻结新付费请求，保留对账".into());
        }

        // 2) 同号判重：同载荷幂等返回；异载荷拒绝
        if let Some(existing) = self.query(request_id).cloned() {
            if existing.payload_digest != payload_digest {
                return Err(format!("同号异载荷拒绝：请求号 {request_id} 已绑定不同载荷"));
            }
            return Ok(existing);
        }

        // 3) 超额：零上游请求
        if cost_cents <= 0 {
            return Err("费用无效".into());
        }
        if self.balance_cents < cost_cents {
            return Err(format!(
                "超额：余额 {} 分 < 费用 {cost_cents} 分，零上游请求",
                self.balance_cents
            ));
        }

        // 4) 预占
        self.balance_cents -= cost_cents;
        self.reserved_cents += cost_cents;

        // 5) 上游调用（已受理）
        self.upstream_calls += 1;
        let mut record = BillingRecord {
            request_id: request_id.to_string(),
            tenant_id: self.tenant_id.clone(),
            payload_digest: payload_digest.to_string(),
            reserved_cents: cost_cents,
            settled_cents: None,
            status: BillingStatus::Pending,
            upstream_called: true,
        };

        // 6) 结果已知 → 结算；未知 → 保留未决（不重复扣款）
        if outcome_known {
            self.settle_record(&mut record, cost_cents);
        } else {
            record.status = BillingStatus::Unknown;
        }
        self.records.push(record.clone());
        Ok(record)
    }

    fn settle_record(&mut self, record: &mut BillingRecord, actual_cents: i64) {
        // 退还预占，按实际金额扣减（差额退回或补扣）
        self.reserved_cents -= record.reserved_cents;
        let adjustment = record.reserved_cents - actual_cents;
        self.balance_cents += adjustment;
        record.settled_cents = Some(actual_cents);
        record.status = BillingStatus::Settled;
        self.settlements += 1;
    }

    /// 查单并确认结算（换会话重查同号）：同号异载荷拒绝；已结算幂等不重复扣款。
    pub fn resolve(
        &mut self,
        request_id: &str,
        payload_digest: &str,
        actual_cents: i64,
    ) -> Result<BillingRecord, String> {
        let Some(idx) = self.records.iter().position(|r| r.request_id == request_id) else {
            return Err(format!("未找到请求记录: {request_id}"));
        };
        if self.records[idx].payload_digest != payload_digest {
            return Err("同号异载荷拒绝：查单载荷与预占不一致".into());
        }
        if self.records[idx].status == BillingStatus::Settled {
            return Ok(self.records[idx].clone());
        }
        // 结算：预占转为实际
        let mut record = self.records[idx].clone();
        self.settle_record(&mut record, actual_cents);
        self.records[idx] = record.clone();
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac34a_同号并发同载荷幂等_丢回执后换会话查询_上游与结算各一次_同号异载荷拒绝() {
        let mut ledger = BudgetLedger::new("tenant-a", 10_000);

        // 同号并发同载荷：两次调用（第一次结果已知，第二次重复）
        let r1 = ledger.reserve_and_call("req-1", "pl-1", 1_000, true).unwrap();
        let r2 = ledger.reserve_and_call("req-1", "pl-1", 1_000, true).unwrap();
        assert_eq!(r1, r2, "同号同载荷返回同一记录");
        assert_eq!(ledger.upstream_calls, 1, "上游仅调用一次");
        assert_eq!(ledger.settlements, 1, "结算仅一次");
        assert_eq!(r1.status, BillingStatus::Settled);
        assert_eq!(r1.settled_cents, Some(1_000));
        assert_eq!(ledger.balance_cents, 9_000);

        // 丢回执：上游结果未知，保留未决项
        let unknown = ledger.reserve_and_call("req-2", "pl-2", 2_000, false).unwrap();
        assert_eq!(unknown.status, BillingStatus::Unknown);
        assert_eq!(ledger.upstream_calls, 2);
        assert_eq!(ledger.settlements, 1, "未决尚未结算");
        assert!(ledger.pending_unknown().contains(&"req-2".to_string()));

        // 换会话查单（同一台账）：同号同载荷查到未决记录
        let found = ledger.query("req-2").cloned().unwrap();
        assert_eq!(found.status, BillingStatus::Unknown);
        // 查单并结算：仅结算一次
        let settled = ledger.resolve("req-2", "pl-2", 2_000).unwrap();
        assert_eq!(settled.status, BillingStatus::Settled);
        assert_eq!(ledger.settlements, 2, "两次请求各结算一次");
        assert_eq!(ledger.upstream_calls, 2, "两次请求各上游调用一次");
        // 再次解析同号：幂等，不重复结算
        let again = ledger.resolve("req-2", "pl-2", 2_000).unwrap();
        assert_eq!(again, settled);
        assert_eq!(ledger.settlements, 2);

        // 同号异载荷拒绝
        let err = ledger.reserve_and_call("req-1", "pl-OTHER", 1_000, true).unwrap_err();
        assert!(err.contains("同号异载荷"), "实际: {err}");
        let err2 = ledger.resolve("req-1", "pl-OTHER", 1_000).unwrap_err();
        assert!(err2.contains("同号异载荷"), "实际: {err2}");
        // 异载荷请求未产生新的上游调用
        assert_eq!(ledger.upstream_calls, 2);
    }

    #[test]
    fn ac34b_超额零上游请求_计费回执未知不重复扣款() {
        let mut ledger = BudgetLedger::new("tenant-a", 500);

        // 超额：余额 500 < 费用 1000 → 拒绝，零上游请求，无预占
        let err = ledger.reserve_and_call("req-over", "pl-x", 1_000, true).unwrap_err();
        assert!(err.contains("超额"), "实际: {err}");
        assert_eq!(ledger.upstream_calls, 0, "超额零上游请求");
        assert_eq!(ledger.reserved_cents, 0);
        assert_eq!(ledger.balance_cents, 500);
        assert!(ledger.query("req-over").is_none());

        // 未超额的请求但回执未知
        let rec = ledger.reserve_and_call("req-u", "pl-u", 300, false).unwrap();
        assert_eq!(rec.status, BillingStatus::Unknown);
        assert_eq!(ledger.upstream_calls, 1);
        assert_eq!(ledger.settlements, 0);
        assert_eq!(ledger.reserved_cents, 300);
        assert_eq!(ledger.balance_cents, 200);

        // 重复发起同号同载荷（模拟重试）→ 不重复上游、不再扣款
        let dup = ledger.reserve_and_call("req-u", "pl-u", 300, true).unwrap();
        assert_eq!(dup.status, BillingStatus::Unknown, "仍是未决，不重复执行");
        assert_eq!(ledger.upstream_calls, 1);
        assert_eq!(ledger.balance_cents, 200, "未重复扣款");
        assert_eq!(ledger.reserved_cents, 300);

        // 查单确认后结算一次
        let settled = ledger.resolve("req-u", "pl-u", 300).unwrap();
        assert_eq!(settled.status, BillingStatus::Settled);
        assert_eq!(ledger.settlements, 1);
        assert_eq!(ledger.reserved_cents, 0);
        assert_eq!(ledger.balance_cents, 200, "结算后净扣 300");
        // 再次解析不重复扣款
        ledger.resolve("req-u", "pl-u", 300).unwrap();
        assert_eq!(ledger.settlements, 1);
        assert_eq!(ledger.balance_cents, 200);
    }

    #[test]
    fn v2_16_额度库停机冻结新付费保留未决_恢复后查单结算_同号异载荷拒绝() {
        let mut ledger = BudgetLedger::new("tenant-a", 10_000);
        // 先产生一笔未决
        ledger.reserve_and_call("req-a", "pl-a", 1_000, false).unwrap();
        assert_eq!(ledger.upstream_calls, 1);
        assert_eq!(ledger.settlements, 0);

        // 模拟额度库停机：冻结新付费请求，不影响已有未决项
        ledger.store_available = false;
        let err = ledger.reserve_and_call("req-b", "pl-b", 500, true).unwrap_err();
        assert!(err.contains("冻结新付费"), "实际: {err}");
        assert_eq!(ledger.upstream_calls, 1, "停机期间零新上游调用");
        assert_eq!(ledger.pending_unknown(), vec!["req-a".to_string()], "未决项保留");

        // 恢复：换会话重查同号（先从 pending_unknown 找到再查单）
        ledger.store_available = true;
        let pending = ledger.pending_unknown();
        assert_eq!(pending, vec!["req-a".to_string()]);
        // 重查同号后结算：上游与结算各一次
        let resolved = ledger.resolve("req-a", "pl-a", 1_000).unwrap();
        assert_eq!(resolved.status, BillingStatus::Settled);
        assert_eq!(ledger.upstream_calls, 1);
        assert_eq!(ledger.settlements, 1);

        // 另试同号不同载荷：拒绝
        let err = ledger.reserve_and_call("req-a", "pl-DIFFERENT", 1_000, true).unwrap_err();
        assert!(err.contains("同号异载荷"), "实际: {err}");
        assert_eq!(ledger.upstream_calls, 1, "未新增上游调用");
        assert_eq!(ledger.settlements, 1, "未新增结算");

        // 已结算请求重复查询/重复发起：幂等
        let again = ledger.reserve_and_call("req-a", "pl-a", 1_000, true).unwrap();
        assert_eq!(again.status, BillingStatus::Settled);
        assert_eq!(ledger.upstream_calls, 1);
        assert_eq!(ledger.settlements, 1);
    }
}
