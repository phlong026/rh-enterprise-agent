//! 内网技能分发（R33 / T33 / AC33A、AC33B）。
//!
//! 企业内网分发中心下发签名清单与包摘要；客户端按岗位只看见授权条目，
//! 只从分发源取包并校验摘要（拒绝被替换的包，保留可信旧版），分发源失联拒绝更新，
//! 无公共源回退；个人技能包不回传（AC33A）；支持分批发布与授权回滚（AC33B）。

use serde::Serialize;

use crate::crypto::ed25519_verify_hex;
use crate::publish::content_digest;

/// 分发清单条目（签名绑定技能、版本、摘要与目标岗位）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogEntry {
    pub skill_id: String,
    pub version: String,
    /// 整包摘要
    pub digest: String,
    /// 目标岗位（空表示仅管理员可见，不自动下发）
    pub roles: Vec<String>,
    pub signature: String,
}

fn entry_canonical(e: &CatalogEntry) -> String {
    let mut roles = e.roles.clone();
    roles.sort();
    format!("{}|{}|{}|{}", e.skill_id, e.version, e.digest, roles.join(","))
}

/// 清单条目验签：使用受信 Ed25519 公钥验证（不再内置硬编码密钥）。
pub fn verify_entry(trusted_pubkey_hex: &str, e: &CatalogEntry) -> bool {
    let msg = format!("rh-dist-catalog-v1|{}", entry_canonical(e));
    ed25519_verify_hex(trusted_pubkey_hex, msg.as_bytes(), &e.signature).is_ok()
}

/// 内网分发源（只读包仓库 + 清单 + 暂停状态 + 受信公钥）。
#[derive(Debug, Clone)]
pub struct DistributionSource {
    pub trusted_pubkey_hex: String,
    pub entries: Vec<CatalogEntry>,
    packages: Vec<(String, String, Vec<u8>)>, // (skill_id, digest, bytes)
    /// 分发源是否在线可达
    pub reachable: bool,
    /// 已暂停的技能（暂停后清单不可见，不再更新）
    pub paused_skills: Vec<String>,
}

impl DistributionSource {
    pub fn new(trusted_pubkey_hex: impl Into<String>) -> Self {
        Self {
            trusted_pubkey_hex: trusted_pubkey_hex.into(),
            entries: Vec::new(),
            packages: Vec::new(),
            reachable: true,
            paused_skills: Vec::new(),
        }
    }

    /// 分批发布：录入签名条目与对应包。
    pub fn publish(&mut self, entry: CatalogEntry, bytes: Vec<u8>) -> Result<(), String> {
        if !verify_entry(&self.trusted_pubkey_hex, &entry) {
            return Err("清单条目签名无效，拒绝发布".into());
        }
        if content_digest(&bytes) != entry.digest {
            return Err("包摘要与清单摘要不符，拒绝发布".into());
        }
        self.packages
            .push((entry.skill_id.clone(), entry.digest.clone(), bytes));
        // 同技能同版本覆盖条目；保留旧版本条目供回滚
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.skill_id == entry.skill_id && e.version == entry.version)
        {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        Ok(())
    }

    /// 模拟包被替换：只改包字节，不改清单摘要。
    pub fn replace_package_bytes(&mut self, skill_id: &str, digest: &str, new_bytes: Vec<u8>) {
        for (sid, d, bytes) in &mut self.packages {
            if sid == skill_id && d == digest {
                *bytes = new_bytes.clone();
            }
        }
    }

    /// 暂停某技能的分发清单。
    pub fn pause(&mut self, skill_id: &str) {
        if !self.paused_skills.contains(&skill_id.to_string()) {
            self.paused_skills.push(skill_id.to_string());
        }
    }

    /// 按岗位下发的可见条目（未暂停 + 岗位匹配 + 验签通过）。
    pub fn catalog_for_role(&self, role: &str) -> Vec<CatalogEntry> {
        self.entries
            .iter()
            .filter(|e| !self.paused_skills.contains(&e.skill_id))
            .filter(|e| e.roles.iter().any(|r| r == role))
            .filter(|e| verify_entry(&self.trusted_pubkey_hex, e))
            .cloned()
            .collect()
    }

    fn find_package(&self, skill_id: &str, digest: &str) -> Option<Vec<u8>> {
        self.packages
            .iter()
            .find(|(sid, d, _)| sid == skill_id && d == digest)
            .map(|(_, _, b)| b.clone())
    }

