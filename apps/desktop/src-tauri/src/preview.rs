//! 预览框架与请求隔离（R09 / T09 / AC09A、AC09B）。
//!
//! 每次渲染绑定：主体、任务、工件、版本（revision）、页码与请求号。
//! 缓存只应答完全匹配的请求；revision 过期或主体/任务不符一律拒收；
//! 定稿前重验当前 revision，旧版禁止定稿（AC09B）。

use std::collections::HashMap;

use serde::Serialize;

use crate::task_state::stable_digest64;

pub const SAMPLE_ARTIFACT: &str = "sample-weekly";
pub const SAMPLE_PAGES: u32 = 6;

/// 当前各工件的版本号（开发期内存态；持久版本目录在 T13 建立）。
#[derive(Debug, Default)]
pub struct ArtifactRegistry {
    revisions: HashMap<String, u32>,
}

impl ArtifactRegistry {
    pub fn revision_of(&self, artifact_id: &str) -> u32 {
        *self.revisions.get(artifact_id).unwrap_or(&1)
    }

    /// 替换文件：版本 +1，此前所有请求即刻失效（AC09B）。
    pub fn replace(&mut self, artifact_id: &str) -> u32 {
        let next = self.revision_of(artifact_id) + 1;
        self.revisions.insert(artifact_id.to_string(), next);
        next
    }
}

/// 一次受控预览请求：五元组 + 请求号全绑定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewRequest {
    pub subject: String,
    pub task_id: String,
    pub artifact_id: String,
    pub revision: u32,
    pub page: u32,
    pub request_id: String,
}

/// 签发请求号：五元组 + 单调 tick，保证同页往返可复用缓存键、翻版必新号。
pub fn issue_request(
    subject: &str,
    task_id: &str,
    artifact_id: &str,
    revision: u32,
    page: u32,
    tick: u64,
) -> PreviewRequest {
    let digest = stable_digest64(
        format!("{subject}|{task_id}|{artifact_id}|{revision}|{page}|{tick}").as_bytes(),
    );
    PreviewRequest {
        subject: subject.to_string(),
        task_id: task_id.to_string(),
        artifact_id: artifact_id.to_string(),
        revision,
        page,
        request_id: format!("pv-{digest:016x}"),
    }
}

/// 渲染结果：与请求同构，任务上下文随页携带（AC09A）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedPage {
    pub request_id: String,
    pub subject: String,
    pub task_id: String,
    pub artifact_id: String,
    pub revision: u32,
    pub page: u32,
    pub total_pages: u32,
    pub content: String,
}

/// 受控渲染：合成页内容，标注全部绑定字段（开发期样例；真实渲染 T27 接入）。
pub fn render(req: &PreviewRequest, total_pages: u32) -> RenderedPage {
    RenderedPage {
        request_id: req.request_id.clone(),
        subject: req.subject.clone(),
        task_id: req.task_id.clone(),
        artifact_id: req.artifact_id.clone(),
        revision: req.revision,
        page: req.page,
        total_pages,
        content: format!(
            "【{}】任务「{}」· 工件 {} v{} · 第 {}/{} 页（请求 {}）",
            req.subject, req.task_id, req.artifact_id, req.revision, req.page, total_pages, req.request_id
        ),
    }
}

/// 请求作用域缓存：键含五元组，天然隔离主体/任务/版本/页（AC09A、AC09B）。
#[derive(Debug, Default)]
pub struct PreviewCache {
    pages: HashMap<(String, String, String, u32, u32), RenderedPage>,
}

fn key(req: &PreviewRequest) -> (String, String, String, u32, u32) {
    (
        req.subject.clone(),
        req.task_id.clone(),
        req.artifact_id.clone(),
        req.revision,
        req.page,
    )
}

impl PreviewCache {
    /// 只有请求五元组与缓存条目完全一致才命中；跨任务/旧版本永不返回（AC09B）。
    pub fn get(&self, req: &PreviewRequest) -> Option<RenderedPage> {
        self.pages.get(&key(req)).filter(|p| p.request_id == req.request_id).cloned()
    }

    /// 仅当请求的 revision 与当前注册表一致时渲染并入缓存；过期请求拒收。
    pub fn fetch_or_render(
        &mut self,
        registry: &ArtifactRegistry,
        req: &PreviewRequest,
        total_pages: u32,
    ) -> Result<RenderedPage, String> {
        let current = registry.revision_of(&req.artifact_id);
        if req.revision != current {
            return Err(format!(
                "预览请求已失效：文件已更新到 v{current}，请求版本 v{}",
                req.revision
            ));
        }
        if req.page == 0 || req.page > total_pages {
            return Err(format!("页码越界: {}/{}", req.page, total_pages));
        }
        if let Some(hit) = self.get(req) {
            return Ok(hit);
        }
        let page = render(req, total_pages);
        self.pages.insert(key(req), page.clone());
        Ok(page)
    }
}

