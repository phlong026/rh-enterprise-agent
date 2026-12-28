//! 本地搜索与项目过滤（R06 / T06 / AC06A、AC06B）。
//!
//! 索引内容只有两类获准数据：任务标题（来自本机分库）与获准文件名（受控样本/
//! 企业授权清单）。授权收回（目录收回、切换企业）后：条目移除、查询无旧结果、
//! 无旧路径，并返回失效提示（AC06B）。

use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub tenant: String,
    pub project: String,
    /// 任务标题或文件说明
    pub title: String,
    /// 获准文件名（可为空：纯任务条目）
    pub file_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SearchHit {
    pub project: String,
    pub title: String,
    pub file_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    /// 失效/空态提示（如"该项目授权已收回"）
    pub notice: Option<String>,
}

#[derive(Debug, Default)]
pub struct SearchIndex {
    entries: Vec<IndexEntry>,
    /// 已收回授权的 (tenant, project)：只记录，不展示
    revoked: HashSet<(String, String)>,
}

impl SearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// 幂等重建索引条目；撤销状态保留（收回授权不因重建而复活）。
    pub fn rebuild(&mut self, entries: Vec<IndexEntry>) {
        self.entries = entries
            .into_iter()
            .filter(|e| !self.revoked.contains(&(e.tenant.clone(), e.project.clone())))
            .collect();
    }

    /// 收回项目授权：条目立即移除，并记录撤销以便重建时继续过滤。
    pub fn revoke_project(&mut self, tenant: &str, project: &str) {
        self.revoked.insert((tenant.to_string(), project.to_string()));
        self.entries
            .retain(|e| !(e.tenant == tenant && e.project == project));
    }

    /// 当前可用项目清单（去重、稳定顺序）。
    pub fn projects(&self, tenant: &str) -> Vec<String> {
        let mut projects: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.tenant == tenant)
            .map(|e| e.project.clone())
            .collect();
        projects.sort();
        projects.dedup();
        projects
    }

    /// 搜索：限本租户；可选项目过滤；关键词对标题与文件名做大小写不敏感包含匹配。
    /// 空查询不返回全量清单（避免静默浏览全部授权数据），只提示输入关键词。
    pub fn search(&self, tenant: &str, query: &str, project: Option<&str>) -> SearchOutcome {
        let q = query.trim().to_lowercase();

        if let Some(p) = project {
            if self.revoked.contains(&(tenant.to_string(), p.to_string())) {
                return SearchOutcome {
                    hits: Vec::new(),
                    notice: Some(format!("项目「{p}」的授权已收回，无可用结果")),
                };
            }
        }

        if q.is_empty() {
            return SearchOutcome {
                hits: Vec::new(),
                notice: Some("输入关键词后搜索".to_string()),
            };
        }

        let mut hits: Vec<SearchHit> = self
            .entries
            .iter()
            .filter(|e| {
                e.tenant == tenant
                    && project.is_none_or(|p| e.project == p)
                    && (e.title.to_lowercase().contains(&q)
                        || e.file_name.to_lowercase().contains(&q))
            })
            .map(|e| SearchHit {
                project: e.project.clone(),
                title: e.title.clone(),
                file_name: e.file_name.clone(),
            })
            .collect();

        let notice = if hits.is_empty() {
            Some("没有匹配的授权条目".to_string())
        } else {
            None
        };
        hits.sort_by(|a, b| (a.project.clone(), a.title.clone()).cmp(&(b.project.clone(), b.title.clone())));
        SearchOutcome { hits, notice }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(tenant: &str, project: &str, title: &str, file: &str) -> IndexEntry {
        IndexEntry {
            tenant: tenant.into(),
            project: project.into(),
            title: title.into(),
            file_name: file.into(),
        }
    }

    #[test]
    fn ac06a_两个项目同名文件限定查询只返回授权项目() {
        let mut idx = SearchIndex::new();
        idx.rebuild(vec![
            entry("acme", "云栖庭院", "项目周报", "工程进度.xlsx"),
            entry("acme", "望山别院", "项目周报", "工程进度.xlsx"),
        ]);

        let out = idx.search("acme", "工程进度", Some("云栖庭院"));
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].project, "云栖庭院");
        assert_eq!(out.notice, None);
    }

    #[test]
    fn ac06b_收回项目后无旧结果无旧路径并提示失效() {
        let mut idx = SearchIndex::new();
        idx.rebuild(vec![
            entry("acme", "云栖庭院", "项目周报", "工程进度.xlsx"),
            entry("acme", "望山别院", "收款核对", "流水.xlsx"),
        ]);
        // 收回前两个项目各自可搜到
        assert_eq!(idx.search("acme", "工程进度", None).hits.len(), 1);
        assert_eq!(idx.search("acme", "收款", None).hits.len(), 1);

        // 收回云栖庭院
        idx.revoke_project("acme", "云栖庭院");

        // 直接搜该项目：空结果 + 失效提示，无旧路径
        let out = idx.search("acme", "工程进度", Some("云栖庭院"));
        assert!(out.hits.is_empty());
        assert!(out.notice.as_deref().unwrap().contains("授权已收回"));

        // 全局搜索也看不到旧条目
        assert!(idx.search("acme", "工程进度", None).hits.is_empty());
        let all = idx.search("acme", "收款", None);
        assert_eq!(all.hits.len(), 1);
        assert_eq!(all.hits[0].project, "望山别院");

        // 项目清单不再包含被撤销项目
        assert_eq!(idx.projects("acme"), vec!["望山别院".to_string()]);

        // 重建索引不复活被撤销项目
        idx.rebuild(vec![entry("acme", "云栖庭院", "新任务", "新文件.xlsx")]);
        assert!(idx.search("acme", "新文件", None).hits.is_empty());
    }

    #[test]
    fn 切换企业后看不到其他租户条目() {
        let mut idx = SearchIndex::new();
        idx.rebuild(vec![
            entry("acme", "云栖庭院", "项目周报", "工程进度.xlsx"),
            entry("other-co", "云栖庭院", "机密纪要", "纪要.docx"),
        ]);
        let out = idx.search("acme", "周报", None);
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].title, "项目周报");
    }

    #[test]
    fn 空查询与无匹配都有明确提示() {
        let mut idx = SearchIndex::new();
        idx.rebuild(vec![entry("acme", "p", "任务", "")]);
        assert_eq!(
            idx.search("acme", "", None).notice.as_deref(),
            Some("输入关键词后搜索")
        );
        assert_eq!(
            idx.search("acme", "不存在的词", None).notice.as_deref(),
            Some("没有匹配的授权条目")
        );
    }

    #[test]
    fn 重建索引幂等() {
        let mut idx = SearchIndex::new();
        let entries = vec![entry("acme", "p", "任务", "")];
        idx.rebuild(entries.clone());
        idx.rebuild(entries);
        assert_eq!(idx.search("acme", "任务", None).hits.len(), 1);
    }
}
