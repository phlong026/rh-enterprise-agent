//! 共用发布接口与格式定稿（T28a / T28b；AC28A、AC28B、V2-11、V2-15）。
//!
//! 一次性确认后的另存发布：校验原件/草稿/授权/目标，无覆盖、同卷临时文件原子换名。
//! 发布后回执前崩溃：重启按目标摘要核对，只补回执、不重复写。
//! 本机回执绑定任务、版本与目标文件摘要，可离线复核（V2-15）。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::crypto::sha256_hex;

/// 内容摘要（真实 SHA-256；跨平台一致、抗碰撞）。
pub fn content_digest(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(bytes))
}

fn file_digest(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取失败 {}: {e}", path.display()))?;
    Ok(content_digest(&bytes))
}

/// 发布请求（一次确认后的定稿意图）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishRequest {
    pub request_id: String,
    pub task_id: String,
    pub version: String,
    /// "xlsx" | "pptx" | "docx"
    pub format: String,
    /// 原件路径（只读，不得被覆盖）
    pub source_path: PathBuf,
    /// 原件在审批时的摘要（防改原件）
    pub expected_source_digest: String,
    /// 草稿内容与草稿摘要（防改草稿）
    pub draft_bytes: Vec<u8>,
    pub draft_digest: String,
    /// 目标新文件（必须不同于原件，且不得已存在）
    pub target_path: PathBuf,
    pub now: u64,
    pub expires_at: u64,
    /// 当前授权是否仍有效（撤权后拒绝）
    pub grant_valid: bool,
}

/// 发布环境（测试注入用）。
#[derive(Debug, Clone, Default)]
pub struct PublishEnv {
    /// 模拟磁盘满：临时文件写入失败
    pub disk_full: bool,
    /// 模拟发布成功但回执写入前强退
    pub crash_before_receipt: bool,
}

/// 本机回执：可离线复核（绑定任务、版本、目标路径与文件摘要）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct PublishReceipt {
    pub receipt_id: String,
    pub request_id: String,
    pub task_id: String,
    pub version: String,
    pub format: String,
    pub target_path: String,
    pub published_digest: String,
    pub source_digest: String,
}

/// 回执账本（按请求号幂等，防双击重复发布）。
#[derive(Debug, Default, Clone)]
pub struct PublishLedger {
    pub receipts: Vec<PublishReceipt>,
}

impl PublishLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn find(&self, request_id: &str) -> Option<&PublishReceipt> {
        self.receipts.iter().find(|r| r.request_id == request_id)
    }
}

fn make_receipt(req: &PublishRequest) -> PublishReceipt {
    let digest_input = format!(
        "{}|{}|{}|{}|{}",
        req.request_id,
        req.task_id,
        req.version,
        req.target_path.display(),
        req.draft_digest
    );
    let rid = format!("pub-{}", &sha256_hex(digest_input.as_bytes())[..32]);
    PublishReceipt {
        receipt_id: rid,
        request_id: req.request_id.clone(),
        task_id: req.task_id.clone(),
        version: req.version.clone(),
        format: req.format.clone(),
        target_path: req.target_path.display().to_string(),
        published_digest: req.draft_digest.clone(),
        source_digest: req.expected_source_digest.clone(),
    }
}

/// 发布前静态校验（不含磁盘状态）：返回 Err 原因。
fn validate_request(req: &PublishRequest) -> Result<(), String> {
    if !req.grant_valid {
        return Err("授权已撤销，拒绝发布".into());
    }
    if req.now > req.expires_at {
        return Err("一次性授权已过期，拒绝发布".into());
    }
    if req.draft_digest.trim().is_empty() {
        return Err("缺少草稿摘要，拒绝发布".into());
    }
    if content_digest(&req.draft_bytes) != req.draft_digest {
        return Err("草稿已变化（摘要不符），拒绝发布".into());
    }
    // 读取原件并校验原件未变
    let actual_source = file_digest(&req.source_path)?;
    if actual_source != req.expected_source_digest {
        return Err("原件已变化（摘要不符），拒绝发布".into());
    }
    // 目标不得指向原件（同一文件或同路径）
    let source_canon = fs::canonicalize(&req.source_path).unwrap_or_else(|_| req.source_path.clone());
    let target_canon = if req.target_path.exists() {
        fs::canonicalize(&req.target_path).unwrap_or_else(|_| req.target_path.clone())
    } else {
        req.target_path.clone()
    };
    if req.target_path == req.source_path || target_canon == source_canon {
        return Err("目标指向原件，拒绝发布（原件只读，不得覆盖）".into());
    }
    // 无覆盖：目标已存在即拒绝（同名抢占）
    if req.target_path.exists() {
        return Err(format!(
            "目标已存在（同名抢占），拒绝覆盖: {}",
            req.target_path.display()
        ));
    }
    Ok(())
}

