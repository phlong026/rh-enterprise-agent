//! 可控记忆（R38 / T38 / AC38A、AC38B）。
//!
//! 分开个人（Personal）与项目（Project）记忆；显式写入需来源；支持有效期与冲突处理；
//! 仅同身份同项目生效；删除后不再引用；企业规则优先（不被个人/项目偏好覆盖）。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    /// 个人记忆：仅本人可见
    Personal,
    /// 项目记忆：绑定项目，仅同身份同项目生效
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemoryEntry {
    pub id: String,
    pub scope: MemoryScope,
    pub subject: String,
    /// Project 范围时必填
    pub project: Option<String>,
    pub key: String,
    pub value: String,
    /// 显式写入来源
    pub source: String,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    /// 企业规则：优先级最高
    pub enterprise_rule: bool,
}

#[derive(Debug, Default)]
pub struct MemoryStore {
    entries: Vec<MemoryEntry>,
    next_id: u32,
}

/// 生成时应用的偏好（仅由当前身份/项目的有效记忆产生）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AppliedPreferences {
    pub format: Option<String>,
    pub values: std::collections::BTreeMap<String, String>,
    /// 生效来源（用于审计：来自哪条记忆 id）
    pub applied_from: Vec<String>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn active(&self, e: &MemoryEntry, now: u64) -> bool {
        e.expires_at.map(|exp| now <= exp).unwrap_or(true)
    }

    /// 显式写入记忆。返回 Err 表示缺少来源/冲突未确认；过期记忆视作不存在。
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &mut self,
        subject: &str,
        scope: MemoryScope,
        project: Option<&str>,
        key: &str,
        value: &str,
        source: &str,
        now: u64,
        ttl_ms: Option<u64>,
        enterprise_rule: bool,
        overwrite: bool,
    ) -> Result<MemoryEntry, String> {
        if source.trim().is_empty() {
            return Err("显式写入记忆必须提供来源".into());
        }
        if key.trim().is_empty() || value.trim().is_empty() {
            return Err("记忆键值不能为空".into());
        }
        if scope == MemoryScope::Project && project.is_none() {
            return Err("项目记忆必须指定项目".into());
        }
        // 冲突检测：同 (scope, subject, project, key) 的有效记忆
        let existing_idx = self.entries.iter().position(|e| {
            e.scope == scope
                && e.subject == subject
                && e.project.as_deref() == project
                && e.key == key
                && self.active(e, now)
        });
        if let Some(idx) = existing_idx {
            if self.entries[idx].value == value {
                return Ok(self.entries[idx].clone());
            }
            if !overwrite {
                return Err(format!(
                    "记忆冲突：{} 已存在不同值（{} vs {value}），需显式确认覆盖",
                    key, self.entries[idx].value
                ));
            }
            // 覆盖：旧条目标记过期并通过新条目取代
            self.entries.remove(idx);
        }
        self.next_id += 1;
        let entry = MemoryEntry {
            id: format!("mem-{}", self.next_id),
            scope,
            subject: subject.to_string(),
            project: project.map(String::from),
            key: key.to_string(),
            value: value.to_string(),
            source: source.to_string(),
            created_at: now,
            expires_at: ttl_ms.map(|t| now + t),
            enterprise_rule,
        };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    /// 删除记忆（清理入口）。
    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    /// 列出对当前身份/项目生效的记忆（含企业规则；企业规则排前）。
    pub fn list(&self, subject: &str, project: Option<&str>, now: u64) -> Vec<MemoryEntry> {
        let mut out: Vec<MemoryEntry> = self
            .entries
            .iter()
            .filter(|e| self.active(e, now))
            .filter(|e| match e.scope {
                MemoryScope::Personal => e.subject == subject,
                MemoryScope::Project => {
                    e.subject == subject && project.is_some() && e.project.as_deref() == project
                }
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            b.enterprise_rule
                .cmp(&a.enterprise_rule)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// 应用偏好（生成前调用）：仅同身份同项目生效；已删除/过期不引用；企业规则优先。
    pub fn apply_preferences(&self, subject: &str, project: Option<&str>, now: u64) -> AppliedPreferences {
        let entries = self.list(subject, project, now);
        let mut values = std::collections::BTreeMap::new();
        let mut applied_from = Vec::new();
        // 先应用非企业规则，再应用企业规则（企业规则优先，不被覆盖）
        for e in entries.iter().filter(|e| !e.enterprise_rule) {
            values.insert(e.key.clone(), e.value.clone());
            applied_from.push(e.id.clone());
        }
        for e in entries.iter().filter(|e| e.enterprise_rule) {
            values.insert(e.key.clone(), e.value.clone());
            applied_from.push(e.id.clone());
        }
        AppliedPreferences {
            format: values.get("format").cloned(),
            values,
            applied_from,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac38a_保存本项目格式偏好再进入_仅同身份同项目生效() {
        let mut store = MemoryStore::new();
        let entry = store
            .save(
                "alice",
                MemoryScope::Project,
                Some("云栖庭院"),
                "format",
                "xlsx",
                "用户显式保存",
                1_000,
                None,
                false,
                false,
            )
            .unwrap();
        assert_eq!(entry.scope, MemoryScope::Project);
        assert_eq!(entry.source, "用户显式保存");

        // 同身份同项目：生效
        let applied = store.apply_preferences("alice", Some("云栖庭院"), 2_000);
        assert_eq!(applied.format.as_deref(), Some("xlsx"));

        // 不同身份：不生效
        let bob = store.apply_preferences("bob", Some("云栖庭院"), 2_000);
        assert_eq!(bob.format, None, "他人不继承");

        // 同身份不同项目：不生效
        let other_proj = store.apply_preferences("alice", Some("望山别院"), 2_000);
        assert_eq!(other_proj.format, None, "换项目不生效");
        // 无项目上下文：项目记忆不生效
        let no_proj = store.apply_preferences("alice", None, 2_000);
        assert_eq!(no_proj.format, None);

        // 个人记忆：仅本人，跨项目生效
        store
            .save("alice", MemoryScope::Personal, None, "format", "csv", "显式保存", 1_000, None, false, false)
            .unwrap();
        let personal = store.apply_preferences("alice", Some("望山别院"), 2_000);
        assert_eq!(personal.format.as_deref(), Some("csv"), "个人记忆跨项目对本人生效");
        let bob2 = store.apply_preferences("bob", None, 2_000);
        assert_eq!(bob2.format, None, "个人记忆他人不可见");
    }

    #[test]
    fn ac38b_删除记忆或换项目后再生成_不引用已删除偏好且不覆盖企业规则() {
        let mut store = MemoryStore::new();
        // 企业规则（format=docx）
        let rule = store
            .save(
                "alice",
                MemoryScope::Personal,
                None,
                "format",
                "docx",
                "企业规则",
                1_000,
                None,
                true,
                false,
            )
            .unwrap();
        // 个人偏好（不同键，避免冲突）与项目偏好
        let proj_pref = store
            .save(
                "alice",
                MemoryScope::Project,
                Some("云栖庭院"),
                "template",
                "母版A",
                "用户显式保存",
                1_000,
                None,
                false,
                false,
            )
            .unwrap();

        // 企业规则优先：个人无法覆盖企业 format=docx
        let applied = store.apply_preferences("alice", Some("云栖庭院"), 2_000);
        assert_eq!(applied.format.as_deref(), Some("docx"));
        assert_eq!(applied.values.get("template").map(String::as_str), Some("母版A"));

        // 写入项目偏好 format=xlsx（非企业规则；与企业规则的 Personal 作用域不冲突）
        store
            .save("alice", MemoryScope::Project, Some("云栖庭院"), "format", "xlsx", "用户偏好", 2_000, None, false, false)
            .unwrap();
        // 同作用域同键不同值再次写入 → 冲突需显式确认
        let err = store
            .save("alice", MemoryScope::Project, Some("云栖庭院"), "format", "csv", "用户偏好", 2_500, None, false, false)
            .unwrap_err();
        assert!(err.contains("冲突"), "实际: {err}");
        // 应用时企业规则仍优先 → docx
        let applied2 = store.apply_preferences("alice", Some("云栖庭院"), 3_000);
        assert_eq!(applied2.format.as_deref(), Some("docx"), "不覆盖企业规则");

        // 删除项目偏好 → 不再引用已删除偏好（template 消失）
        assert!(store.forget(&proj_pref.id));
        let applied3 = store.apply_preferences("alice", Some("云栖庭院"), 3_000);
        assert_eq!(applied3.values.get("template"), None, "不引用已删除偏好");
        assert_eq!(applied3.format.as_deref(), Some("docx"), "企业规则仍在");

        // 删除企业规则 → 回落到个人/项目偏好（无则 None）
        assert!(store.forget(&rule.id));
        let applied4 = store.apply_preferences("alice", Some("云栖庭院"), 3_000);
        assert_eq!(applied4.format.as_deref(), Some("xlsx"), "回到项目偏好");

        // 换项目后再生成：不引用项目偏好
        let other = store.apply_preferences("alice", Some("望山别院"), 3_000);
        assert_eq!(other.format, None, "换项目不引用");

        // 显式写入无来源 → 拒绝
        assert!(store
            .save("alice", MemoryScope::Personal, None, "k", "v", "  ", 4_000, None, false, false)
            .is_err());
    }

    #[test]
    fn 有效期过期后不再生效() {
        let mut store = MemoryStore::new();
        store
            .save("alice", MemoryScope::Personal, None, "format", "xlsx", "显式保存", 1_000, Some(4_000), false, false)
            .unwrap();
        assert_eq!(store.apply_preferences("alice", None, 2_000).format.as_deref(), Some("xlsx"));
        assert_eq!(store.apply_preferences("alice", None, 6_000).format, None, "过期后不生效");
    }
}
