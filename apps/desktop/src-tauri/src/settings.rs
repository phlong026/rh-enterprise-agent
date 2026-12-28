//! 账号与使用设置（R10 / T10 / AC10A、AC10B）。
//!
//! 单机 / 受管两种身份模式：切换时工作目录、模型路由与权限范围随之切换（AC10A）。
//! 敏感项按策略锁定：受管模式下模型路由锁定；网关地址必须在批准清单内，
//! 拒绝时保留旧配置（AC10B）。设置落分库 meta 表，重启保持。

use serde::{Deserialize, Serialize};

use crate::store::Store;

pub const MODE_STANDALONE: &str = "standalone";
pub const MODE_MANAGED: &str = "managed";

const META_KEY: &str = "usage_settings";

/// 受管网关批准清单（开发期样例；真实清单由企业策略 T32 下发）。
pub const APPROVED_GATEWAYS: [&str; 2] = [
    "https://gateway.ronghe.local",
    "https://gateway-test.ronghe.local",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSettings {
    /// standalone / managed
    pub mode: String,
    /// 模型路由：单机=本机规则；受管=企业网关（锁定）
    pub model_route: String,
    /// 网关地址（仅受管模式使用）
    pub gateway_url: Option<String>,
    /// 当前身份的工作目录（相对数据根）
    pub data_dir: String,
    /// 权限范围摘要
    pub scope: String,
}

/// 单机模式默认设置。
pub fn standalone_defaults() -> UsageSettings {
    UsageSettings {
        mode: MODE_STANDALONE.to_string(),
        model_route: "local-rules".to_string(),
        gateway_url: None,
        data_dir: "files/standalone".to_string(),
        scope: "本机技能 + 本机规则（无云端）".to_string(),
    }
}

/// 受管模式默认设置（模型路由锁定为企业网关）。
pub fn managed_defaults() -> UsageSettings {
    UsageSettings {
        mode: MODE_MANAGED.to_string(),
        model_route: "managed-gateway".to_string(),
        gateway_url: Some(APPROVED_GATEWAYS[0].to_string()),
        data_dir: "files/managed".to_string(),
        scope: "企业技能 + 获准网关（策略锁定）".to_string(),
    }
}

/// 读取设置；无记录返回单机默认。
pub fn load(store: &Store) -> Result<UsageSettings, String> {
    match store.get_meta(META_KEY).map_err(|e| e.to_string())? {
        None => Ok(standalone_defaults()),
        Some(json) => serde_json::from_str(&json).map_err(|e| format!("设置损坏: {e}")),
    }
}

/// 保存设置。
pub fn save(store: &Store, settings: &UsageSettings) -> Result<(), String> {
    let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
    store.set_meta(META_KEY, &json).map_err(|e| e.to_string())
}

/// 切换身份模式：目录、模型路由与权限范围随模式切换（AC10A）。
pub fn switch_mode(store: &Store, mode: &str) -> Result<UsageSettings, String> {
    let next = match mode {
        MODE_STANDALONE => standalone_defaults(),
        MODE_MANAGED => managed_defaults(),
        other => return Err(format!("未知身份模式: {other}")),
    };
    save(store, &next)?;
    Ok(next)
}

/// 设置网关地址：单机模式拒绝；不在批准清单内拒绝且保留旧配置（AC10B）。
pub fn set_gateway_url(store: &Store, url: &str) -> Result<UsageSettings, String> {
    let mut current = load(store)?;
    if current.mode != MODE_MANAGED {
        return Err("单机模式不使用网关；请先切换到受管身份".to_string());
    }
    let trimmed = url.trim();
    if !APPROVED_GATEWAYS.iter().any(|a| a.eq_ignore_ascii_case(trimmed)) {
        return Err(format!("未批准的网关地址，已保留原配置: {trimmed}"));
    }
    current.gateway_url = Some(trimmed.to_string());
    save(store, &current)?;
    Ok(current)
}

/// 注销：清除受管身份回到单机默认（模型路由、网关、目录全部还原）。
pub fn sign_out(store: &Store) -> Result<UsageSettings, String> {
    let next = standalone_defaults();
    save(store, &next)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened() -> (tempfile::TempDir, Store) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path(), "local", "default").unwrap();
        (root, store)
    }

    #[test]
    fn ac10a_切换单机与受管身份目录模型权限对应切换() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path(), "local", "default").unwrap();
        // 默认单机
        let s0 = load(&store).unwrap();
        assert_eq!(s0.mode, MODE_STANDALONE);
        assert_eq!(s0.model_route, "local-rules");
        assert!(s0.gateway_url.is_none());

        // 切到受管：目录/路由/权限全部切换
        let s1 = switch_mode(&store, MODE_MANAGED).unwrap();
        assert_eq!(s1.mode, MODE_MANAGED);
        assert_eq!(s1.model_route, "managed-gateway");
        assert_eq!(s1.data_dir, "files/managed");
        assert!(s1.gateway_url.is_some());
        assert!(s1.scope.contains("策略锁定"));

        // 重启保持（同一库重开）
        drop(store);
        let store2 = Store::open(root.path(), "local", "default").unwrap();
        let s2 = load(&store2).unwrap();
        assert_eq!(s2.mode, MODE_MANAGED);
        assert_eq!(s2.data_dir, "files/managed");
    }

    #[test]
    fn ac10b_修改未批准网关被拒绝且保留旧配置() {
        let (_dir, store) = opened();
        switch_mode(&store, MODE_MANAGED).unwrap();
        let before = load(&store).unwrap();
        let original_url = before.gateway_url.clone().unwrap();

        let err = set_gateway_url(&store, "https://evil.example.com").unwrap_err();
        assert!(err.contains("未批准"), "实际: {err}");
        let after = load(&store).unwrap();
        assert_eq!(after.gateway_url.unwrap(), original_url, "拒绝后必须保留旧配置");

        // 批准清单内可修改
        let ok = set_gateway_url(&store, APPROVED_GATEWAYS[1]).unwrap();
        assert_eq!(ok.gateway_url.unwrap(), APPROVED_GATEWAYS[1]);
    }

    #[test]
    fn ac10b_单机模式不配置网关且受管模型路由锁定() {
        let (_dir, store) = opened();
        let err = set_gateway_url(&store, APPROVED_GATEWAYS[0]).unwrap_err();
        assert!(err.contains("单机模式"));

        switch_mode(&store, MODE_MANAGED).unwrap();
        // 受管模式模型路由由策略锁定：切换路由无入口，这里验证路由值恒为企业网关
        set_gateway_url(&store, APPROVED_GATEWAYS[0]).unwrap();
        let s = load(&store).unwrap();
        assert_eq!(s.model_route, "managed-gateway");
    }

    #[test]
    fn 注销还原单机默认() {
        let (_dir, store) = opened();
        switch_mode(&store, MODE_MANAGED).unwrap();
        let s = sign_out(&store).unwrap();
        assert_eq!(s.mode, MODE_STANDALONE);
        assert_eq!(s.model_route, "local-rules");
        assert!(s.gateway_url.is_none());
        assert_eq!(s.data_dir, "files/standalone");
    }
}