/// 只在目标同目录排他创建新文件。硬链接提交不允许覆盖同名目标，也不会暴露半成品。
/// 不支持硬链接的卷明确失败，让用户改选本地卷。
pub fn write_new_verified(target: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = target.parent().ok_or("目标路径非法")?;
    let temp = parent.join(format!(".{}.tmp", crate::crypto::random_token("rh")?));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)
        .map_err(|e| format!("创建临时文件失败: {e}"))?;
    let result = (|| {
        file.write_all(bytes).and_then(|_| file.sync_all())
            .map_err(|e| format!("写入失败: {e}"))?;
        drop(file);
        if fs::read(&temp).map_err(|e| format!("复核失败: {e}"))? != bytes {
            return Err("写入内容复核不一致".to_string());
        }
        fs::hard_link(&temp, target).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => "目标已存在，拒绝覆盖".to_string(),
            _ => format!("无法安全另存，请选择支持硬链接的本机目录: {e}"),
        })
    })();
    if let Err(e) = fs::remove_file(&temp) {
        eprintln!("清理临时文件失败: {:?}", e.kind());
    }
    result
}

fn replay(req: &PublishRequest, existing: &PublishReceipt) -> Result<PublishReceipt, String> {
    if *existing != make_receipt(req) || content_digest(&req.draft_bytes) != req.draft_digest {
        return Err("同一请求号绑定的任务、内容或保存位置已经变更".into());
    }
    verify_receipt_offline(existing, &req.task_id, &req.version, &req.target_path)?;
    Ok(existing.clone())
}

/// 发布（定稿另存）：幂等；原子临时文件换名；失败不留半文件、不报成功。
pub fn publish(
    req: &PublishRequest,
    ledger: &mut PublishLedger,
    env: &PublishEnv,
) -> Result<PublishReceipt, String> {
    // 幂等：同一请求号已发布 → 返回既有回执（双击定稿只发布一次）
    if let Some(existing) = ledger.find(&req.request_id) {
        return replay(req, existing);
    }

    validate_request(req)?;

    if env.disk_full {
        return Err("磁盘空间不足：发布失败，未产生半文件".into());
    }
    write_new_verified(&req.target_path, &req.draft_bytes)?;

    // 发布后、写回执前强退：成果文件已完整存在，但账本无回执（等待重启恢复）
    if env.crash_before_receipt {
        return Err("强退模拟：发布完成但回执写入前进程退出".into());
    }

    let receipt = make_receipt(req);
    ledger.receipts.push(receipt.clone());
    Ok(receipt)
}

/// 重启恢复：发布成功但回执丢失时，核对目标摘要一致 → 只补回执，不重复写。
pub fn recover_publish(
    req: &PublishRequest,
    ledger: &mut PublishLedger,
) -> Result<PublishReceipt, String> {
    if let Some(existing) = ledger.find(&req.request_id) {
        return replay(req, existing);
    }
    if !req.target_path.exists() {
        return Err("目标文件不存在：没有可恢复的发布".into());
    }
    let target_digest = file_digest(&req.target_path)?;
    if target_digest != req.draft_digest {
        return Err("目标文件摘要与草稿不符：无法确认归属，待人工核对".into());
    }
    // 原件未变
    let actual_source = file_digest(&req.source_path)?;
    if actual_source != req.expected_source_digest {
        return Err("原件已变化：无法确认归属，待人工核对".into());
    }
    let receipt = make_receipt(req);
    ledger.receipts.push(receipt.clone());
    Ok(receipt)
}

