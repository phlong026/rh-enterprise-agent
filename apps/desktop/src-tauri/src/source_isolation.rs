//! 来源、许可与权限隔离（R12 / T12 / AC12A、AC12B、V2-03）。
//!
//! 物理隔离：安装目录按来源分层 `skills/<source>/<skill_id>`，同名技能互不可见文件。
//! 企业包必须携带与内容摘要匹配的发布签名，篡改一字节即拒绝（AC12B）。
//! 许可登记：逐包记录根许可、局部条款、字体、依赖、分发权与证据；
//! 无许可归属的资源不入包（V2-03）。

use std::path::PathBuf;

use serde::Serialize;

use crate::crypto::ed25519_verify_hex;
use crate::skillpack::{PackEntry, PackError};

/// 校验企业来源声明：使用受信 Ed25519 公钥验证整包摘要签名（AC12B）。
/// 客户端不再内置任何对称密钥；未配置受信公钥时默认拒绝（fail-closed）。
pub fn verify_enterprise_claim(
    trusted_pubkey_hex: &str,
    content_digest: &str,
    signature_hex: &str,
) -> Result<(), String> {
    if trusted_pubkey_hex.trim().is_empty() {
        return Err("未配置受信企业发布公钥，拒绝企业来源包".into());
    }
    let msg = format!("rh-enterprise-skill-v1|{content_digest}");
    ed25519_verify_hex(trusted_pubkey_hex, msg.as_bytes(), signature_hex).map_err(|e| {
        format!("企业来源声明无效（{e}），不得作为企业技能运行: {content_digest}")
    })
}

/// 来源物理隔离目录：`<skills_root>/<source>/<skill_id>`（AC12A）。
pub fn source_install_dir(skills_root: &std::path::Path, source: &str, skill_id: &str) -> Result<PathBuf, String> {
    if !matches!(source, "builtin" | "enterprise" | "personal") {
        return Err("未知技能来源".into());
    }
    let id = if skill_id.starts_with("sha256:") {
        format!("sha256-{}", crate::skillpack::digest_hex(skill_id)?)
    } else {
        if skill_id.starts_with("sha256-") && skill_id.len() == 71 {
            return Err("技能标识与内部摘要目录冲突".into());
        }
        crate::skillpack::portable_segment(skill_id)?.to_owned()
    };
    Ok(skills_root.join(source).join(id))
}

/// 逐包许可登记（V2-03：归属与分发权列表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicenseRecord {
    /// 根许可（如 MIT / Apache-2.0 / 专有）
    pub root_license: String,
    /// 局部条款（子目录级例外）
    pub local_clauses: Vec<String>,
    /// 字体及其许可
    pub fonts: Vec<String>,
    /// 依赖及其许可
    pub dependencies: Vec<String>,
    /// 分发权：granted（可随包分发）/ internal-only（仅限内部）
    pub distribution: String,
    /// 证据号或位置
    pub evidence: String,
    /// 经许可核对确认无归属的路径清单（这些资源不入包，V2-03）
    pub unlicensed_paths: Vec<String>,
}

/// 许可准入结果：入包条目、被排除条目（无许可归属）与归属报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicensePartition {
    pub included_paths: Vec<String>,
    /// 被排除（无许可归属）的资源：不入包
    pub excluded_paths: Vec<String>,
    /// 归属与分发权报告（逐条）
    pub report: Vec<String>,
}

/// 许可准入：专有目录（proprietary/）要求分发权 granted；
/// 根许可为空时，除 SKILL.md 外一律排除（无许可的资源及衍生物不入包，V2-03）。
pub fn partition_by_license(entries: &[PackEntry], license: &LicenseRecord) -> LicensePartition {
    let distribution_granted = license.distribution.eq_ignore_ascii_case("granted");
    let mut out = LicensePartition {
        included_paths: Vec::new(),
        excluded_paths: Vec::new(),
        report: Vec::new(),
    };
    for entry in entries {
        let lower = entry.path.to_lowercase();
        let is_skill_md = lower == "skill.md";
        let is_proprietary = lower.starts_with("proprietary/");
        let is_unlicensed = license
            .unlicensed_paths
            .iter()
            .any(|p| entry.path == *p || entry.path.starts_with(&format!("{p}/")));
        if is_unlicensed && !is_skill_md {
            out.excluded_paths.push(entry.path.clone());
            out.report
                .push(format!("{}: 许可核对确认无归属，不入包", entry.path));
            continue;
        }
        if !is_skill_md && license.root_license.trim().is_empty() {
            out.excluded_paths.push(entry.path.clone());
            out.report
                .push(format!("{}: 无许可归属，不入包", entry.path));
            continue;
        }
        if is_proprietary && !distribution_granted {
            out.excluded_paths.push(entry.path.clone());
            out.report.push(format!(
                "{}: 专有资源且分发权为 {}，不入包",
                entry.path, license.distribution
            ));
            continue;
        }
        out.included_paths.push(entry.path.clone());
        out.report.push(format!(
            "{}: 根许可 {}，分发权 {}，证据 {}",
            entry.path, license.root_license, license.distribution, license.evidence
        ));
    }
    // 局部条款逐条列入报告
    for clause in &license.local_clauses {
        out.report.push(format!("局部条款: {clause}"));
    }
    for font in &license.fonts {
        out.report.push(format!("字体: {font}"));
    }
    for dep in &license.dependencies {
        out.report.push(format!("依赖: {dep}"));
    }
    out
}

