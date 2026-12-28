//! 应用只启动随包运行时。调试和测试构建可复用工作区已有的 Node。
pub(super) mod interruption;
use super::session;
use crate::{
    crypto::random_token,
    office::Draft,
    sidecar::{self, SidecarConfig, SidecarRole, SidecarSession},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_workdir_fits_windows_child_process_even_under_the_ci_archive() {
        let base = Path::new(
            r"D:\a\rh-enterprise-agent\rh-enterprise-agent\dist\rh-integration-123456\desktop\tmp\Ronghe-Isolated-Check-123456",
        );
        let root = crate::paths::data_root(base)
            .join("managed")
            .join("a".repeat(64));
        let first = worker_directory(&root).unwrap();
        assert!(first.starts_with(root.join("tmp")));
        assert_ne!(first, worker_directory(&root).unwrap());
        let units = first.to_string_lossy().encode_utf16().count();
        assert!(units <= 258, "Windows 子进程工作目录超长 {units}");
    }

    #[test]
    fn launch_under_a_deep_unicode_workspace_and_release_the_empty_workdir() {
        let base = tempfile::tempdir().unwrap();
        let mut parent = sidecar::normalize_path(base.path().to_owned());
        while parent.to_string_lossy().encode_utf16().count() < 168 {
            parent.push("测试专用文件夹");
        }
        let root = crate::paths::ensure_data_layout(&parent).unwrap();
        let runtime = Runtime::development().unwrap();
        assert_eq!(
            runtime.plan(&root, "minutes", &["txt".into()]).unwrap(),
            "docx"
        );
        assert_eq!(std::fs::read_dir(root.join("tmp")).unwrap().count(), 0);
    }

    #[test]
    fn normalize_packaged_node_paths_before_loading_and_launching() {
        let root = tempfile::tempdir().unwrap();
        let proof = root.path().join("荣赫 试用");
        std::fs::create_dir(&proof).unwrap();
        let canonical = proof.canonicalize().unwrap();
        let dir = runtime_dir(&canonical);
        assert!(dir.is_absolute());
        assert_eq!(dir, sidecar::normalize_path(canonical).join("runtime"));
        #[cfg(windows)]
        assert_eq!(
            runtime_dir(Path::new(r"\\?\C:\荣赫 试用")),
            Path::new(r"C:\荣赫 试用\runtime")
        );
    }

    #[test]
    fn runtime_check_is_bounded_and_rejects_invalid_or_interrupted_files() {
        use std::io::{self, Read};
        struct Bounded<'a>(&'a [u8]);
        impl Read for Bounded<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                assert!(out.len() <= 64 * 1024, "运行时完整性检查必须分块读取");
                self.0.read(out)
            }
            fn read_to_end(&mut self, _: &mut Vec<u8>) -> io::Result<usize> {
                panic!("不能整包读入内存")
            }
        }
        let bytes = vec![0x2a; 256 * 1024 + 11];
        let digest = crate::crypto::sha256_hex(&bytes);
        verify_program(Bounded(&bytes), &digest).unwrap();
        assert_eq!(
            verify_program(Bounded(&bytes[..bytes.len() - 1]), &digest),
            Err(MISSING)
        );
        struct Interrupted;
        impl Read for Interrupted {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("I/O"))
            }
        }
        let interrupted = (&bytes[..]).chain(Interrupted);
        assert_eq!(verify_program(interrupted, &digest), Err(MISSING));
    }

    #[test]
    fn five_bundled_skill_samples_are_pinned_without_accepting_paths() {
        let rt = Runtime::development().unwrap();
        for kind in [
            "weekly",
            "minutes",
            "recon",
            "weekly-v2",
            "needs-adaptation",
        ] {
            let data = rt.sample_skill(kind).unwrap();
            if kind == "needs-adaptation" || kind == "weekly-v2" {
                assert!(data.starts_with(b"PK"));
            } else {
                assert!(data.starts_with(b"---"));
            }
        }
        assert!(rt.sample_skill("../weekly").is_err());
        let sandbox = tempfile::tempdir().unwrap();
        let bad = Runtime {
            samples: sandbox.path().to_path_buf(),
            ..rt
        };
        let folder = sandbox.path().join("trial-skills");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("weekly-v2.zip"), b"PK").unwrap();
        assert!(bad.sample_skill("weekly-v2").is_err());
    }

    #[test]
    fn fixed_runtime_only_executes_supported_batches_and_rechecks_numbers() {
        let base = tempfile::tempdir().unwrap();
        let root = crate::paths::ensure_data_layout(base.path()).unwrap();
        let rt = Runtime::development().unwrap();
        assert_eq!(
            rt.plan(&root, "recon", &["csv".into(), "xlsx".into()])
                .unwrap(),
            "xlsx"
        );
        assert!(rt.plan(&root, "minutes", &["csv".into()]).is_err());
        let mut draft = crate::office::build(
            "recon",
            &rt.sample_files("A")
                .unwrap()
                .into_iter()
                .map(|p| {
                    (
                        p.file_name().unwrap().to_str().unwrap().to_owned(),
                        std::fs::read(p).unwrap(),
                    )
                })
                .collect::<Vec<_>>(),
            &Default::default(),
        )
        .unwrap();
        assert!(rt.verify(&root, "recon", &draft).unwrap());
        draft.preview["net_difference_cents"] = json!(0);
        assert!(rt.verify(&root, "recon", &draft).is_err());
        assert!(rt.sample_files("../something").is_err());
        assert!(Runtime::bundled(&root).is_err());
    }
}