/// 离线复核回执：按任务、版本与本地目标文件摘要核对（无需联网，V2-15）。
pub fn verify_receipt_offline(
    receipt: &PublishReceipt,
    task_id: &str,
    version: &str,
    target_path: &Path,
) -> Result<(), String> {
    if receipt.task_id != task_id || receipt.version != version {
        return Err("回执的任务/版本与当前不符".into());
    }
    if receipt.target_path != target_path.display().to_string() {
        return Err("回执的目标路径不符".into());
    }
    let actual = file_digest(target_path)?;
    if actual != receipt.published_digest {
        return Err("目标文件摘要与回执不符".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_request(dir: &Path) -> PublishRequest {
        let source = dir.join("原始进度表.xlsx");
        fs::write(&source, b"SOURCE-XLSX-CONTENT").unwrap();
        let draft = b"FINAL-XLSX-BYTES-V1".to_vec();
        let target = dir.join("周报定稿.xlsx");
        PublishRequest {
            request_id: "req-pub-1".into(),
            task_id: "t-weekly".into(),
            version: "2.0.0".into(),
            format: "xlsx".into(),
            source_path: source.clone(),
            expected_source_digest: content_digest(b"SOURCE-XLSX-CONTENT"),
            draft_digest: content_digest(&draft),
            draft_bytes: draft,
            target_path: target,
            now: 1_000,
            expires_at: 10_000,
            grant_valid: true,
        }
    }

    fn dir_file_names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn windows_request_id_is_opaque_and_never_used_as_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = make_request(dir.path());
        req.request_id = format!("req:/台账?{}", "7".repeat(400));
        let mut ledger = PublishLedger::new();
        let receipt = publish(&req, &mut ledger, &PublishEnv::default()).unwrap();
        assert_eq!(receipt.request_id, req.request_id);
        assert_eq!(dir_file_names(dir.path()).len(), 2);
        req.draft_bytes.push(1);
        req.draft_digest = content_digest(&req.draft_bytes);
        assert!(publish(&req, &mut ledger, &PublishEnv::default()).is_err());
    }

    #[test]
    fn ac28a_双击定稿与强退重启_仅一份成果恢复同一回执原件不变() {
        let dir = tempfile::tempdir().unwrap();
        let req = make_request(dir.path());
        let mut ledger = PublishLedger::new();

        // 发布后回执前强退：目标文件已完整落地但无回执
        let env = PublishEnv { disk_full: false, crash_before_receipt: true };
        let crashed = publish(&req, &mut ledger, &env);
        assert!(crashed.is_err(), "模拟强退");
        assert!(req.target_path.exists(), "成果已落盘");
        assert!(ledger.find(&req.request_id).is_none(), "回执丢失");

        // 重启：核对目标摘要一致 → 只补回执，不重复写
        let receipt = recover_publish(&req, &mut ledger).unwrap();
        assert_eq!(receipt.request_id, "req-pub-1");
        assert_eq!(receipt.published_digest, req.draft_digest);
        // 只有一份成果文件（无临时文件残留）
        let names = dir_file_names(dir.path());
        assert_eq!(
            names,
            vec!["原始进度表.xlsx".to_string(), "周报定稿.xlsx".to_string()],
            "仅一份新成果，无残留临时文件"
        );
        // 原件不变
        assert_eq!(fs::read(&req.source_path).unwrap(), b"SOURCE-XLSX-CONTENT");

        // 双击定稿：再次调用返回同一回执，不再发布
        let env_ok = PublishEnv::default();
        let again = publish(&req, &mut ledger, &env_ok).unwrap();
        assert_eq!(again, receipt, "恢复同一回执");
        assert_eq!(ledger.receipts.len(), 1);
        let names2 = dir_file_names(dir.path());
        assert_eq!(names2, names, "无第二份成果");

        // 离线复核：按任务/版本/文件摘要核验通过
        verify_receipt_offline(&receipt, "t-weekly", "2.0.0", &req.target_path).unwrap();
        assert!(verify_receipt_offline(&receipt, "t-other", "2.0.0", &req.target_path).is_err());
        assert!(verify_receipt_offline(&receipt, "t-weekly", "9.9.9", &req.target_path).is_err());
    }

    #[test]
    fn ac28b_改原件改草稿撤权同名抢占指向原件磁盘满均不覆盖不报成功() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = make_request(dir.path());
        let env_ok = PublishEnv::default();

        // 1) 改原件
        fs::write(&req.source_path, b"SOURCE-CHANGED").unwrap();
        let mut ledger = PublishLedger::new();
        let err = publish(&req, &mut ledger, &env_ok).unwrap_err();
        assert!(err.contains("原件已变化"), "实际: {err}");
        assert!(!req.target_path.exists());
        fs::write(&req.source_path, b"SOURCE-XLSX-CONTENT").unwrap();

        // 2) 改草稿
        let orig_draft = req.draft_bytes.clone();
        req.draft_bytes = b"TAMPERED-DRAFT".to_vec();
        let err = publish(&req, &mut ledger, &env_ok).unwrap_err();
        assert!(err.contains("草稿已变化"), "实际: {err}");
        assert!(!req.target_path.exists());
        req.draft_bytes = orig_draft;

        // 3) 撤权
        req.grant_valid = false;
        let err = publish(&req, &mut ledger, &env_ok).unwrap_err();
        assert!(err.contains("撤销"), "实际: {err}");
        assert!(!req.target_path.exists());
        req.grant_valid = true;

        // 4) 同名抢占（目标已存在）：不覆盖已有内容
        fs::write(&req.target_path, b"EXISTING-FILE").unwrap();
        let err = publish(&req, &mut ledger, &env_ok).unwrap_err();
        assert!(err.contains("同名抢占"), "实际: {err}");
        assert_eq!(fs::read(&req.target_path).unwrap(), b"EXISTING-FILE", "已有文件未被覆盖");
        fs::remove_file(&req.target_path).unwrap();

        // 5) 目标指向原件：拒绝且原件不变
        let mut to_source = req.clone();
        to_source.target_path = req.source_path.clone();
        let err = publish(&to_source, &mut ledger, &env_ok).unwrap_err();
        assert!(err.contains("指向原件"), "实际: {err}");
        assert_eq!(fs::read(&req.source_path).unwrap(), b"SOURCE-XLSX-CONTENT");

        // 6) 磁盘满：失败且无半文件、无临时残留
        let before = dir_file_names(dir.path());
        let err = publish(&req, &mut ledger, &PublishEnv { disk_full: true, crash_before_receipt: false }).unwrap_err();
        assert!(err.contains("磁盘空间不足"), "实际: {err}");
        assert!(!req.target_path.exists(), "无半文件");
        assert_eq!(dir_file_names(dir.path()), before, "无临时文件残留");

        // 以上所有失败均无回执（不报成功）
        assert!(ledger.receipts.is_empty());
    }

    #[test]
    fn v2_15_离线另存与重启后离线复核_仅一份成果原件不变() {
        let dir = tempfile::tempdir().unwrap();
        let req = make_request(dir.path());
        let mut ledger = PublishLedger::new();

        let receipt = publish(&req, &mut ledger, &PublishEnv::default()).unwrap();
        // 关闭应用后重启（内存账本清空，只留磁盘成果与回执文件内容）
        let persisted = serde_json::to_string(&receipt).unwrap();
        drop(ledger);

        // 从未联网的测试机离线复核：从离线回执 + 本地文件核验
        let receipt2: PublishReceipt = serde_json::from_str(&persisted).unwrap();
        verify_receipt_offline(&receipt2, &req.task_id, &req.version, &req.target_path).unwrap();
        // 仅一份新成果，原件不变
        let names = dir_file_names(dir.path());
        assert_eq!(names, vec!["原始进度表.xlsx".to_string(), "周报定稿.xlsx".to_string()]);
        assert_eq!(fs::read(&req.source_path).unwrap(), b"SOURCE-XLSX-CONTENT");
        assert_eq!(fs::read(&req.target_path).unwrap(), req.draft_bytes);
    }
}