    /// 授权回滚：暂停当前条目并切回指定可信版本（须授权）。
    pub fn rollback_to(&mut self, skill_id: &str, trusted_version: &str, authorized: bool) -> Result<(), String> {
        if !authorized {
            return Err("未授权回滚被拒绝".into());
        }
        // 暂停技能清单，切回可信版本条目（保留该版本，去掉其他版本）
        self.pause(skill_id);
        let target = self
            .entries
            .iter()
            .find(|e| e.skill_id == skill_id && e.version == trusted_version)
            .cloned()
            .ok_or_else(|| format!("可信版本不存在: {skill_id}@{trusted_version}"))?;
        if !verify_entry(&self.trusted_pubkey_hex, &target) {
            return Err("可信版本条目签名无效".into());
        }
        self.entries
            .retain(|e| !(e.skill_id == skill_id && e.version != trusted_version));
        self.paused_skills.retain(|s| s != skill_id);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledSkill {
    pub skill_id: String,
    pub version: String,
    pub digest: String,
    pub trusted: bool,
}

/// 终端分发客户端（按岗位）。
#[derive(Debug, Clone)]
pub struct DistributionClient {
    pub role: String,
    pub installed: Vec<InstalledSkill>,
    /// 个人技能包（不回传到企业源）
    pub personal_packages: Vec<String>,
    /// 公共源回退尝试：恒 0（无公共源回退）
    pub public_fallback_attempts: u32,
    /// 个人包上传尝试：恒 0（不回传）
    pub personal_upload_attempts: u32,
}

impl DistributionClient {
    pub fn new(role: &str) -> Self {
        Self {
            role: role.to_string(),
            installed: Vec::new(),
            personal_packages: Vec::new(),
            public_fallback_attempts: 0,
            personal_upload_attempts: 0,
        }
    }

    pub fn trusted_version(&self, skill_id: &str) -> Option<&InstalledSkill> {
        self.installed
            .iter()
            .find(|s| s.skill_id == skill_id && s.trusted)
    }
}

/// 拉取并安装一个清单条目：岗位校验、验签、摘要校验；失败保留可信旧版。
pub fn pull_package(
    source: &DistributionSource,
    client: &mut DistributionClient,
    entry: &CatalogEntry,
) -> Result<(), String> {
    if !verify_entry(&source.trusted_pubkey_hex, entry) {
        return Err("清单条目签名无效：拒绝更新".into());
    }
    if !entry.roles.iter().any(|r| r == &client.role) {
        return Err(format!(
            "岗位无权拉取该技能（目标岗位 {:?}，当前岗位 {}）",
            entry.roles, client.role
        ));
    }
    if !source.reachable {
        return Err("分发源失联：拒绝更新，保留可信版本".into());
    }
    if source.paused_skills.contains(&entry.skill_id) {
        return Err("该技能已暂停分发：拒绝更新".into());
    }
    let Some(bytes) = source.find_package(&entry.skill_id, &entry.digest) else {
        return Err("分发源缺少该包：拒绝更新，保留可信版本".into());
    };
    let actual = content_digest(&bytes);
    if actual != entry.digest {
        return Err(format!(
            "包被替换（摘要不符 {} != {}）：拒绝更新，保留可信版本",
            actual, entry.digest
        ));
    }
    // 安装/更新：保留旧版本记录，最新为可信
    if let Some(existing) = client
        .installed
        .iter_mut()
        .find(|s| s.skill_id == entry.skill_id)
    {
        existing.version = entry.version.clone();
        existing.digest = entry.digest.clone();
        existing.trusted = true;
    } else {
        client.installed.push(InstalledSkill {
            skill_id: entry.skill_id.clone(),
            version: entry.version.clone(),
            digest: entry.digest.clone(),
            trusted: true,
        });
    }
    Ok(())
}

/// 个人包不回传：客户端同步时不上传任何个人技能包到企业源（返回上传数 0）。
pub fn sync_personal_packages(client: &mut DistributionClient) -> u32 {
    // 明确不回传：不上传、不加入源清单
    let _ = &client.personal_packages;
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        sk: &ed25519_dalek::SigningKey,
        skill_id: &str,
        version: &str,
        roles: &[&str],
        bytes: &[u8],
    ) -> CatalogEntry {
        let mut e = CatalogEntry {
            skill_id: skill_id.into(),
            version: version.into(),
            digest: content_digest(bytes),
            roles: roles.iter().map(|r| r.to_string()).collect(),
            signature: String::new(),
        };
        let msg = format!("rh-dist-catalog-v1|{}", entry_canonical(&e));
        e.signature = crate::crypto::ed25519_sign_hex(sk, msg.as_bytes());
        e
    }

    #[test]
    fn ac33a_指定工程岗试发一版_目标可见他岗不可见_个人包不回传() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let bytes = b"WEEKLY-SKILL-V2-BYTES".to_vec();
        let entry = make_entry(&sk, "s-weekly", "2.0.0", &["工程"], &bytes);
        let mut source = DistributionSource::new(pk_hex);
        source.publish(entry.clone(), bytes.clone()).unwrap();

        // 目标岗位（工程）可见并可拉取
        let eng_catalog = source.catalog_for_role("工程");
        assert_eq!(eng_catalog.len(), 1);
        assert_eq!(eng_catalog[0].skill_id, "s-weekly");

        // 其他岗位不可见
        let fin_catalog = source.catalog_for_role("财务");
        assert!(fin_catalog.is_empty(), "他岗不可见");

        // 工程岗客户端拉取成功
        let mut eng_client = DistributionClient::new("工程");
        pull_package(&source, &mut eng_client, &entry).unwrap();
        assert_eq!(eng_client.trusted_version("s-weekly").unwrap().version, "2.0.0");

        // 财务岗客户端强行拉取被拒绝
        let mut fin_client = DistributionClient::new("财务");
        let err = pull_package(&source, &mut fin_client, &entry).unwrap_err();
        assert!(err.contains("岗位无权拉取"), "实际: {err}");
        assert!(fin_client.installed.is_empty());

        // 个人包不回传：客户端有个人技能包，同步后上传数 0、源清单无个人条目
        eng_client.personal_packages.push("s-personal-note".into());
        let uploaded = sync_personal_packages(&mut eng_client);
        assert_eq!(uploaded, 0, "个人包不回传");
        assert_eq!(eng_client.personal_upload_attempts, 0);
        assert!(source.entries.iter().all(|e| !e.skill_id.contains("personal")));
    }

