//! 技能迁移与发布核验（R16 / T16 / AC16A、AC16B、V2-03）。
//!
//! 盘点来源、版本、依赖、路由与许可；对实际安装包复测资源、字体、签名与运行时回执，
//! 逐包标注「可用 / 需适配 / 禁止及原因」（AC16A）。
//! 移除专用宿主后运行依赖型样例：明确报缺失，不静默下载（AC16B）。
//! 许可审计：根许可宽松但子目录含专有模板时，分别列出归属与分发权，
//! 无许可的资源及相应衍生物不入包（V2-03）。

use serde::Serialize;

use crate::skill_guard::SkillCapabilities;

// ---- 许可审计（V2-03）----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubdirLicense {
    /// 子目录前缀（POSIX 分隔，如 "proprietary/"）
    pub prefix: String,
    /// 该子目录资源的许可标识；空串表示无许可归属
    pub license: String,
    /// granted / internal-only
    pub distribution: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicenseAuditEntry {
    pub path: String,
    /// 归属：root 或 subdir:<前缀>
    pub owner: String,
    pub license: String,
    pub distribution: String,
    /// 是否入包（无许可或未获分发权则排除）
    pub included: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicenseAuditReport {
    pub root_license: String,
    pub root_distribution: String,
    pub entries: Vec<LicenseAuditEntry>,
    pub excluded: Vec<String>,
}

/// 逐文件许可审计：归属与分发权分别列出；无许可资源及其衍生物不入包。
/// 衍生规则：子目录声明无许可（license 为空）时，该子目录下所有文件（含衍生缩略图等）一并排除。
pub fn audit_package_license(
    root_license: &str,
    root_distribution: &str,
    subdir_licenses: &[SubdirLicense],
    files: &[String],
) -> LicenseAuditReport {
    let mut entries = Vec::new();
    let mut excluded = Vec::new();

    for path in files {
        // 最长前缀匹配子目录许可
        let matched = subdir_licenses
            .iter()
            .filter(|s| !s.prefix.is_empty() && path.starts_with(&s.prefix))
            .max_by_key(|s| s.prefix.len());

        let (owner, license, distribution) = match matched {
            Some(sub) => (
                format!("subdir:{}", sub.prefix),
                sub.license.trim().to_string(),
                sub.distribution.trim().to_string(),
            ),
            None => (
                "root".to_string(),
                root_license.trim().to_string(),
                root_distribution.trim().to_string(),
            ),
        };

        let granted = distribution.eq_ignore_ascii_case("granted");
        let (included, reason) = if license.is_empty() {
            (false, "无许可归属，不入包（含相应衍生物）".to_string())
        } else if !granted {
            (
                false,
                format!("分发权为 {}，不得入包", if distribution.is_empty() { "未声明" } else { &distribution }),
            )
        } else {
            (true, format!("归属 {owner}，许可 {license}，分发权 {distribution}"))
        };

        if !included {
            excluded.push(path.clone());
        }
        entries.push(LicenseAuditEntry {
            path: path.clone(),
            owner,
            license,
            distribution,
            included,
            reason,
        });
    }

    LicenseAuditReport {
        root_license: root_license.to_string(),
        root_distribution: root_distribution.to_string(),
        entries,
        excluded,
    }
}

// ---- 盘点与兼容性（AC16A、AC16B）----

/// 目标宿主环境（实际安装宿主的能力快照）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostEnvironment {
    pub host_version: String,
    /// 已安装的专用宿主/运行时依赖（如 "office-host"）
    pub available_dependencies: Vec<String>,
    pub available_fonts: Vec<String>,
    /// 可用推理路由：local-rules / cloud / intranet / private
    pub available_routers: Vec<String>,
    /// 是否允许在线获取缺失依赖（固定 false：不静默下载）
    pub allow_download: bool,
}

/// 待盘点技能包（实际安装包的多文件脱敏样例）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackSample {
    pub skill_id: String,
    pub name: String,
    pub source: String,
    pub version: String,
    pub min_host_version: String,
    pub dependencies: Vec<String>,
    /// 推理位置：本机规则 / 获准云摘要 / 私有推理
    pub router: String,
    pub fonts: Vec<String>,
    pub files: Vec<String>,
    pub license: LicenseAuditReport,
    /// 安装包签名校验
    pub signature_valid: bool,
    /// 运行时回执（执行器确认已装载）
    pub runtime_receipt: bool,
    /// 能力声明（供发布核验附带）
    pub capabilities: SkillCapabilities,
}