/// 来源 + 许可准入后的一次导入声明：由命令层组装并调用 skillpack::import。
/// 企业包必须携带由受信 Ed25519 公钥验证通过的签名；未提供受信公钥时 fail-closed。
pub fn guard_source_claim(
    source: &str,
    plan_digest: &str,
    signature: Option<&str>,
    trusted_pubkey_hex: Option<&str>,
) -> Result<(), PackError> {
    match source {
        crate::skills::SOURCE_ENTERPRISE => {
            let sig = signature
                .ok_or_else(|| {
                    PackError::Reject("企业来源包缺少发布签名，不得作为企业技能运行".into())
                })?;
            let pubkey = trusted_pubkey_hex
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| {
                    PackError::Reject("未配置受信企业发布公钥，拒绝企业来源包".into())
                })?;
            verify_enterprise_claim(pubkey, plan_digest, sig).map_err(PackError::Reject)
        }
        crate::skills::SOURCE_BUILTIN | crate::skills::SOURCE_PERSONAL => {
            if signature.is_some() {
                return Err(PackError::Reject(
                    "非企业来源不应携带企业签名".into(),
                ));
            }
            Ok(())
        }
        other => Err(PackError::Reject(format!("未知来源: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skillpack::{EntryKind, PackEntry};
    use crate::store::Store;

    fn skill_md(name: &str, version: &str) -> PackEntry {
        PackEntry {
            path: "SKILL.md".into(),
            kind: EntryKind::File(format!("name: {name}\nversion: {version}\n").into_bytes()),
        }
    }

    fn body(name: &str, marker: &str) -> Vec<PackEntry> {
        vec![
            skill_md(name, "1.0.0"),
            PackEntry {
                path: "references/body.md".into(),
                kind: EntryKind::File(format!("{name} 正文 {marker}").into_bytes()),
            },
        ]
    }

    fn licensed() -> LicenseRecord {
        LicenseRecord {
            root_license: "MIT".into(),
            local_clauses: vec!["references/ 下文案仅限内部培训使用".into()],
            fonts: vec!["Noto Sans SC（OFL）".into()],
            dependencies: vec!["exceljs（MIT）".into()],
            distribution: "granted".into(),
            evidence: "EV-2026-001".into(),
            unlicensed_paths: vec!["assets/unknown-source.png".into()],
        }
    }

    fn sign_for_test(sk: &ed25519_dalek::SigningKey, digest: &str) -> String {
        let msg = format!("rh-enterprise-skill-v1|{digest}");
        crate::crypto::ed25519_sign_hex(sk, msg.as_bytes())
    }

    #[test]
    fn ac12a_同名三来源物理隔离且各自可读权限独立() {
        let root = tempfile::tempdir().unwrap();
        let _store = Store::open(root.path(), "local", "default").unwrap();
        let skills_root = root.path().join("skills");
        let _staging = root.path().join("tmp");
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();

        let mut installed = Vec::new();
        for (source, marker) in [
            (crate::skills::SOURCE_BUILTIN, "B"),
            (crate::skills::SOURCE_ENTERPRISE, "E"),
            (crate::skills::SOURCE_PERSONAL, "P"),
        ] {
            let entries = body("项目周报", marker);
            let plan = crate::skillpack::validate(&entries, crate::skillpack::MAX_TEMPLATE_BYTES).unwrap();
            if source == crate::skills::SOURCE_ENTERPRISE {
                let sig = sign_for_test(&sk, &plan.digest);
                guard_source_claim(source, &plan.digest, Some(&sig), Some(&pk_hex)).unwrap();
                installed.push((source, plan, entries, sig));
            } else {
                guard_source_claim(source, &plan.digest, None, None).unwrap();
                installed.push((source, plan, entries, String::new()));
            }
        }

        // 三个来源各自安装：目录分层、正文互不相同、权限独立
        for (source, plan, entries, _sig) in &installed {
            let dir = source_install_dir(&skills_root, source, &plan.digest).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            for entry in entries {
                if let EntryKind::File(bytes) = &entry.kind {
                    let target = dir.join(&entry.path);
                    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                    std::fs::write(target, bytes).unwrap();
                }
            }
        }

        for (source, plan, entries, _) in &installed {
            let dir = source_install_dir(&skills_root, source, &plan.digest).unwrap();
            let body_file = std::fs::read_to_string(dir.join("references/body.md")).unwrap();
            let expected_marker = match *source {
                "builtin" => "B",
                "enterprise" => "E",
                _ => "P",
            };
            assert!(
                body_file.contains(expected_marker),
                "{source} 的正文应只含自己的内容"
            );
            assert_eq!(plan.name, "项目周报");
            let _ = entries;
        }
    }

    #[test]
    fn ac12b_个人包伪造企业标记被拒() {
        let (_sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let entries = body("项目周报", "P");
        let plan = crate::skillpack::validate(&entries, crate::skillpack::MAX_TEMPLATE_BYTES).unwrap();
        // 未配置受信公钥 → fail-closed
        let err = guard_source_claim(
            crate::skills::SOURCE_ENTERPRISE,
            &plan.digest,
            Some("deadbeef"),
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("未配置受信企业发布公钥"));
        // 伪造：个人包声称企业来源但无签名 / 带错误签名
        let err = guard_source_claim(crate::skills::SOURCE_ENTERPRISE, &plan.digest, None, Some(&pk_hex)).unwrap_err();
        assert!(err.to_string().contains("缺少发布签名"));
        let err = guard_source_claim(
            crate::skills::SOURCE_ENTERPRISE,
            &plan.digest,
            Some("ent-伪造签名"),
            Some(&pk_hex),
        )
        .unwrap_err();
        assert!(err.to_string().contains("不得作为企业技能运行"));
    }

    #[test]
    fn ac12b_企业包篡改一字节签名失效被拒() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let entries = body("合同审阅", "E");
        let plan = crate::skillpack::validate(&entries, crate::skillpack::MAX_TEMPLATE_BYTES).unwrap();
        let sig = sign_for_test(&sk, &plan.digest);
        guard_source_claim(crate::skills::SOURCE_ENTERPRISE, &plan.digest, Some(&sig), Some(&pk_hex)).unwrap();

        // 改一字节 → 摘要变化 → 原签名失配
        let mut tampered = entries.clone();
        if let EntryKind::File(bytes) = &mut tampered[1].kind {
            bytes[0] ^= 0xFF;
        }
        let tampered_plan =
            crate::skillpack::validate(&tampered, crate::skillpack::MAX_TEMPLATE_BYTES).unwrap();
        assert_ne!(tampered_plan.digest, plan.digest, "篡改后摘要必须变化");
        let err = guard_source_claim(
            crate::skills::SOURCE_ENTERPRISE,
            &tampered_plan.digest,
            Some(&sig),
            Some(&pk_hex),
        )
        .unwrap_err();
        assert!(err.to_string().contains("不得作为企业技能运行"));
    }

    #[test]
    fn v2_03_许可归属列出且无许可资源不入包() {
        let entries = vec![
            skill_md("项目周报", "1.0.0"),
            PackEntry { path: "references/body.md".into(), kind: EntryKind::File(b"body".to_vec()) },
            PackEntry { path: "proprietary/template.xlsx".into(), kind: EntryKind::File(b"t".to_vec()) },
            PackEntry { path: "assets/unknown-source.png".into(), kind: EntryKind::File(b"u".to_vec()) },
        ];

        // 有许可且分发权 granted：专有资源入包，无归属资源排除
        let part = partition_by_license(&entries, &licensed());
        assert!(part.included_paths.contains(&"proprietary/template.xlsx".to_string()));
        assert!(part.excluded_paths.contains(&"assets/unknown-source.png".to_string()));
        assert!(part.report.iter().any(|r| r.contains("EV-2026-001")));
        assert!(part.report.iter().any(|r| r.contains("局部条款")));

        // 无根许可：除 SKILL.md 外全部排除
        let empty_license = LicenseRecord {
            root_license: String::new(),
            local_clauses: vec![],
            fonts: vec![],
            dependencies: vec![],
            distribution: "granted".into(),
            evidence: String::new(),
            unlicensed_paths: vec![],
        };
        let part2 = partition_by_license(&entries, &empty_license);
        assert_eq!(part2.included_paths, vec!["SKILL.md".to_string()]);
        assert_eq!(part2.excluded_paths.len(), 3);
        assert!(part2.report.iter().any(|r| r.contains("无许可归属")));

        // 专有资源在分发权非 granted 时同样排除
        let internal_only = LicenseRecord { distribution: "internal-only".into(), ..licensed() };
        let part3 = partition_by_license(&entries, &internal_only);
        assert!(part3.excluded_paths.contains(&"proprietary/template.xlsx".to_string()));
        assert!(part3.report.iter().any(|r| r.contains("internal-only")));
    }
}
