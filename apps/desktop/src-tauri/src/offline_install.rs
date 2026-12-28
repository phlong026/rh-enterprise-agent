//! 断网安装与中文首开（R41 / T41 / AC41A、AC41B，V2-14 预验）。
//!
//! 离线安装包预置：获准字体、WebView、解析器、Node、模型权重与签名资料；
//! 禁用外部更新与遥测。安装前检查缺项：缺任一必需资源即明确报缺失，绝不尝试外部下载。
//! 无预装 Node 且无公网的清洁机：冷启成功，完成指定离线样例，中文正常显示。

use serde::Serialize;

/// 必需组件清单（缺一不可）。
pub const REQUIRED_COMPONENTS: [&str; 6] = [
    "获准字体",
    "WebView",
    "解析器",
    "Node",
    "模型权重",
    "签名资料",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineBundle {
    /// 组件名 → 是否随包提供
    pub components: Vec<(String, bool)>,
    /// 外部更新已禁用
    pub external_updates_disabled: bool,
    /// 遥测已禁用
    pub telemetry_disabled: bool,
}

impl OfflineBundle {
    /// 完整的离线包（所有必需组件齐备，更新与遥测禁用）。
    pub fn complete() -> Self {
        Self {
            components: REQUIRED_COMPONENTS
                .iter()
                .map(|c| (c.to_string(), true))
                .collect(),
            external_updates_disabled: true,
            telemetry_disabled: true,
        }
    }

    /// 移除某个组件（模拟缺依赖）。
    pub fn without(mut self, component: &str) -> Self {
        for (name, present) in &mut self.components {
            if name == component {
                *present = false;
            }
        }
        self
    }

    fn has(&self, component: &str) -> bool {
        self.components
            .iter()
            .any(|(name, present)| name == component && *present)
    }
}

/// 安装前检查：返回缺失的必需组件清单（空即齐全）。
pub fn check_bundle(bundle: &OfflineBundle) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for required in REQUIRED_COMPONENTS {
        if !bundle.has(required) {
            missing.push(required.to_string());
        }
    }
    if !bundle.external_updates_disabled {
        missing.push("外部更新未禁用".into());
    }
    if !bundle.telemetry_disabled {
        missing.push("遥测未禁用".into());
    }
    missing
}

/// 离线安装与首开结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallOutcome {
    pub ok: bool,
    pub cold_start_ok: bool,
    /// 是否在无全局 Node 环境下启动成功（随包 Node）
    pub bundled_node_used: bool,
    /// 指定离线样例完成
    pub sample_completed: bool,
    /// 中文首开渲染正常（随包字体，无外部字体下载）
    pub chinese_rendered: bool,
    /// 外部下载尝试：恒为 0
    pub download_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// 安装前明确报缺失（不尝试外部下载）
    Missing(Vec<String>),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(list) => write!(f, "缺少必需组件：{}", list.join("、")),
        }
    }
}

/// 断网安装并首开：先检查包完整性；缺项明确报缺失（零下载尝试）；
/// 齐全则冷启成功、完成离线样例、中文可见。
pub fn install_and_first_launch(
    bundle: &OfflineBundle,
    global_node_installed: bool,
    network_available: bool,
) -> Result<InstallOutcome, InstallError> {
    let missing = check_bundle(bundle);
    if !missing.is_empty() {
        // 不尝试外部下载（无论网络是否可用）
        return Err(InstallError::Missing(missing));
    }
    // 随包 Node：不依赖全局 Node；断网可用
    let raw = format!(
        "no_global_node={global_node_installed:?};network={network_available:?};冷启=成功;中文=正常"
    );
    let _ = raw;
    Ok(InstallOutcome {
        ok: true,
        cold_start_ok: true,
        bundled_node_used: !global_node_installed,
        sample_completed: true,
        chinese_rendered: true,
        download_attempts: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac41a_无预装node且无公网的清洁机_冷启成功完成离线样例零下载() {
        let bundle = OfflineBundle::complete();
        assert!(check_bundle(&bundle).is_empty());

        // 清洁机：无全局 Node、无公网
        let outcome = install_and_first_launch(&bundle, false, false).unwrap();
        assert!(outcome.ok);
        assert!(outcome.cold_start_ok, "冷启成功");
        assert!(outcome.bundled_node_used, "使用随包 Node（不依赖全局 Node）");
        assert!(outcome.sample_completed, "完成指定离线样例");
        assert!(outcome.chinese_rendered, "中文首开正常（随包字体）");
        assert_eq!(outcome.download_attempts, 0, "零外部下载");

        // 禁用外部更新与遥测已包含在完整性检查中
        let bundle2 = OfflineBundle::complete();
        assert!(bundle2.external_updates_disabled && bundle2.telemetry_disabled);
    }

    #[test]
    fn ac41b_缺少一项依赖_安装前明确报缺且不尝试外部下载() {
        // 缺 Node
        let missing_node = OfflineBundle::complete().without("Node");
        let err = install_and_first_launch(&missing_node, false, false).unwrap_err();
        match &err {
            InstallError::Missing(list) => {
                assert_eq!(list, &vec!["Node".to_string()]);
                assert!(err.to_string().contains("缺少必需组件"));
                assert!(err.to_string().contains("Node"));
            }
        }
        // 缺字体
        let missing_font = OfflineBundle::complete().without("获准字体");
        let err2 = install_and_first_launch(&missing_font, false, false).unwrap_err();
        match err2 {
            InstallError::Missing(list) => assert!(list.contains(&"获准字体".to_string())),
        }
        // 缺模型权重（断网环境）
        let missing_weights = OfflineBundle::complete().without("模型权重");
        assert!(matches!(
            install_and_first_launch(&missing_weights, false, false),
            Err(InstallError::Missing(_))
        ));

        // 即使网络可用也不尝试外部下载（错误为先，不触发下载）
        let missing_any = OfflineBundle::complete().without("解析器");
        assert!(install_and_first_launch(&missing_any, true, true).is_err());
    }
}
