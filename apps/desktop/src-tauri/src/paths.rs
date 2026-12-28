//! 独立数据根（R01 / AC01A、AC01B）。
//!
//! 本产品的一切本机数据（数据库、技能、成果、临时文件）都收敛在
//! "应用数据目录 / com.ronghe.enterprise-agent" 之下，与既有产品、
//! 脚手架默认目录完全隔离；启动时不读取任何旧产品目录或旧密钥。

use std::fs;
use std::path::{Path, PathBuf};

/// 应用唯一标识，与 tauri.conf.json 的 identifier 保持一致。
pub const IDENTIFIER: &str = "com.ronghe.enterprise-agent";

/// 数据根下的固定子目录布局（后续任务按需启用，不在启动时写入内容）。
pub const SUBDIRS: [&str; 4] = ["db", "skills", "artifacts", "tmp"];

/// 已知不得复用的旧目录名：旧产品标识与脚手架默认名。
const LEGACY_ROOT_NAMES: [&str; 3] = ["RH-FDE", "com.ronghe.rh-fde", "desktop"];

/// 由应用数据基目录解析本产品专属数据根：`<base>/<identifier>`。
pub fn data_root(base: &Path) -> PathBuf {
    base.join(IDENTIFIER)
}

/// 创建数据根及固定子目录，幂等；返回数据根路径。
pub fn ensure_data_layout(base: &Path) -> std::io::Result<PathBuf> {
    let root = data_root(base);
    for dir in SUBDIRS {
        fs::create_dir_all(root.join(dir))?;
    }
    Ok(root)
}

/// 启动隔离自检：数据根必须挂在本产品标识之下，且不得是任何旧目录名。
/// 返回 Err 即拒绝继续初始化（对应 AC01B"无旧依赖"的守门断言）。
pub fn assert_isolated(root: &Path) -> Result<(), String> {
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("无法解析数据根目录名: {}", root.display()))?;
    if LEGACY_ROOT_NAMES
        .iter()
        .any(|legacy| name.eq_ignore_ascii_case(legacy))
    {
        return Err(format!("数据根指向旧产品目录，拒绝启动: {name}"));
    }
    if !name.eq_ignore_ascii_case(IDENTIFIER) {
        return Err(format!("数据根未挂在本产品标识下: {name}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac01a_data_root_挂在本产品标识下并创建固定子目录() {
        let base = tempfile::tempdir().unwrap();
        let root = ensure_data_layout(base.path()).unwrap();
        assert_eq!(root, base.path().join(IDENTIFIER));
        for dir in SUBDIRS {
            assert!(root.join(dir).is_dir(), "缺少子目录 {dir}");
        }
    }

    #[test]
    fn ac01a_重复创建数据布局保持幂等() {
        let base = tempfile::tempdir().unwrap();
        let first = ensure_data_layout(base.path()).unwrap();
        let second = ensure_data_layout(base.path()).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn ac01b_旧产品目录名被隔离自检拒绝() {
        for legacy in LEGACY_ROOT_NAMES {
            let legacy_root = Path::new("/tmp").join(legacy);
            assert!(
                assert_isolated(&legacy_root).is_err(),
                "旧目录名 {legacy} 不应通过隔离自检"
            );
        }
    }

    #[test]
    fn ac01b_非本产品标识的数据根被拒绝() {
        let foreign = Path::new("/tmp/some-other-app");
        assert!(assert_isolated(foreign).is_err());
    }

    #[test]
    fn ac01a_本产品标识的数据根通过自检() {
        let base = tempfile::tempdir().unwrap();
        let root = data_root(base.path());
        assert!(assert_isolated(&root).is_ok());
    }
}
