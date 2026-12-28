//! 升级、生效确认与回退（R13 / T13 / AC13A、AC13B、V2-04、V2-05）。
//!
//! 状态机遵循《技能生效协议》：
//! - 已安装：新版写入不可变目录（只读 + 摘要清单），尚未生效；
//! - 待生效：宿主签发加载请求，等待执行器回执；超时/旧回执维持待生效；
//! - 可使用：执行器确认同一请求号、版本、整包摘要与策略版本后才原子切换活动指针；
//! - 已隔离：明确拒绝、摘要不符或内容冲突。
//! 在途任务固定使用创建时锁定的版本（AC13A）；切换中断或未授权降级不得影响原版本（AC13B）。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::task_state::stable_digest64;

/// 版本状态（活动指针之外的可查询状态）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ActivationState {
    Active,
    Pending,
    Quarantined,
    Standby,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRecord {
    pub skill_id: String,
    pub version: String,
    pub digest: String,
    pub state: ActivationState,
    /// 不可变版本目录
    pub dir: PathBuf,
}

/// 一次待生效的加载请求（审批/确认绑定五项）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingActivation {
    pub request_id: String,
    pub skill_id: String,
    pub version: String,
    pub digest: String,
    pub policy_version: String,
    /// 逻辑时钟（毫秒）：超时判定由调用方传 now 决定，便于确定性测试
    pub issued_at: u64,
    pub timeout_ms: u64,
}

/// 执行器回执状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptStatus {
    Ok,
    Rejected,
    Mismatch,
    Timeout,
}

/// 执行器回执（请求号绑定）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutorReceipt {
    pub request_id: String,
    pub skill_id: String,
    pub version: String,
    pub digest: String,
    pub policy_version: String,
    pub status: ReceiptStatus,
}

/// 处理回执的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiptOutcome {
    /// 全部一致：原子切换活动指针
    Activated { skill_id: String, version: String },
    /// 超时或旧版本回执：维持待生效，旧版不冒充新版
    StillPending { reason: String },
    /// 明确不符/拒绝：隔离
    Quarantined { reason: String },
    /// 迟到/未知/重复请求：忽略
    Ignored { reason: String },
    /// 待生效期间资源摘要变化：审批作废，须重新审批（V2-05）
    ApprovalInvalidated { reason: String },
}

/// 不可变版本目录：`<skills_root>/<source>/<skill_id>/<version>`
pub fn version_dir(skills_root: &Path, source: &str, skill_id: &str, version: &str) -> Result<PathBuf, String> {
    let dir = crate::source_isolation::source_install_dir(skills_root, source, skill_id)?;
    Ok(dir.join(crate::skillpack::portable_segment(version)?))
}

/// 写入不可变版本目录并返回整包摘要（文件清单 + 内容）。
/// 已存在的目录不覆盖（不可变）；要求调用方对同版本不重复写入。
pub fn write_immutable_version(
    dir: &Path,
    files: &[(String, Vec<u8>)],
) -> Result<String, String> {
    if files.iter().any(|(rel, _)| crate::skillpack::is_dangerous_path(rel) || rel.eq_ignore_ascii_case(".manifest")) {
        return Err("非法版本文件路径".into());
    }
    if dir.exists() {
        return Err(format!("版本目录已存在（不可变）: {}", dir.display()));
    }
    fs::create_dir_all(dir).map_err(|e| format!("创建版本目录失败: {e}"))?;
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hash_input = String::new();
    for (rel, bytes) in &sorted {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建子目录失败: {e}"))?;
        }
        fs::write(&target, bytes).map_err(|e| format!("写入失败: {e}"))?;
        hash_input.push_str(rel);
        hash_input.push('\u{1}');
        hash_input.push_str(&stable_digest64(bytes).to_string());
        hash_input.push('\u{2}');
    }
    let digest = format!("ver-{:016x}", stable_digest64(hash_input.as_bytes()));
    fs::write(dir.join(".manifest"), format!("digest: {digest}\n"))
        .map_err(|e| format!("写清单失败: {e}"))?;
    // 只读化：对文件去掉写权限（不可变目录的落地约束）
    for (rel, _) in &sorted {
        let target = dir.join(rel);
        if let Ok(meta) = fs::metadata(&target) {
            let mut perms = meta.permissions();
            perms.set_readonly(true);
            let _ = fs::set_permissions(&target, perms);
        }
    }
    Ok(digest)
}