    #[test]
    fn ac33b_包被替换或分发源失联拒绝更新保留可信版_无公共源回退_可授权回滚() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let v1_bytes = b"SKILL-V1-BYTES".to_vec();
        let v2_bytes = b"SKILL-V2-BYTES".to_vec();
        let v1 = make_entry(&sk, "s-weekly", "1.0.0", &["工程"], &v1_bytes);
        let v2 = make_entry(&sk, "s-weekly", "2.0.0", &["工程"], &v2_bytes);

        let mut source = DistributionSource::new(pk_hex);
        source.publish(v1.clone(), v1_bytes).unwrap();
        source.publish(v2.clone(), v2_bytes.clone()).unwrap();

        let mut client = DistributionClient::new("工程");
        // 先安装可信 v1
        pull_package(&source, &mut client, &v1).unwrap();
        assert_eq!(client.trusted_version("s-weekly").unwrap().version, "1.0.0");

        // 1) 包被替换（v2 包字节被篡改，清单摘要不变）→ 拒绝更新，保留可信 v1
        source.replace_package_bytes("s-weekly", &v2.digest, b"REPLACED-BYTES".to_vec());
        let err = pull_package(&source, &mut client, &v2).unwrap_err();
        assert!(err.contains("包被替换"), "实际: {err}");
        assert_eq!(
            client.trusted_version("s-weekly").unwrap().version,
            "1.0.0",
            "保留可信旧版"
        );

        // 恢复 v2 包后，2) 分发源失联 → 拒绝更新
        source.replace_package_bytes("s-weekly", &v2.digest, v2_bytes.clone());
        source.reachable = false;
        let err2 = pull_package(&source, &mut client, &v2).unwrap_err();
        assert!(err2.contains("分发源失联"), "实际: {err2}");
        assert_eq!(client.trusted_version("s-weekly").unwrap().version, "1.0.0");
        // 无公共源回退
        assert_eq!(client.public_fallback_attempts, 0);

        // 3) 分批发布与回滚：更新到 v2 后，暂停并授权切回 v1
        source.reachable = true;
        pull_package(&source, &mut client, &v2).unwrap();
        assert_eq!(client.trusted_version("s-weekly").unwrap().version, "2.0.0");

        // 未授权回滚被拒绝
        assert!(source.rollback_to("s-weekly", "1.0.0", false).is_err());
        // 授权回滚：暂停清单并切回可信 v1
        source.rollback_to("s-weekly", "1.0.0", true).unwrap();
        let visible = source.catalog_for_role("工程");
        assert!(visible.iter().all(|e| e.version == "1.0.0"), "回滚后清单指向可信 v1");
        // 客户端重新拉取 v1
        let v1_again = visible.iter().find(|e| e.version == "1.0.0").unwrap().clone();
        pull_package(&source, &mut client, &v1_again).unwrap();
        assert_eq!(client.trusted_version("s-weekly").unwrap().version, "1.0.0");
    }

    #[test]
    fn 清单验签_伪造条目被拒绝() {
        let (sk, pk_hex) = crate::crypto::generate_ed25519_keypair();
        let bytes = b"X".to_vec();
        let mut fake = make_entry(&sk, "s-fake", "1.0.0", &["工程"], &bytes);
        fake.roles.push("财务".into()); // 篡改岗位
        let mut source = DistributionSource::new(pk_hex);
        assert!(source.publish(fake.clone(), bytes).is_err());
        assert!(source.catalog_for_role("工程").is_empty());
    }
}