fn worker_directory(root: &Path) -> Result<PathBuf, String> {
    // CreateProcessW 对当前工作目录仍有限长。这里是排他创建的临时目录名，
    // 保留 32 个随机十六进制字符，企业隔离路径和所有业务令牌均保持原样。
    let name = random_token("w")?;
    let dir = root.join("tmp").join(&name[..34]);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if dir.as_os_str().encode_wide().count() > 258 {
            return Err("工作目录过长，无法启动本机工具，请使用较短的本机数据目录".into());
        }
    }
    Ok(dir)
}

const MISSING: &str = "随包办公运行时缺失或未通过完整性检查，请使用完整安装包";
const HOST_BYTES: &[u8] = include_bytes!("../../../../../packages/agent-host/agent-host.mjs");

fn verify_program(mut reader: impl std::io::Read, expected: &str) -> Result<(), &'static str> {
    use sha2::{Digest, Sha256};

    // 随包 Node 可超过 100 MiB。校验按流读取，只有读到 EOF 才核对摘要。
    let mut digest = Sha256::new();
    std::io::copy(&mut reader, &mut digest).map_err(|_| MISSING)?;
    if format!("{:x}", digest.finalize()) != expected {
        return Err(MISSING);
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct Runtime {
    program: PathBuf,
    script: PathBuf,
    samples: PathBuf,
}

// Windows 打包应用的 Tauri resource_dir 来源于规范化的可执行文件。
// 使用与调试版本相同的路径格式，确保 Node 把入口脚本当作普通本机路径。
fn runtime_dir(resources: &Path) -> PathBuf {
    sidecar::normalize_path(resources.to_owned()).join("runtime")
}

impl Runtime {
    pub(super) fn bundled(resources: &Path) -> Result<Self, String> {
        let dir = runtime_dir(resources);
        let program = dir.join(if cfg!(windows) { "node.exe" } else { "node" });
        let script = dir.join("agent-host.mjs");
        if !program.is_file() || !script.is_file() {
            return Err(MISSING.into());
        }
        let expected = option_env!("RH_BUNDLED_NODE_SHA256").ok_or(MISSING)?;
        verify_program(
            std::fs::File::open(&program).map_err(|_| MISSING)?,
            expected,
        )?;
        Ok(Self {
            program,
            script,
            samples: dir.join("samples"),
        })
    }

    #[cfg(any(debug_assertions, test))]
    pub(super) fn development() -> Result<Self, String> {
        let base = sidecar::normalize_path(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .canonicalize()
                .map_err(|_| MISSING)?,
        );
        Ok(Self {
            program: sidecar::resolve_node_program(None).map_err(|_| MISSING)?,
            script: base.join("packages/agent-host/agent-host.mjs"),
            samples: base.join("samples"),
        })
    }

    pub(super) fn from_app(app: &tauri::AppHandle) -> Result<Self, String> {
        use tauri::Manager;
        let resources = app.path().resource_dir().map_err(|_| MISSING)?;
        #[cfg(debug_assertions)]
        if !resources.join("runtime").is_dir() {
            return Self::development();
        }
        Self::bundled(&resources)
    }

    pub(super) fn sample_files(&self, id: &str) -> Result<Vec<PathBuf>, String> {
        let names: &[&str] = match id {
            "A" => &["A_流水.csv", "A_台账.csv"],
            "B" => &["B_流水.csv", "B_台账.csv"],
            "C" => &["C_进度表.csv", "现场照片-1.png", "现场照片-2.png"],
            "D" => &["D_会议记录.txt"],
            "E1" => &["E1_缺金额列.csv", "A_台账.csv"],
            "E2" => &["E2_混合币种.csv", "A_台账.csv"],
            "E3" => &["E3_空单据号.csv", "A_台账.csv"],
            "E4" => &["E4_错误金额精度.csv", "A_台账.csv"],
            "E5" => &["E5_无效日期.csv", "A_台账.csv"],
            _ => return Err("示例编号无效".into()),
        };
        Ok(names.iter().map(|name| self.samples.join(name)).collect())
    }

    pub(super) fn sample_skill(&self, kind: &str) -> Result<Vec<u8>, String> {
        let (file, expected): (&str, &[u8]) = match kind {
            "weekly" => (
                "weekly-v1/SKILL.md",
                include_bytes!("../../../../../samples/trial-skills/weekly-v1/SKILL.md"),
            ),
            "recon" => (
                "recon/SKILL.md",
                include_bytes!("../../../../../samples/trial-skills/recon/SKILL.md"),
            ),
            "minutes" => (
                "minutes/SKILL.md",
                include_bytes!("../../../../../samples/trial-skills/minutes/SKILL.md"),
            ),
            "weekly-v2" => (
                "weekly-v2.zip",
                include_bytes!("../../../../../samples/trial-skills/weekly-v2.zip"),
            ),
            "needs-adaptation" => (
                "needs-adaptation.zip",
                include_bytes!("../../../../../samples/trial-skills/needs-adaptation.zip"),
            ),
            _ => return Err("示例技能不存在".into()),
        };
        let source = self.samples.join("trial-skills").join(file);
        let meta = source.symlink_metadata().map_err(|_| MISSING)?;
        if !meta.is_file() || meta.len() != expected.len() as u64 {
            return Err(MISSING.into());
        }
        let bytes = std::fs::read(source).map_err(|_| MISSING)?;
        if bytes != expected {
            return Err(MISSING.into());
        }
        Ok(bytes)
    }

    fn call(
        &self,
        root: &Path,
        role: SidecarRole,
        tool: &str,
        args: Value,
    ) -> Result<Value, String> {
        session::check_tool(root, tool)?;
        if std::fs::read(&self.script).map_err(|_| MISSING)? != HOST_BYTES {
            return Err(MISSING.into());
        }
        let workdir = worker_directory(root)?;
        std::fs::create_dir(&workdir).map_err(|_| "无法创建临时工作目录")?;
        let result = (|| {
            let mut session = SidecarSession::start(SidecarConfig {
                program: self.program.clone(),
                script: self.script.clone(),
                role,
                workdir: workdir.clone(),
                handshake_timeout: Duration::from_secs(10),
            })
            .map_err(|_| "本机工具启动失败，请检查安装包")?;
            if !session.declared_tools().iter().any(|name| name == tool) {
                return Err(MISSING.to_owned());
            }
            let reply = session
                .call_tool(&random_token("call")?, tool, args, Duration::from_secs(10))
                .map_err(|_| "本机工具未正常响应，未重试")?;
            if session.shutdown().ok() != Some(Some(0)) {
                return Err("本机工具未正常结束".into());
            }
            if !reply.ok {
                return Err("本机工具校验未通过，请核对输入及技能".into());
            }
            reply.result.ok_or_else(|| "缺少执行结果".to_owned())
        })();
        std::fs::remove_dir(&workdir).map_err(|_| "本机工具临时目录清理失败")?;
        result
    }

    pub(super) fn plan(
        &self,
        root: &Path,
        proposal: &str,
        formats: &[String],
    ) -> Result<String, String> {
        let output = self.call(
            root,
            SidecarRole::Pi,
            "plan_office",
            json!({"proposal":proposal,"formats":formats}),
        )?;
        if output["kind"] != proposal
            || output["input_count"] != formats.len()
            || output["approval"] != "preview_only"
        {
            return Err("未取得有效的草稿计划".into());
        }
        output["format"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "草稿格式未指定".into())
    }

    pub(super) fn verify(&self, root: &Path, kind: &str, draft: &Draft) -> Result<bool, String> {
        let p = &draft.preview;
        let bad = "草稿关键信息不完整";
        let numbers = match kind {
            "recon" if !draft.can_finalize && p["needs_review"] == true => return Ok(false),
            "recon" => {
                let groups = p["groups"].as_array().ok_or(bad)?;
                let cents = |key: &str| {
                    groups
                        .iter()
                        .filter_map(|g| g[key].as_i64())
                        .collect::<Vec<_>>()
                };
                json!({"kind":kind,"flow":cents("flow_cents"),"ledger":cents("ledger_cents"),"net":p["net_difference_cents"]})
            }
            "weekly" => {
                let m = &p["metrics"];
                json!({"kind":kind,"actual":m["actual_pct"],"previous":m["previous_pct"],"planned":m["planned_pct"],"previous_delta":m["vs_previous_pp"],"planned_delta":m["vs_planned_pp"],"pages":p["pages"].as_array().ok_or(bad)?.len()})
            }
            "minutes" => {
                let items = p["actions"].as_array().ok_or(bad)?;
                json!({"kind":kind,"count":items.len(),"numbering":items.iter().map(|a|&a["index"]).collect::<Vec<_>>()})
            }
            _ => return Err(bad.into()),
        };
        let result = self.call(root, SidecarRole::Office, "validate_office_result", numbers)?;
        if result["kind"] != kind {
            return Err(bad.into());
        }
        Ok(true)
    }
}