/// 复核不可变目录：重新计算内容摘要并与期望比对（损坏/被篡改检测）。
pub fn verify_immutable_version(dir: &Path, expected_digest: &str) -> Result<(), String> {
    let manifest = fs::read_to_string(dir.join(".manifest"))
        .map_err(|e| format!("缺少版本清单: {e}"))?;
    let recorded = manifest
        .lines()
        .find_map(|l| l.strip_prefix("digest: ").map(|s| s.trim().to_string()))
        .ok_or_else(|| "清单缺少摘要".to_string())?;
    if recorded != expected_digest {
        return Err(format!("清单摘要不符: {recorded} != {expected_digest}"));
    }
    // 重算目录内容摘要（含子目录）
    let mut all: Vec<(String, Vec<u8>)> = Vec::new();
    collect_files(dir, dir, &mut all)?;
    all.retain(|(rel, _)| rel != ".manifest");
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hash_input = String::new();
    for (rel, bytes) in &all {
        hash_input.push_str(rel);
        hash_input.push('\u{1}');
        hash_input.push_str(&stable_digest64(bytes).to_string());
        hash_input.push('\u{2}');
    }
    let computed = format!("ver-{:016x}", stable_digest64(hash_input.as_bytes()));
    if computed != expected_digest {
        return Err(format!("目录内容摘要不符: {computed} != {expected_digest}"));
    }
    Ok(())
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if entry.file_type().map_err(|e| e.to_string())?.is_symlink() {
            return Err("版本目录不允许链接".into());
        }
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            let bytes = fs::read(&path).map_err(|e| e.to_string())?;
            out.push((rel, bytes));
        }
    }
    Ok(())
}

