//! 项目资料检索（R37 / T37 / AC37A、AC37B）。
//!
//! 本地关键词索引：按主体授权、项目与文件版本过滤；
//! 命中返回可定位原段的引用（doc_id#section + 摘要片段）。
//! 撤销读取权限或删除文档后，索引移除派生数据，同问题不再返回旧摘要、路径或引用。

use serde::Serialize;

/// 文档段落（索引的最小单元；引用可定位原段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocChunk {
    pub doc_id: String,
    pub project: String,
    pub owner: String,
    pub version: u32,
    /// 原段定位（如 "3.1" 或 "段落2"）
    pub section: String,
    pub text: String,
}

/// 检索命中：带可定位原段的引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub doc_id: String,
    pub project: String,
    pub version: u32,
    /// 可定位原段的引用：`doc_id#section`
    pub citation: String,
    pub section: String,
    pub snippet: String,
}

/// 本地关键词索引（纯内存；删除/撤权即移除派生数据）。
#[derive(Debug, Default)]
pub struct RetrievalIndex {
    chunks: Vec<DocChunk>,
    /// (subject, doc_id) 读取授权
    authorized: Vec<(String, String)>,
    /// 已撤销/已删除文档（其派生数据必须移除）
    removed_docs: Vec<String>,
}

impl RetrievalIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// 添加文档段落到索引。
    pub fn add_document(
        &mut self,
        doc_id: &str,
        project: &str,
        owner: &str,
        version: u32,
        sections: &[(&str, &str)],
    ) {
        if self.removed_docs.iter().any(|d| d == doc_id) {
            return; // 已删除/撤销的文档不再入索引
        }
        for (section, text) in sections {
            self.chunks.push(DocChunk {
                doc_id: doc_id.to_string(),
                project: project.to_string(),
                owner: owner.to_string(),
                version,
                section: (*section).to_string(),
                text: (*text).to_string(),
            });
        }
    }

    /// 授权主体读取某文档。
    pub fn authorize(&mut self, subject: &str, doc_id: &str) {
        if !self
            .authorized
            .iter()
            .any(|(s, d)| s == subject && d == doc_id)
        {
            self.authorized
                .push((subject.to_string(), doc_id.to_string()));
        }
    }

    /// 撤销某主体对文档的读取权限：同时移除相关派生索引（该文档整体不可再被检索）。
    pub fn revoke(&mut self, subject: &str, doc_id: &str) {
        self.authorized
            .retain(|(s, d)| !(s == subject && d == doc_id));
        // 撤销后立即移除该文档的派生索引数据（不再保留旧摘要/路径/引用）
        self.purge_doc(doc_id);
    }

    /// 删除文档：移除派生数据。删除后任何主体都不再命中。
    pub fn delete_document(&mut self, doc_id: &str) {
        self.purge_doc(doc_id);
    }

    fn purge_doc(&mut self, doc_id: &str) {
        self.chunks.retain(|c| c.doc_id != doc_id);
        if !self.removed_docs.iter().any(|d| d == doc_id) {
            self.removed_docs.push(doc_id.to_string());
        }
    }

    fn is_authorized(&self, subject: &str, doc_id: &str) -> bool {
        self.authorized.iter().any(|(s, d)| s == subject && d == doc_id)
    }

    /// 检索：按授权过滤 → 项目过滤 → 关键词匹配 → 返回可定位原段的引用。
    pub fn search(
        &self,
        subject: &str,
        query: &str,
        project: Option<&str>,
    ) -> Vec<SearchHit> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<SearchHit> = self
            .chunks
            .iter()
            .filter(|c| !self.removed_docs.iter().any(|d| d == &c.doc_id))
            .filter(|c| self.is_authorized(subject, &c.doc_id))
            .filter(|c| project.is_none_or(|p| c.project == p))
            .filter(|c| c.text.to_lowercase().contains(&q))
            .map(|c| SearchHit {
                doc_id: c.doc_id.clone(),
                project: c.project.clone(),
                version: c.version,
                citation: format!("{}#{}", c.doc_id, c.section),
                section: c.section.clone(),
                snippet: c.text.clone(),
            })
            .collect();
        // 稳定排序：按文档、版本、段落
        hits.sort_by(|a, b| {
            a.doc_id
                .cmp(&b.doc_id)
                .then_with(|| a.version.cmp(&b.version))
                .then_with(|| a.section.cmp(&b.section))
        });
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded_index() -> RetrievalIndex {
        let mut idx = RetrievalIndex::new();
        // 两个项目都包含同一关键词"验收"
        idx.add_document(
            "doc-a-1",
            "云栖庭院",
            "alice",
            1,
            &[
                ("3.1", "门窗工程验收标准：检查密封与五金"),
                ("3.2", "庭院铺装验收要求"),
            ],
        );
        idx.add_document(
            "doc-b-1",
            "望山别院",
            "alice",
            1,
            &[("2.1", "望山别院验收流程说明")],
        );
        // 授权：alice 仅可读 doc-a-1
        idx.authorize("alice", "doc-a-1");
        idx
    }

    #[test]
    fn ac37a_同关键词跨项目检索_只返回已授权文件且引用可定位原段() {
        let idx = seeded_index();
        let hits = idx.search("alice", "验收", None);

        // 只返回已授权的 doc-a-1（望山别院的 doc-b-1 未授权，不返回）
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|h| h.doc_id == "doc-a-1"), "只返回已授权文件");
        assert!(hits.iter().all(|h| h.project == "云栖庭院"));

        // 引用可定位原段：doc_id#section
        assert!(hits.iter().any(|h| h.citation == "doc-a-1#3.1" && h.snippet.contains("门窗工程验收")));
        assert!(hits.iter().any(|h| h.citation == "doc-a-1#3.2"));

        // 项目过滤
        let filtered = idx.search("alice", "验收", Some("望山别院"));
        assert!(filtered.is_empty(), "授权外项目过滤后无结果");

        // 授权后可见另一项目
        let mut idx2 = seeded_index();
        idx2.authorize("alice", "doc-b-1");
        let hits2 = idx2.search("alice", "验收", Some("望山别院"));
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].citation, "doc-b-1#2.1");
    }

    #[test]
    fn ac37b_撤销读取权限后再问相同问题_不返回旧摘要路径或引用() {
        let mut idx = seeded_index();
        assert!(!idx.search("alice", "验收", None).is_empty());

        // 撤销读取权限
        idx.revoke("alice", "doc-a-1");

        // 同一问题不再返回任何旧摘要/路径/引用
        let hits = idx.search("alice", "验收", None);
        assert!(hits.is_empty(), "撤销后不得返回旧摘要/引用");
        assert_eq!(idx.chunk_count(), 1, "doc-a-1 派生索引已移除（仅剩未撤销文档 doc-b-1）");

        // 其他主体即使有授权也不能命中已撤销文档（文档派生数据已清除）
        idx.authorize("bob", "doc-a-1");
        assert!(idx.search("bob", "验收", None).is_empty());
    }

    #[test]
    fn 删除文档后派生数据移除_不再命中() {
        let mut idx = seeded_index();
        assert_eq!(idx.chunk_count(), 3);
        idx.delete_document("doc-a-1");
        assert_eq!(idx.chunk_count(), 1, "doc-a-1 删除后派生数据移除（仅剩 doc-b-1）");
        assert!(idx.search("alice", "验收", None).is_empty());
    }
}