/// 兼容性结论：每包标注可用 / 需适配 / 禁止及原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Verdict {
    Usable,
    NeedsAdaptation,
    Prohibited,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InventoryRow {
    pub skill_id: String,
    pub name: String,
    pub source: String,
    pub version: String,
    pub router: String,
    pub verdict: Verdict,
    /// 禁止/需适配的具体原因（可用时为空）
    pub reasons: Vec<String>,
    /// 被排除的无许可资源（V2-03）
    pub excluded_resources: Vec<String>,
}

fn version_lt(a: &str, b: &str) -> bool {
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
            return x < y;
        }
    }
    false
}

/// 对单个包做发布前核验：签名 → 许可 → 宿主版本 → 依赖 → 字体 → 推理路由 → 运行时回执。
pub fn evaluate_pack(pack: &PackSample, env: &HostEnvironment) -> InventoryRow {
    let mut prohibit: Vec<String> = Vec::new();
    let mut adapt: Vec<String> = Vec::new();

    // 签名
    if !pack.signature_valid {
        prohibit.push("签名无效或缺失".into());
    }
    // 许可（V2-03）：根许可缺失或无分发权 → 禁止分发
    if pack.license.root_license.trim().is_empty() {
        prohibit.push("根许可缺失，禁止分发".into());
    } else if !pack.license.root_distribution.eq_ignore_ascii_case("granted") {
        prohibit.push(format!(
            "根许可分发权为 {}，禁止分发",
            pack.license.root_distribution
        ));
    }
    // 无许可资源：不入包，需适配后使用
    if !pack.license.excluded.is_empty() {
        adapt.push(format!(
            "需排除无许可/无分发权资源后使用: {}",
            pack.license.excluded.join(", ")
        ));
    }
    // 宿主最低版本
    if version_lt(&env.host_version, &pack.min_host_version) {
        adapt.push(format!(
            "宿主版本过低（当前 {}，要求 >= {}）",
            env.host_version, pack.min_host_version
        ));
    }
    // 专用依赖 / 宿主
    let missing_deps: Vec<&String> = pack
        .dependencies
        .iter()
        .filter(|d| !env.available_dependencies.iter().any(|a| a == *d))
        .collect();
    if !missing_deps.is_empty() {
        adapt.push(format!(
            "缺少依赖/专用宿主: {}",
            missing_deps.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    // 字体
    let missing_fonts: Vec<&String> = pack
        .fonts
        .iter()
        .filter(|f| !env.available_fonts.iter().any(|a| a == *f))
        .collect();
    if !missing_fonts.is_empty() {
        adapt.push(format!(
            "缺少字体: {}",
            missing_fonts.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    // 推理路由
    if !env.available_routers.iter().any(|r| r == &pack.router) {
        adapt.push(format!("推理路由不可用: {}", pack.router));
    }
    // 运行时回执
    if !pack.runtime_receipt {
        adapt.push("缺少运行时回执（生效未确认）".into());
    }

    let (verdict, reasons) = if !prohibit.is_empty() {
        let mut all = prohibit;
        all.extend(adapt);
        (Verdict::Prohibited, all)
    } else if !adapt.is_empty() {
        (Verdict::NeedsAdaptation, adapt)
    } else {
        (Verdict::Usable, Vec::new())
    };

    InventoryRow {
        skill_id: pack.skill_id.clone(),
        name: pack.name.clone(),
        source: pack.source.clone(),
        version: pack.version.clone(),
        router: pack.router.clone(),
        verdict,
        reasons,
        excluded_resources: pack.license.excluded.clone(),
    }
}

/// 全量盘点：逐包核验，输出按 skill_id/version 排序的清单。
pub fn inventory_packs(packs: &[PackSample], env: &HostEnvironment) -> Vec<InventoryRow> {
    let mut rows: Vec<InventoryRow> = packs.iter().map(|p| evaluate_pack(p, env)).collect();
    rows.sort_by(|a, b| {
        a.skill_id
            .cmp(&b.skill_id)
            .then_with(|| a.version.cmp(&b.version))
    });
    rows
}

/// 依赖型样例运行报告（AC16B：缺失明确上报，不静默下载）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampleRunReport {
    pub skill_id: String,
    pub ok: bool,
    pub missing: Vec<String>,
    /// 下载尝试计数：恒为 0（不静默下载）
    pub download_attempts: u32,
    pub error: Option<String>,
}

/// 运行依赖型样例：缺失依赖明确报缺，禁止任何静默下载。
pub fn run_pack_sample(pack: &PackSample, env: &HostEnvironment) -> SampleRunReport {
    // 以当前环境复核可用性（不允许下载补缺）
    let row = evaluate_pack(pack, env);
    match row.verdict {
        Verdict::Usable => SampleRunReport {
            skill_id: pack.skill_id.clone(),
            ok: true,
            missing: Vec::new(),
            download_attempts: 0,
            error: None,
        },
        Verdict::NeedsAdaptation => {
            let missing: Vec<String> = pack
                .dependencies
                .iter()
                .filter(|d| !env.available_dependencies.iter().any(|a| a == *d))
                .cloned()
                .collect();
            SampleRunReport {
                skill_id: pack.skill_id.clone(),
                ok: false,
                missing,
                download_attempts: 0,
                error: Some(format!(
                    "缺少依赖：{}；不发起下载（allow_download={}）",
                    if row.reasons.is_empty() {
                        "未知".into()
                    } else {
                        row.reasons.join("；")
                    },
                    env.allow_download
                )),
            }
        }
        Verdict::Prohibited => SampleRunReport {
            skill_id: pack.skill_id.clone(),
            ok: false,
            missing: Vec::new(),
            download_attempts: 0,
            error: Some(format!("禁止运行：{}", row.reasons.join("；"))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps_ok(skill_id: &str) -> SkillCapabilities {
        SkillCapabilities {
            skill_id: skill_id.into(),
            tools: vec!["xlsx_parser".into()],
            scripts: vec![],
            network_resources: vec![],
            resource_roots: vec!["samples/".into()],
            revocation_seq: 3,
        }
    }

    fn good_license() -> LicenseAuditReport {
        audit_package_license(
            "MIT",
            "granted",
            &[],
            &["SKILL.md".into(), "assets/master.xlsx".into()],
        )
    }

    fn env() -> HostEnvironment {
        HostEnvironment {
            host_version: "2.0.0".into(),
            available_dependencies: vec!["office-host".into()],
            available_fonts: vec!["Noto Sans SC".into()],
            available_routers: vec!["local-rules".into(), "intranet".into()],
            allow_download: false,
        }
    }

    fn pack(skill_id: &str, name: &str, router: &str) -> PackSample {
        PackSample {
            skill_id: skill_id.into(),
            name: name.into(),
            source: "builtin".into(),
            version: "1.0.0".into(),
            min_host_version: "1.0.0".into(),
            dependencies: vec![],
            router: router.into(),
            fonts: vec!["Noto Sans SC".into()],
            files: vec!["SKILL.md".into(), "assets/master.xlsx".into()],
            license: good_license(),
            signature_valid: true,
            runtime_receipt: true,
            capabilities: caps_ok(skill_id),
        }
    }

    #[test]
    fn ac16a_多文件样例逐项核对_每包标注可用需适配禁止及原因() {
        // 1) 可用：本地规则技能
        let usable_pack = pack("s-weekly", "项目周报", "local-rules");

        // 2) 需适配：依赖专用宿主/云路由不可用/缺字体/宿主版本/无回执
        let mut adapt_pack = pack("s-cloud-summary", "云端周报摘要", "cloud");
        adapt_pack.dependencies = vec!["office-host".into(), "cloud-adapter".into()];
        adapt_pack.fonts = vec!["Noto Sans SC".into(), "Source Han Serif".into()];
        adapt_pack.min_host_version = "9.0.0".into();
        adapt_pack.runtime_receipt = false;

        // 3) 禁止：签名无效 + 根许可缺失
        let mut prohibit_pack = pack("s-unknown", "无主技能", "local-rules");
        prohibit_pack.signature_valid = false;
        prohibit_pack.license = audit_package_license("", "", &[], &["SKILL.md".into()]);

        let rows = inventory_packs(&[usable_pack, adapt_pack, prohibit_pack], &env());
        assert_eq!(rows.len(), 3);

        let weekly = rows.iter().find(|r| r.skill_id == "s-weekly").unwrap();
        assert_eq!(weekly.verdict, Verdict::Usable);
        assert!(weekly.reasons.is_empty());

        let cloud = rows.iter().find(|r| r.skill_id == "s-cloud-summary").unwrap();
        assert_eq!(cloud.verdict, Verdict::NeedsAdaptation);
        assert!(cloud.reasons.iter().any(|r| r.contains("缺少依赖") && r.contains("cloud-adapter")));
        assert!(cloud.reasons.iter().any(|r| r.contains("缺少字体") && r.contains("Source Han Serif")));
        assert!(cloud.reasons.iter().any(|r| r.contains("宿主版本过低")));
        assert!(cloud.reasons.iter().any(|r| r.contains("推理路由不可用")));
        assert!(cloud.reasons.iter().any(|r| r.contains("运行时回执")));

        let unknown = rows.iter().find(|r| r.skill_id == "s-unknown").unwrap();
        assert_eq!(unknown.verdict, Verdict::Prohibited);
        assert!(unknown.reasons.iter().any(|r| r.contains("签名无效")));
        assert!(unknown.reasons.iter().any(|r| r.contains("根许可缺失")));
    }

    #[test]
    fn ac16b_移除专用宿主后依赖型样例明确报缺且不静默下载() {
        let mut dependent = pack("s-office-pack", "办公依赖样例", "local-rules");
        dependent.dependencies = vec!["office-host".into()];

        // 宿主存在时可运行
        let mut env_with = env();
        assert!(run_pack_sample(&dependent, &env_with).ok);
        assert_eq!(run_pack_sample(&dependent, &env_with).download_attempts, 0);

        // 移除专用宿主
        env_with.available_dependencies = vec![];
        let report = run_pack_sample(&dependent, &env_with);
        assert!(!report.ok);
        assert_eq!(report.missing, vec!["office-host".to_string()]);
        assert_eq!(report.download_attempts, 0, "不静默下载");
        let err = report.error.unwrap();
        assert!(err.contains("缺少依赖") && err.contains("不发起下载"), "实际: {err}");
    }

    #[test]
    fn v2_03_根许可宽松子目录含专有模板时分别列出归属与分发权且无许可衍生物不入包() {
        let files = vec![
            "SKILL.md".to_string(),
            "assets/logo.png".to_string(),
            "proprietary/template.xlsx".to_string(),
            "proprietary/derived/thumb.png".to_string(),
            "proprietary/unverified/notes.txt".to_string(),
        ];
        let subdirs = vec![
            SubdirLicense {
                prefix: "proprietary/".into(),
                license: "RH-Proprietary".into(),
                distribution: "internal-only".into(),
            },
            SubdirLicense {
                prefix: "proprietary/unverified/".into(),
                license: String::new(),
                distribution: "granted".into(),
            },
        ];

        let report = audit_package_license("MIT", "granted", &subdirs, &files);

        // 根许可资源：归 root，MIT，可入包
        let skill_md = report.entries.iter().find(|e| e.path == "SKILL.md").unwrap();
        assert_eq!(skill_md.owner, "root");
        assert_eq!(skill_md.license, "MIT");
        assert!(skill_md.included);

        // 专有模板：归属 subdir:proprietary/，许可 RH-Proprietary，分发权 internal-only → 不入包
        let tpl = report
            .entries
            .iter()
            .find(|e| e.path == "proprietary/template.xlsx")
            .unwrap();
        assert_eq!(tpl.owner, "subdir:proprietary/");
        assert_eq!(tpl.license, "RH-Proprietary");
        assert_eq!(tpl.distribution, "internal-only");
        assert!(!tpl.included, "未获分发权的专有模板不得入包");

        // 无许可子目录下的资源与衍生物一并排除
        let notes = report
            .entries
            .iter()
            .find(|e| e.path == "proprietary/unverified/notes.txt")
            .unwrap();
        assert_eq!(notes.license, "");
        assert!(!notes.included);
        assert!(notes.reason.contains("无许可归属"));
        let thumb = report
            .entries
            .iter()
            .find(|e| e.path == "proprietary/derived/thumb.png")
            .unwrap();
        assert!(!thumb.included, "衍生物不入包");

        // 分别列出归属与分发权（每项都有 owner/license/distribution/reason）
        for e in &report.entries {
            assert!(!e.owner.is_empty());
            assert!(!e.reason.is_empty());
        }
        assert_eq!(
            report.excluded,
            vec![
                "proprietary/template.xlsx".to_string(),
                "proprietary/derived/thumb.png".to_string(),
                "proprietary/unverified/notes.txt".to_string()
            ]
        );

        // 盘点：含被排除资源的包标记为需适配并列出排除项
        let mut p = pack("s-proprietary", "专有模板包", "local-rules");
        p.license = report;
        let row = evaluate_pack(&p, &env());
        assert_eq!(row.verdict, Verdict::NeedsAdaptation);
        assert!(row.reasons.iter().any(|r| r.contains("需排除无许可/无分发权资源")));
        assert_eq!(row.excluded_resources.len(), 3);
    }

    #[test]
    fn 盘点清单排序稳定且来源版本字段齐全() {
        let mut b = pack("s-b", "乙", "local-rules");
        b.version = "2.0.0".into();
        let mut a = pack("s-a", "甲", "intranet");
        a.version = "1.2.0".into();
        a.source = "enterprise".into();
        let rows = inventory_packs(&[b, a], &env());
        assert_eq!(rows[0].skill_id, "s-a");
        assert_eq!(rows[0].version, "1.2.0");
        assert_eq!(rows[0].source, "enterprise");
        assert_eq!(rows[0].router, "intranet");
        assert_eq!(rows[1].skill_id, "s-b");
        assert_eq!(rows[1].verdict, Verdict::Usable);
    }
}