/// 版本号比较：按数字段逐段比较（"1.10.0" > "1.2.0"）。
pub(crate) fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.split(['.', '-'])
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let (va, vb) = (parse(a), parse(b));
    for i in 0..va.len().max(vb.len()) {
        let x = va.get(i).copied().unwrap_or(0);
        let y = vb.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// 升级与活动指针注册表（内存态；版本目录在磁盘上不可变）。
pub struct UpgradeRegistry {
    versions: Vec<VersionRecord>,
    /// 活动指针：skill_id -> version
    active: HashMap<String, String>,
    /// 上次可信版本：skill_id -> version（回退目标）
    last_trusted: HashMap<String, String>,
    /// 待生效请求：skill_id -> PendingActivation
    pending: HashMap<String, PendingActivation>,
    /// 在途任务锁定：task_id -> (skill_id 固定为单技能维度) 版本
    pinned: HashMap<String, HashMap<String, String>>,
    /// 已处理过的请求号（迟到/重复响应判据）
    seen_requests: Vec<String>,
    /// 磁盘上当前整包摘要（V2-05 资源变化检测）
    current_digest: HashMap<String, String>,
}

impl Default for UpgradeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl UpgradeRegistry {
    pub fn new() -> Self {
        Self {
            versions: Vec::new(),
            active: HashMap::new(),
            last_trusted: HashMap::new(),
            pending: HashMap::new(),
            pinned: HashMap::new(),
            seen_requests: Vec::new(),
            current_digest: HashMap::new(),
        }
    }

    /// 登记一个已安装版本（写不可变目录后调用）。不切换活动指针。
    pub fn register_version(&mut self, record: VersionRecord) {
        if self.versions.iter().any(|v| {
            v.skill_id == record.skill_id && v.version == record.version
        }) {
            return;
        }
        self.current_digest
            .insert(record.skill_id.clone(), record.digest.clone());
        self.versions.push(record);
    }

    /// 首次启用（尚无活动版本时）：直接成为活动版本（已通过安装核对）。
    pub fn activate_first(&mut self, skill_id: &str, version: &str) -> Result<(), String> {
        if self.active.contains_key(skill_id) {
            return Err("已有活动版本，升级须走生效确认流程".into());
        }
        let rec = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == skill_id && v.version == version)
            .ok_or_else(|| format!("版本不存在: {skill_id}@{version}"))?;
        rec.state = ActivationState::Active;
        self.active.insert(skill_id.to_string(), version.to_string());
        self.last_trusted
            .insert(skill_id.to_string(), version.to_string());
        Ok(())
    }

    pub fn active_version(&self, skill_id: &str) -> Option<&str> {
        self.active.get(skill_id).map(String::as_str)
    }

    pub fn version_state(&self, skill_id: &str, version: &str) -> Option<&ActivationState> {
        self.versions
            .iter()
            .find(|v| v.skill_id == skill_id && v.version == version)
            .map(|v| &v.state)
    }

    pub fn pending(&self, skill_id: &str) -> Option<&PendingActivation> {
        self.pending.get(skill_id)
    }

    /// 签发加载请求：目标版本进入待生效。已有活动版本时保留为 last_trusted 供回退。
    /// 未授权降级：目标版本低于活动版本且 authorized=false 时拒绝（AC13B）。
    pub fn request_activation(
        &mut self,
        skill_id: &str,
        version: &str,
        request_id: &str,
        policy_version: &str,
        issued_at: u64,
        timeout_ms: u64,
        authorized: bool,
    ) -> Result<PendingActivation, String> {
        let target = self
            .versions
            .iter()
            .find(|v| v.skill_id == skill_id && v.version == version)
            .cloned()
            .ok_or_else(|| format!("版本不存在: {skill_id}@{version}"))?;
        if let Some(active) = self.active.get(skill_id) {
            if version_cmp(version, active) == std::cmp::Ordering::Less && !authorized {
                return Err(format!(
                    "未授权降级被拒绝: {skill_id} 当前 {active}，目标 {version}"
                ));
            }
        }
        // 清理同技能旧待生效（被新请求取代，旧请求号之后的回执将按迟到处理）
        self.pending.remove(skill_id);
        let pending = PendingActivation {
            request_id: request_id.to_string(),
            skill_id: skill_id.to_string(),
            version: version.to_string(),
            digest: target.digest.clone(),
            policy_version: policy_version.to_string(),
            issued_at,
            timeout_ms,
        };
        self.pending.insert(skill_id.to_string(), pending.clone());
        // 版本标记待生效（仅当它不是当前活动版本时）
        if self.active.get(skill_id).map(String::as_str) != Some(version) {
            if let Some(rec) = self
                .versions
                .iter_mut()
                .find(|v| v.skill_id == skill_id && v.version == version)
            {
                rec.state = ActivationState::Pending;
            }
        }
        Ok(pending)
    }

    /// 登记待生效期间磁盘资源摘要变化（V2-05）：令当前待生效审批作废。
    pub fn record_resource_digest_change(
        &mut self,
        skill_id: &str,
        new_digest: &str,
    ) -> Option<ReceiptOutcome> {
        let changed = self
            .current_digest
            .get(skill_id)
            .map(|d| d != new_digest)
            .unwrap_or(false);
        self.current_digest
            .insert(skill_id.to_string(), new_digest.to_string());
        if !changed {
            return None;
        }
        if let Some(p) = self.pending.get(skill_id).cloned() {
            if p.digest != new_digest {
                // 审批作废：清除待生效；目标版本回到已安装（Standby），要求重新审批
                self.pending.remove(skill_id);
                if let Some(rec) = self
                    .versions
                    .iter_mut()
                    .find(|v| v.skill_id == skill_id && v.version == p.version)
                {
                    if rec.state == ActivationState::Pending {
                        rec.state = ActivationState::Standby;
                    }
                }
                return Some(ReceiptOutcome::ApprovalInvalidated {
                    reason: format!(
                        "资源摘要已变化（{} → {}），原审批作废，须重新审批",
                        &p.digest[..p.digest.len().min(16)],
                        &new_digest[..new_digest.len().min(16)]
                    ),
                });
            }
        }
        None
    }

    /// 处理执行器回执（核心判定，V2-04 全部场景）。
    pub fn apply_receipt(&mut self, receipt: &ExecutorReceipt, now: u64) -> ReceiptOutcome {
        let Some(pending) = self.pending.get(&receipt.skill_id).cloned() else {
            return ReceiptOutcome::Ignored {
                reason: "没有待生效请求（迟到/重复/已处理）".into(),
            };
        };

        // 请求号绑定：非本次请求号一律忽略（迟到响应无效，旧版不冒充新版）
        if receipt.request_id != pending.request_id {
            return ReceiptOutcome::Ignored {
                reason: format!(
                    "请求号不匹配（期望 {}，收到 {}），按迟到响应忽略",
                    pending.request_id, receipt.request_id
                ),
            };
        }
        if self.seen_requests.contains(&receipt.request_id) {
            return ReceiptOutcome::Ignored {
                reason: "请求号已处理过，重复响应忽略".into(),
            };
        }

        // 超时：维持待生效，不得标成可用
        if receipt.status == ReceiptStatus::Timeout || now > pending.issued_at + pending.timeout_ms {
            return ReceiptOutcome::StillPending {
                reason: format!(
                    "执行器回执超时（{}ms），{skill_id} 维持待生效，可重新检查",
                    pending.timeout_ms,
                    skill_id = pending.skill_id
                ),
            };
        }

        // 明确拒绝：隔离
        if receipt.status == ReceiptStatus::Rejected {
            self.quarantine(&pending);
            return ReceiptOutcome::Quarantined {
                reason: "执行器明确拒绝装载，版本已隔离".into(),
            };
        }

        // 版本不符（如要求 V2 却回来 V1 的回执）：旧回执忽略并等待，绝不让 V1 冒充 V2
        if receipt.version != pending.version {
            return ReceiptOutcome::StillPending {
                reason: format!(
                    "收到另一版本回执（{}），期望 {}，忽略并维持待生效",
                    receipt.version, pending.version
                ),
            };
        }

        // 摘要不符 / 策略不符：明确不符 → 隔离
        if receipt.status == ReceiptStatus::Mismatch
            || receipt.digest != pending.digest
            || receipt.policy_version != pending.policy_version
        {
            let mut fields = Vec::new();
            if receipt.digest != pending.digest {
                fields.push("整包摘要");
            }
            if receipt.policy_version != pending.policy_version {
                fields.push("策略版本");
            }
            if receipt.status == ReceiptStatus::Mismatch && fields.is_empty() {
                fields.push("执行器报告内容不符");
            }
            self.quarantine(&pending);
            return ReceiptOutcome::Quarantined {
                reason: format!("回执与请求不一致（{}），版本已隔离", fields.join("、")),
            };
        }

        // 全部一致：原子切换
        self.seen_requests.push(receipt.request_id.clone());
        self.pending.remove(&pending.skill_id);

        let previous = self.active.insert(pending.skill_id.clone(), pending.version.clone());
        if let Some(prev) = &previous {
            if prev != &pending.version {
                self.last_trusted
                    .insert(pending.skill_id.clone(), prev.clone());
                if let Some(rec) = self
                    .versions
                    .iter_mut()
                    .find(|v| v.skill_id == pending.skill_id && &v.version == prev)
                {
                    rec.state = ActivationState::Standby;
                }
            }
        } else {
            self.last_trusted
                .insert(pending.skill_id.clone(), pending.version.clone());
        }
        if let Some(rec) = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == pending.skill_id && v.version == pending.version)
        {
            rec.state = ActivationState::Active;
        }
        self.current_digest
            .insert(pending.skill_id.clone(), pending.digest.clone());

        ReceiptOutcome::Activated {
            skill_id: pending.skill_id,
            version: pending.version,
        }
    }

    fn quarantine(&mut self, pending: &PendingActivation) {
        self.pending.remove(&pending.skill_id);
        if let Some(rec) = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == pending.skill_id && v.version == pending.version)
        {
            rec.state = ActivationState::Quarantined;
        }
    }

    /// 切换前中断：取消待生效请求，原活动版本保持可用（AC13B）。
    pub fn interrupt_switch(&mut self, skill_id: &str) -> Option<ReceiptOutcome> {
        let pending = self.pending.remove(skill_id)?;
        if let Some(rec) = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == skill_id && v.version == pending.version)
        {
            if rec.state == ActivationState::Pending {
                rec.state = ActivationState::Standby;
            }
        }
        Some(ReceiptOutcome::StillPending {
            reason: "切换前中断：待生效已取消，原活动版本继续可用".into(),
        })
    }

    /// 回退到上次可信版本；须显式授权（回退亦属降级）。
    pub fn rollback(&mut self, skill_id: &str, authorized: bool) -> Result<String, String> {
        if !authorized {
            return Err("未授权回退被拒绝".into());
        }
        let trusted = self
            .last_trusted
            .get(skill_id)
            .cloned()
            .ok_or_else(|| "没有可回退的上次可信版本".to_string())?;
        if self.active.get(skill_id).map(String::as_str) == Some(trusted.as_str()) {
            return Err("当前已是上次可信版本".into());
        }
        // 回退前先复核不可变目录完好（旧资源未被混入/损坏）
        if let Some(rec) = self
            .versions
            .iter()
            .find(|v| v.skill_id == skill_id && v.version == trusted)
        {
            if rec.dir.exists() {
                verify_immutable_version(&rec.dir, &rec.digest)
                    .map_err(|e| format!("回退目标版本复核失败: {e}"))?;
            }
        }
        let current = self
            .active
            .insert(skill_id.to_string(), trusted.clone())
            .ok_or_else(|| "当前没有活动版本".to_string())?;
        if let Some(rec) = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == skill_id && v.version == current)
        {
            rec.state = ActivationState::Standby;
        }
        if let Some(rec) = self
            .versions
            .iter_mut()
            .find(|v| v.skill_id == skill_id && v.version == trusted)
        {
            rec.state = ActivationState::Active;
        }
        Ok(trusted)
    }

    /// 新任务开始：按当前活动版本锁定（在途任务此后不受升级影响，AC13A）。
    pub fn pin_task(&mut self, task_id: &str, skill_id: &str) -> Result<String, String> {
        let active = self
            .active_version(skill_id)
            .ok_or_else(|| format!("技能无活动版本: {skill_id}"))?
            .to_string();
        self.pinned
            .entry(task_id.to_string())
            .or_default()
            .insert(skill_id.to_string(), active.clone());
        Ok(active)
    }

    /// 任务执行时的生效版本：在途任务锁旧版，新任务用已确认版本（AC13A）。
    pub fn resolve_for_task(&self, task_id: &str, skill_id: &str) -> Result<String, String> {
        if let Some(pinned) = self
            .pinned
            .get(task_id)
            .and_then(|m| m.get(skill_id))
        {
            return Ok(pinned.clone());
        }
        self.active_version(skill_id)
            .map(String::from)
            .ok_or_else(|| format!("技能无可用版本: {skill_id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_version_must_be_a_single_portable_segment() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["", ".", "..", "AUX", "a:b", "b?", "a/b", "a.", "a ", "a\u{1}"] {
            assert!(version_dir(root.path(), "personal", "id", bad).is_err());
            assert!(version_dir(root.path(), "personal", bad, "v1").is_err());
        }
    }

    fn files_v1() -> Vec<(String, Vec<u8>)> {
        vec![
            ("SKILL.md".into(), b"name: \xe9\xa1\xb9\xe7\x9b\xae\xe5\x91\xa8\xe6\x8a\xa5\nversion: 1.0.0\n".to_vec()),
            ("assets/master.xlsx".into(), b"V1 template".to_vec()),
        ]
    }

    fn files_v2() -> Vec<(String, Vec<u8>)> {
        vec![
            ("SKILL.md".into(), b"name: \xe9\xa1\xb9\xe7\x9b\xae\xe5\x91\xa8\xe6\x8a\xa5\nversion: 2.0.0\n".to_vec()),
            ("assets/master.xlsx".into(), b"V2 template".to_vec()),
        ]
    }

    /// 构造带磁盘版本目录的注册表（v1 已激活）
    fn registry_with_v1() -> (tempfile::TempDir, UpgradeRegistry, PathBuf, String) {
        let root = tempfile::tempdir().unwrap();
        let skills_root = root.path().join("skills");
        let d1 = version_dir(&skills_root, "builtin", "s-weekly", "1.0.0").unwrap();
        let digest1 = write_immutable_version(&d1, &files_v1()).unwrap();
        let mut reg = UpgradeRegistry::new();
        reg.register_version(VersionRecord {
            skill_id: "s-weekly".into(),
            version: "1.0.0".into(),
            digest: digest1.clone(),
            state: ActivationState::Standby,
            dir: d1,
        });
        reg.activate_first("s-weekly", "1.0.0").unwrap();
        (root, reg, skills_root, digest1)
    }

    fn install_v2(reg: &mut UpgradeRegistry, skills_root: &Path) -> (String, String) {
        let d2 = version_dir(skills_root, "builtin", "s-weekly", "2.0.0").unwrap();
        let digest2 = write_immutable_version(&d2, &files_v2()).unwrap();
        reg.register_version(VersionRecord {
            skill_id: "s-weekly".into(),
            version: "2.0.0".into(),
            digest: digest2.clone(),
            state: ActivationState::Standby,
            dir: d2,
        });
        (digest2, "2.0.0".to_string())
    }

    fn receipt_ok(
        request_id: &str,
        version: &str,
        digest: &str,
        policy: &str,
    ) -> ExecutorReceipt {
        ExecutorReceipt {
            request_id: request_id.into(),
            skill_id: "s-weekly".into(),
            version: version.into(),
            digest: digest.into(),
            policy_version: policy.into(),
            status: ReceiptStatus::Ok,
        }
    }

    #[test]
    fn ac13a_运行旧版后安装新版_回执确认后切换且旧版在途任务锁旧版() {
        let (root, mut reg, skills_root, digest1) = registry_with_v1();
        // 在途任务 A 在旧版上运行
        let pinned_a = reg.pin_task("t-inflight", "s-weekly").unwrap();
        assert_eq!(pinned_a, "1.0.0");

        // 安装新版（不可变目录）→ 待生效
        let (digest2, _) = install_v2(&mut reg, &skills_root);
        let pending = reg
            .request_activation("s-weekly", "2.0.0", "req-1", "policy-7", 1_000, 5_000, false)
            .unwrap();
        assert_eq!(pending.digest, digest2);
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"), "回执确认前新版不生效");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Pending));

        // 执行器回执一致 → 切换
        let outcome = reg.apply_receipt(&receipt_ok("req-1", "2.0.0", &digest2, "policy-7"), 2_000);
        assert_eq!(
            outcome,
            ReceiptOutcome::Activated { skill_id: "s-weekly".into(), version: "2.0.0".into() }
        );
        assert_eq!(reg.active_version("s-weekly"), Some("2.0.0"));
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Active));
        assert_eq!(reg.version_state("s-weekly", "1.0.0"), Some(&ActivationState::Standby));

        // 在途任务 A 锁旧版，不受升级影响
        assert_eq!(reg.resolve_for_task("t-inflight", "s-weekly").unwrap(), "1.0.0");
        // 新任务用已确认的新版
        let pinned_b = reg.pin_task("t-new", "s-weekly").unwrap();
        assert_eq!(pinned_b, "2.0.0");
        assert_eq!(reg.resolve_for_task("t-new", "s-weekly").unwrap(), "2.0.0");

        // 旧版目录完好（旧资源未混入新版）
        verify_immutable_version(&skills_root.join("builtin/s-weekly/1.0.0"), &digest1).unwrap();
        verify_immutable_version(&skills_root.join("builtin/s-weekly/2.0.0"), &digest2).unwrap();
        let _ = root;
    }

    #[test]
    fn ac13b_切换前中断原版本可用且旧资源不混入新版() {
        let (_root, mut reg, skills_root, digest1) = registry_with_v1();
        let (digest2, _) = install_v2(&mut reg, &skills_root);
        reg.request_activation("s-weekly", "2.0.0", "req-2", "policy-7", 1_000, 5_000, false)
            .unwrap();

        // 中断：待生效取消
        let outcome = reg.interrupt_switch("s-weekly").unwrap();
        assert!(matches!(outcome, ReceiptOutcome::StillPending { .. }));

        // 原版本仍可用
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
        assert_eq!(reg.resolve_for_task("t-any", "s-weekly").unwrap(), "1.0.0");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Standby));
        // 迟到的成功回执（中断后的请求号）无效
        let late = reg.apply_receipt(&receipt_ok("req-2", "2.0.0", &digest2, "policy-7"), 2_000);
        assert!(matches!(late, ReceiptOutcome::Ignored { .. }), "实际: {late:?}");
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));

        // 旧版目录内容未被改动（旧资源不混入）
        verify_immutable_version(&skills_root.join("builtin/s-weekly/1.0.0"), &digest1).unwrap();
        let old_content = fs::read_to_string(skills_root.join("builtin/s-weekly/1.0.0/assets/master.xlsx")).unwrap();
        assert_eq!(old_content, "V1 template");
    }

    #[test]
    fn ac13b_无授权降级被拒绝且版本状态不变() {
        let (_root, mut reg, skills_root, _) = registry_with_v1();
        let (digest2, _) = install_v2(&mut reg, &skills_root);
        reg.request_activation("s-weekly", "2.0.0", "req-3", "policy-7", 1_000, 5_000, false)
            .unwrap();
        reg.apply_receipt(&receipt_ok("req-3", "2.0.0", &digest2, "policy-7"), 2_000);
        assert_eq!(reg.active_version("s-weekly"), Some("2.0.0"));

        // 未授权降级到 1.0.0：拒绝
        let err = reg
            .request_activation("s-weekly", "1.0.0", "req-4", "policy-7", 3_000, 5_000, false)
            .unwrap_err();
        assert!(err.contains("未授权降级"), "实际: {err}");
        assert_eq!(reg.active_version("s-weekly"), Some("2.0.0"));
        assert!(reg.pending("s-weekly").is_none());

        // 授权回退到上次可信版本（1.0.0）
        let restored = reg.rollback("s-weekly", true).unwrap();
        assert_eq!(restored, "1.0.0");
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
        assert_eq!(reg.version_state("s-weekly", "1.0.0"), Some(&ActivationState::Active));
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Standby));
    }

    #[test]
    fn v2_04_同名旧版回执_错误摘要_超时_明确拒绝_过期成功回执() {
        let (_root, mut reg, skills_root, digest1) = registry_with_v1();
        let (digest2, _) = install_v2(&mut reg, &skills_root);

        // 1) 过期请求的成功回执（旧请求号）
        reg.request_activation("s-weekly", "2.0.0", "req-A", "policy-7", 1_000, 5_000, false)
            .unwrap();
        let expired_ok = reg.apply_receipt(&receipt_ok("req-OLD", "2.0.0", &digest2, "policy-7"), 2_000);
        assert!(matches!(expired_ok, ReceiptOutcome::Ignored { .. }));
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
        assert!(matches!(reg.pending("s-weekly"), Some(p) if p.request_id == "req-A"), "待生效维持");

        // 2) 同名 V1 回执（版本不符）：忽略并等待，不得把 V1 标成 V2
        let same_name_v1 = reg.apply_receipt(&receipt_ok("req-A", "1.0.0", &digest1, "policy-7"), 2_500);
        assert!(matches!(same_name_v1, ReceiptOutcome::StillPending { .. }), "实际: {same_name_v1:?}");
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Pending));

        // 3) 错误摘要：隔离
        let bad_digest = reg.apply_receipt(&receipt_ok("req-A", "2.0.0", "ver-篡改", "policy-7"), 2_600);
        assert!(matches!(bad_digest, ReceiptOutcome::Quarantined { .. }), "实际: {bad_digest:?}");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Quarantined));
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"), "原版本保持可用");

        // 4) 超时：维持待生效
        reg.request_activation("s-weekly", "2.0.0", "req-B", "policy-7", 1_000, 5_000, false)
            .unwrap();
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Pending));
        let timeout = reg.apply_receipt(
            &ExecutorReceipt {
                request_id: "req-B".into(),
                skill_id: "s-weekly".into(),
                version: "2.0.0".into(),
                digest: digest2.clone(),
                policy_version: "policy-7".into(),
                status: ReceiptStatus::Timeout,
            },
            2_000,
        );
        assert!(matches!(timeout, ReceiptOutcome::StillPending { .. }), "实际: {timeout:?}");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Pending));
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));

        // 4b) 实际时钟超过超时窗口的成功回执：按超时处理，维持待生效
        let past_deadline = reg.apply_receipt(&receipt_ok("req-B", "2.0.0", &digest2, "policy-7"), 99_000);
        assert!(matches!(past_deadline, ReceiptOutcome::StillPending { .. }), "实际: {past_deadline:?}");

        // 5) 明确拒绝：隔离
        reg.request_activation("s-weekly", "2.0.0", "req-C", "policy-7", 1_000, 5_000, false)
            .unwrap();
        let rejected = reg.apply_receipt(
            &ExecutorReceipt {
                request_id: "req-C".into(),
                skill_id: "s-weekly".into(),
                version: "2.0.0".into(),
                digest: digest2.clone(),
                policy_version: "policy-7".into(),
                status: ReceiptStatus::Rejected,
            },
            2_000,
        );
        assert!(matches!(rejected, ReceiptOutcome::Quarantined { .. }), "实际: {rejected:?}");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Quarantined));
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
    }

    #[test]
    fn v2_05_待生效期间资源摘要变化使审批作废须重新审批() {
        let (_root, mut reg, skills_root, _) = registry_with_v1();
        let (digest2, _) = install_v2(&mut reg, &skills_root);
        reg.request_activation("s-weekly", "2.0.0", "req-5", "policy-7", 1_000, 5_000, false)
            .unwrap();

        // 只替换母版资源（主文档不变）→ 摘要变化
        let mut changed = files_v2();
        changed[1].1 = b"V2 template MODIFIED".to_vec();
        let dig_new = {
            let d = version_dir(&skills_root, "builtin", "s-weekly", "2.0.1").unwrap();
            write_immutable_version(&d, &changed).unwrap()
        };
        let outcome = reg.record_resource_digest_change("s-weekly", &dig_new).unwrap();
        assert!(matches!(outcome, ReceiptOutcome::ApprovalInvalidated { .. }), "实际: {outcome:?}");
        assert!(reg.pending("s-weekly").is_none(), "原审批作废");
        assert_eq!(reg.version_state("s-weekly", "2.0.0"), Some(&ActivationState::Standby));

        // 旧请求号的回执（即使内容一致）也无效：须重新审批
        let stale = reg.apply_receipt(&receipt_ok("req-5", "2.0.0", &digest2, "policy-7"), 2_000);
        assert!(matches!(stale, ReceiptOutcome::Ignored { .. }), "实际: {stale:?}");
        assert_eq!(reg.active_version("s-weekly"), Some("1.0.0"));
    }

    #[test]
    fn 不可变目录重复写入被拒绝且篡改可检测() {
        let root = tempfile::tempdir().unwrap();
        let d = version_dir(root.path(), "builtin", "s-x", "1.0.0").unwrap();
        let digest = write_immutable_version(&d, &files_v1()).unwrap();
        // 同目录重复写入：拒绝（不可变）
        assert!(write_immutable_version(&d, &files_v1()).is_err());
        verify_immutable_version(&d, &digest).unwrap();
        // 篡改一个字节（先恢复写权限模拟外部改动）→ 复核失败
        let target = d.join("assets/master.xlsx");
        let mut perms = fs::metadata(&target).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&target, perms).unwrap();
        fs::write(&target, b"V1 templatX").unwrap();
        assert!(verify_immutable_version(&d, &digest).is_err());
    }
}