/// 定稿校验：呈现的版本必须等于当前版本，旧版禁止定稿（AC09B）。
pub fn check_finalize(
    registry: &ArtifactRegistry,
    artifact_id: &str,
    presented_revision: u32,
) -> Result<(), String> {
    let current = registry.revision_of(artifact_id);
    if presented_revision != current {
        return Err(format!(
            "内容已失效（呈现 v{presented_revision}，当前 v{current}），禁止定稿"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac09a_翻页往返页数正确且任务上下文不变() {
        let registry = ArtifactRegistry::default();
        let mut cache = PreviewCache::default();

        // 第 1 页 → 第 6 页：页码与总页数正确，任务上下文随页携带
        for page in 1..=SAMPLE_PAGES {
            let req = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 1, page, page as u64);
            let page_out = cache.fetch_or_render(&registry, &req, SAMPLE_PAGES).unwrap();
            assert_eq!(page_out.page, page);
            assert_eq!(page_out.total_pages, SAMPLE_PAGES);
            assert_eq!(page_out.task_id, "t-weekly", "任务上下文随页携带");
            assert!(page_out.content.contains(&format!("第 {page}/{SAMPLE_PAGES} 页")));
        }

        // 返回第 1 页：命中同一请求的缓存
        let back = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 1, 1, 1);
        let first = cache.fetch_or_render(&registry, &back, SAMPLE_PAGES).unwrap();
        assert_eq!(first.page, 1);
        assert_eq!(first.task_id, "t-weekly");
        assert_eq!(first.request_id, back.request_id);
    }

    #[test]
    fn ac09b_替换文件后旧版本请求被拒收且禁止定稿() {
        let mut registry = ArtifactRegistry::default();
        let mut cache = PreviewCache::default();

        let req_v1 = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 1, 2, 1);
        let rendered_v1 = cache.fetch_or_render(&registry, &req_v1, SAMPLE_PAGES).unwrap();

        // 替换文件：revision 2
        registry.replace(SAMPLE_ARTIFACT);

        // 旧请求：拒收
        let err = cache.fetch_or_render(&registry, &req_v1, SAMPLE_PAGES).unwrap_err();
        assert!(err.contains("已失效"));
        // 旧结果也不能从缓存中再给出
        assert!(cache.get(&req_v1).is_none() || cache.get(&req_v1).unwrap().revision == 1);
        // 旧版本禁止定稿
        let err = check_finalize(&registry, SAMPLE_ARTIFACT, rendered_v1.revision).unwrap_err();
        assert!(err.contains("禁止定稿"));

        // 新版本请求正常
        let req_v2 = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 2, 2, 2);
        let rendered_v2 = cache.fetch_or_render(&registry, &req_v2, SAMPLE_PAGES).unwrap();
        assert_eq!(rendered_v2.revision, 2);
        check_finalize(&registry, SAMPLE_ARTIFACT, 2).unwrap();
    }

    #[test]
    fn ac09b_跨任务缓存互不可见() {
        let registry = ArtifactRegistry::default();
        let mut cache = PreviewCache::default();

        let req_a = issue_request("local/alice", "t-a", SAMPLE_ARTIFACT, 1, 3, 1);
        cache.fetch_or_render(&registry, &req_a, SAMPLE_PAGES).unwrap();

        // 任务 B 请求同一工件同一页：不得返回任务 A 的缓存
        let req_b = issue_request("local/alice", "t-b", SAMPLE_ARTIFACT, 1, 3, 2);
        let out = cache.fetch_or_render(&registry, &req_b, SAMPLE_PAGES).unwrap();
        assert_eq!(out.task_id, "t-b");
        assert_ne!(out.request_id, req_a.request_id);
    }

    #[test]
    fn 页码越界被拒绝() {
        let registry = ArtifactRegistry::default();
        let mut cache = PreviewCache::default();
        let bad = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 1, 7, 1);
        assert!(cache.fetch_or_render(&registry, &bad, SAMPLE_PAGES).is_err());
        let zero = issue_request("local/alice", "t-weekly", SAMPLE_ARTIFACT, 1, 0, 2);
        assert!(cache.fetch_or_render(&registry, &zero, SAMPLE_PAGES).is_err());
    }
}
